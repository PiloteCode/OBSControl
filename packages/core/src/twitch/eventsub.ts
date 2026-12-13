// Client EventSub par WebSocket : chat et événements de chaîne en temps réel.
import { EventEmitter } from 'node:events';
import WebSocket from 'ws';

const DEFAULT_URL = 'wss://eventsub.wss.twitch.tv/ws';
/** Twitch peut renvoyer un même message : on garde les derniers identifiants pour ignorer les doublons. */
const DEDUPE_SIZE = 500;
const MAX_RECONNECT_DELAY_MS = 60_000;

interface EventSubMessage {
	metadata: { message_id: string; message_type: string; subscription_type?: string };
	payload: {
		session?: { id: string; keepalive_timeout_seconds: number | null; reconnect_url: string | null };
		subscription?: { type: string; status: string };
		event?: unknown;
	};
}

export interface EventSubOptions {
	url?: string;
	/** Crée les abonnements pour une nouvelle session. Pas rappelé lors d'une migration demandée par Twitch. */
	subscribe: (sessionId: string) => Promise<void>;
	label?: string;
}

/**
 * Événements émis : 'notification' (type, event), 'connected', 'disconnected' (raison),
 * 'revoked' (type, statut), 'error' (Error).
 */
export class EventSubClient extends EventEmitter {
	private socket: WebSocket | null = null;
	private retiringSocket: WebSocket | null = null;
	private watchdog: NodeJS.Timeout | null = null;
	private reconnectTimer: NodeJS.Timeout | null = null;
	private keepaliveMs = 0;
	private attempts = 0;
	private running = false;
	private readonly seen = new Set<string>();

	constructor(private readonly options: EventSubOptions) {
		super();
	}

	start(): void {
		if (this.running) return;
		this.running = true;
		this.attempts = 0;
		this.open(this.options.url ?? DEFAULT_URL, false);
	}

	stop(): void {
		this.running = false;
		this.clearTimers();
		for (const socket of [this.socket, this.retiringSocket]) socket?.close();
		this.socket = null;
		this.retiringSocket = null;
	}

	get connected(): boolean {
		return this.socket?.readyState === WebSocket.OPEN;
	}

	private open(url: string, isMigration: boolean): void {
		const socket = new WebSocket(url);
		if (isMigration) this.retiringSocket = this.socket;
		this.socket = socket;

		socket.on('message', (raw) => {
			if (socket !== this.socket) return;
			this.onMessage(raw.toString(), isMigration);
		});
		socket.on('close', (code, reason) => {
			if (socket !== this.socket) return; // ancienne connexion après migration
			this.socket = null;
			this.clearWatchdog();
			this.emit('disconnected', reason.toString() || `code ${code}`);
			if (this.running) this.scheduleReconnect();
		});
		socket.on('error', (error) => {
			if (socket === this.socket) this.emit('error', error);
		});
	}

	private onMessage(raw: string, isMigration: boolean): void {
		let message: EventSubMessage;
		try {
			message = JSON.parse(raw) as EventSubMessage;
		} catch {
			return;
		}
		this.feedWatchdog();

		switch (message.metadata.message_type) {
			case 'session_welcome':
				this.onWelcome(message, isMigration);
				break;
			case 'session_keepalive':
				break;
			case 'notification':
				if (this.markSeen(message.metadata.message_id) && message.metadata.subscription_type) {
					this.emit('notification', message.metadata.subscription_type, message.payload.event);
				}
				break;
			case 'session_reconnect':
				if (message.payload.session?.reconnect_url) this.open(message.payload.session.reconnect_url, true);
				break;
			case 'revocation':
				this.emit('revoked', message.payload.subscription?.type, message.payload.subscription?.status);
				break;
			default:
				break;
		}
	}

	private onWelcome(message: EventSubMessage, isMigration: boolean): void {
		const session = message.payload.session;
		if (!session) return;
		this.attempts = 0;
		this.keepaliveMs = ((session.keepalive_timeout_seconds ?? 10) + 5) * 1000;
		this.feedWatchdog();

		if (isMigration) {
			// La nouvelle connexion a pris le relais : les abonnements suivent automatiquement.
			this.retiringSocket?.close();
			this.retiringSocket = null;
			return;
		}

		this.options
			.subscribe(session.id)
			.then(() => this.emit('connected'))
			.catch((error) => this.emit('error', error instanceof Error ? error : new Error(String(error))));
	}

	private markSeen(id: string): boolean {
		if (this.seen.has(id)) return false;
		this.seen.add(id);
		if (this.seen.size > DEDUPE_SIZE) {
			const oldest = this.seen.values().next().value;
			if (oldest !== undefined) this.seen.delete(oldest);
		}
		return true;
	}

	// Sans message pendant la durée annoncée par Twitch, la connexion est considérée comme morte.
	private feedWatchdog(): void {
		this.clearWatchdog();
		if (!this.keepaliveMs) return;
		this.watchdog = setTimeout(() => this.socket?.terminate(), this.keepaliveMs);
		this.watchdog.unref?.();
	}

	private clearWatchdog(): void {
		if (this.watchdog) clearTimeout(this.watchdog);
		this.watchdog = null;
	}

	private scheduleReconnect(): void {
		if (this.reconnectTimer) return;
		const delay = Math.min(1000 * 2 ** this.attempts, MAX_RECONNECT_DELAY_MS);
		this.attempts++;
		this.reconnectTimer = setTimeout(() => {
			this.reconnectTimer = null;
			if (this.running) this.open(this.options.url ?? DEFAULT_URL, false);
		}, delay);
		this.reconnectTimer.unref?.();
	}

	private clearTimers(): void {
		this.clearWatchdog();
		if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
		this.reconnectTimer = null;
	}
}
