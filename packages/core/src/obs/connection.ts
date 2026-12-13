// Connexion à obs-websocket : reconnexion, attente de la fin de chargement d'OBS, journal d'événements.
import { EventEmitter } from 'node:events';
import { EventSubscription, OBSWebSocket, OBSWebSocketError } from 'obs-websocket-js/json';
import { discoverEndpoint, type ObsEndpoint } from './config.js';
import protocol from './protocol-data.json' with { type: 'json' };

export const VENDOR_NAME = 'obs-control';

/** Code renvoyé par obs-websocket tant qu'OBS n'a pas fini de charger. */
const NOT_READY = 207;
/** Code renvoyé quand la ressource (ici, le vendor) n'existe pas. */
const RESOURCE_NOT_FOUND = 600;

const READY_TIMEOUT_MS = 30_000;
const EVENT_BUFFER_SIZE = 200;

export class ObsUnavailableError extends Error {
	override name = 'ObsUnavailableError';
}

export class PluginMissingError extends Error {
	override name = 'PluginMissingError';
}

export class ObsRequestError extends Error {
	override name = 'ObsRequestError';
	constructor(
		message: string,
		readonly code: number,
	) {
		super(message);
	}
}

export interface ObsEvent {
	at: number;
	type: string;
	data: unknown;
}

export interface BatchRequest {
	requestType: string;
	requestData?: Record<string, unknown>;
}

export interface BatchOptions {
	haltOnFailure?: boolean;
	/** -1 temps réel (défaut), 0 une par image, 1 parallèle */
	executionType?: -1 | 0 | 1;
}

export interface ObsConnectionOptions {
	/** Reconnexion automatique en tâche de fond (application). Sinon, connexion à la demande (MCP). */
	autoReconnect?: boolean;
	reconnectDelayMs?: number;
	endpoint?: () => ObsEndpoint;
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export type ConnectionState = 'disconnected' | 'connecting' | 'connected';

/**
 * Événements émis : 'state' (ConnectionState), 'event' (ObsEvent), 'vendor' (type, données du plugin).
 */
export class ObsConnection extends EventEmitter {
	private readonly ws = new OBSWebSocket();
	private readonly options: Required<Omit<ObsConnectionOptions, 'endpoint'>> & { endpoint: () => ObsEndpoint };
	private state: ConnectionState = 'disconnected';
	private connecting: Promise<void> | null = null;
	private reconnectTimer: NodeJS.Timeout | null = null;
	private closedByUser = false;
	private events: ObsEvent[] = [];
	private volumeSamplers = 0;
	lastError: string | null = null;
	obsVersion: string | null = null;
	webSocketVersion: string | null = null;

	constructor(options: ObsConnectionOptions = {}) {
		super();
		this.options = {
			autoReconnect: options.autoReconnect ?? false,
			reconnectDelayMs: options.reconnectDelayMs ?? 3000,
			endpoint: options.endpoint ?? discoverEndpoint,
		};

		for (const event of protocol.events) {
			if (event.name === 'InputVolumeMeters') continue;
			this.ws.on(event.name as never, ((data: unknown) => this.record(event.name, data)) as never);
		}
		this.ws.on('VendorEvent', (data) => {
			if (data.vendorName === VENDOR_NAME) this.emit('vendor', data.eventType, data.eventData);
		});
		this.ws.on('ConnectionClosed', (error) => this.onClosed(error.message));
	}

	get connectionState(): ConnectionState {
		return this.state;
	}

	/** Connecte (si besoin) puis attend qu'OBS soit prêt. */
	async connect(): Promise<void> {
		if (this.state === 'connected') return;
		this.closedByUser = false;
		this.connecting ??= this.open().finally(() => {
			this.connecting = null;
		});
		return this.connecting;
	}

	async disconnect(): Promise<void> {
		this.closedByUser = true;
		this.clearReconnect();
		await this.ws.disconnect().catch(() => {});
		this.setState('disconnected');
	}

	/** Démarre la connexion et ses tentatives en tâche de fond, sans jamais lever d'erreur. */
	startInBackground(): void {
		this.connect().catch(() => this.scheduleReconnect());
	}

	/** Lance une requête obs-websocket. Les erreurs sont converties en messages exploitables. */
	async call<T = Record<string, unknown>>(requestType: string, requestData?: Record<string, unknown>): Promise<T> {
		await this.connect();
		const deadline = Date.now() + READY_TIMEOUT_MS;
		for (;;) {
			try {
				return (await this.ws.call(requestType as never, requestData as never)) as T;
			} catch (error) {
				if (error instanceof OBSWebSocketError) {
					if (error.code === NOT_READY && Date.now() < deadline) {
						await sleep(500);
						continue;
					}
					throw new ObsRequestError(`${requestType} : ${error.message} (code ${error.code})`, error.code);
				}
				throw new ObsUnavailableError(`Connexion à OBS perdue pendant ${requestType}.`);
			}
		}
	}

	async batch(requests: BatchRequest[], options: BatchOptions = {}): Promise<unknown[]> {
		await this.connect();
		return this.ws.callBatch(requests as never, options as never);
	}

	/** Appelle une requête du plugin natif obs-control. */
	async vendor<T = Record<string, unknown>>(requestType: string, requestData: Record<string, unknown> = {}): Promise<T> {
		let response: { responseData: { ok?: boolean; error?: string } };
		try {
			response = await this.call('CallVendorRequest', { vendorName: VENDOR_NAME, requestType, requestData });
		} catch (error) {
			if (error instanceof ObsRequestError && error.code === RESOURCE_NOT_FOUND) {
				throw new PluginMissingError(
					"Le plugin natif OBSControl n'est pas chargé dans OBS. Installe-le depuis l'application OBSControl (Réglages) ou avec « node scripts/setup.mjs », puis redémarre OBS.",
				);
			}
			throw error;
		}
		const data = response.responseData;
		if (!data.ok) throw new ObsRequestError(data.error ?? `Échec de ${requestType}`, 0);
		const { ok: _ok, ...rest } = data;
		return rest as T;
	}

	/** Vrai si le plugin natif répond. */
	async hasPlugin(): Promise<boolean> {
		try {
			await this.vendor('get_version');
			return true;
		} catch (error) {
			if (error instanceof PluginMissingError) return false;
			throw error;
		}
	}

	recentEvents(limit = 50, types?: string[]): ObsEvent[] {
		const filtered = types?.length ? this.events.filter((event) => types.includes(event.type)) : this.events;
		return filtered.slice(-limit);
	}

	/** Attend le prochain événement de ce type. Rend null à l'expiration. */
	waitForEvent(types: string[], timeoutMs: number): Promise<ObsEvent | null> {
		return new Promise((resolve) => {
			const onEvent = (event: ObsEvent) => {
				if (!types.includes(event.type)) return;
				clearTimeout(timer);
				this.off('event', onEvent);
				resolve(event);
			};
			const timer = setTimeout(() => {
				this.off('event', onEvent);
				resolve(null);
			}, timeoutMs);
			this.on('event', onEvent);
		});
	}

	/** Mesure les niveaux audio pendant `durationMs` (événement à haut débit, activé seulement le temps de la mesure). */
	async sampleVolumeMeters(durationMs: number): Promise<Map<string, number>> {
		await this.connect();
		const peaks = new Map<string, number>();
		const listener = (data: { inputs: { inputName?: string; inputLevelsMul?: number[][] }[] }) => {
			for (const input of data.inputs) {
				if (!input.inputName) continue;
				const peak = Math.max(0, ...(input.inputLevelsMul ?? []).map((channel) => channel[1] ?? 0));
				peaks.set(input.inputName, Math.max(peaks.get(input.inputName) ?? 0, peak));
			}
		};

		this.ws.on('InputVolumeMeters', listener as never);
		this.volumeSamplers++;
		if (this.volumeSamplers === 1) {
			await this.ws.reidentify({ eventSubscriptions: EventSubscription.All | EventSubscription.InputVolumeMeters });
		}
		try {
			await sleep(durationMs);
		} finally {
			this.ws.off('InputVolumeMeters', listener as never);
			this.volumeSamplers--;
			if (this.volumeSamplers === 0 && this.state === 'connected') {
				await this.ws.reidentify({ eventSubscriptions: EventSubscription.All }).catch(() => {});
			}
		}
		return peaks;
	}

	private async open(): Promise<void> {
		this.setState('connecting');
		const endpoint = this.options.endpoint();
		try {
			const hello = await this.ws.connect(endpoint.url, endpoint.password, {
				eventSubscriptions: EventSubscription.All,
			});
			this.webSocketVersion = hello.obsWebSocketVersion;
		} catch (error) {
			const message = describeConnectionFailure(endpoint, error);
			this.lastError = message;
			this.setState('disconnected');
			throw new ObsUnavailableError(message);
		}

		// OBS accepte les connexions avant d'avoir fini de charger.
		const deadline = Date.now() + READY_TIMEOUT_MS;
		for (;;) {
			try {
				const version = await this.ws.call('GetVersion');
				this.obsVersion = version.obsVersion;
				await this.ws.call('GetSceneList');
				break;
			} catch (error) {
				if (error instanceof OBSWebSocketError && error.code === NOT_READY && Date.now() < deadline) {
					await sleep(500);
					continue;
				}
				await this.ws.disconnect().catch(() => {});
				this.lastError = "OBS n'a pas fini de démarrer à temps.";
				this.setState('disconnected');
				throw new ObsUnavailableError(this.lastError);
			}
		}

		this.lastError = null;
		this.setState('connected');
	}

	private onClosed(reason: string): void {
		if (this.state === 'connecting') return; // l'échec est déjà traité dans open()
		if (!this.closedByUser) this.lastError = reason || 'Connexion à OBS fermée.';
		this.setState('disconnected');
		if (!this.closedByUser) this.scheduleReconnect();
	}

	private scheduleReconnect(): void {
		if (!this.options.autoReconnect || this.closedByUser || this.reconnectTimer) return;
		this.reconnectTimer = setTimeout(() => {
			this.reconnectTimer = null;
			this.connect().catch(() => this.scheduleReconnect());
		}, this.options.reconnectDelayMs);
		this.reconnectTimer.unref?.();
	}

	private clearReconnect(): void {
		if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
		this.reconnectTimer = null;
	}

	private setState(state: ConnectionState): void {
		if (this.state === state) return;
		this.state = state;
		this.emit('state', state);
	}

	private record(type: string, data: unknown): void {
		const event: ObsEvent = { at: Date.now(), type, data };
		this.events.push(event);
		if (this.events.length > EVENT_BUFFER_SIZE) this.events.splice(0, this.events.length - EVENT_BUFFER_SIZE);
		this.emit('event', event);
	}
}

function describeConnectionFailure(endpoint: ObsEndpoint, error: unknown): string {
	const detail = error instanceof Error ? error.message : String(error);
	if (/auth/i.test(detail) || (error instanceof OBSWebSocketError && error.code === 4009)) {
		return `Mot de passe obs-websocket refusé par ${endpoint.url}.`;
	}
	if (endpoint.serverEnabled === false) {
		return 'Le serveur WebSocket est désactivé dans OBS. Active-le : Outils > Paramètres du serveur WebSocket > « Activer le serveur WebSocket ».';
	}
	return `OBS est injoignable sur ${endpoint.url}. Vérifie qu'OBS est lancé et que son serveur WebSocket est actif (Outils > Paramètres du serveur WebSocket).`;
}
