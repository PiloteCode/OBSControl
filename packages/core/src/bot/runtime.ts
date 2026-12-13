// Assemble le moteur du bot avec Twitch (Helix, EventSub) et OBS.
import { EventEmitter } from 'node:events';
import type { ObsConnection } from '../obs/connection.js';
import type { TwitchAccountStore, TwitchRole } from '../twitch/auth.js';
import { EventSubClient } from '../twitch/eventsub.js';
import type { Helix } from '../twitch/helix.js';
import { BotEngine, type AiRequest, type BotServices } from './engine.js';
import { runObsAction } from './obs-actions.js';
import { PresenceTracker, type Chatter, type PresenceStatus } from './presence.js';
import type { BotAlert, BotSettings, ChatMessage } from './types.js';

const TIMER_TICK_MS = 15_000;
/** Évite de solliciter l'API Twitch à chaque variable de réponse. */
const CHANNEL_CACHE_MS = 15_000;
/** Twitch rafraîchit lui-même sa liste de spectateurs avec quelques minutes de retard : inutile d'aller plus vite. */
const PRESENCE_POLL_MS = 30_000;
const CHATTERS_SCOPE = 'moderator:read:chatters';

export interface BotRuntimeOptions {
	helix: Helix;
	accounts: TwitchAccountStore;
	obs: ObsConnection;
	loadSettings: () => BotSettings;
	saveSettings: (settings: BotSettings) => void;
	askAi: (request: AiRequest) => Promise<string>;
	eventSubUrl?: string;
	presencePollMs?: number;
}

export type BotLogLevel = 'info' | 'warn' | 'error';

export interface BotStatus {
	running: boolean;
	chatConnected: boolean;
	eventsConnected: boolean;
	broadcaster: string | null;
	bot: string | null;
	lastError: string | null;
	presence: PresenceStatus & { present: PresentStar[]; missingScope: boolean };
}

export interface PresentStar extends Chatter {
	avatarUrl?: string;
}

/** Convertit une notification channel.chat.message en message du moteur. */
export function toChatMessage(event: Record<string, unknown>, at = Date.now()): ChatMessage {
	const badges = ((event.badges as { set_id: string }[] | undefined) ?? []).map((badge) => badge.set_id);
	return {
		id: String(event.message_id ?? ''),
		userId: String(event.chatter_user_id ?? ''),
		login: String(event.chatter_user_login ?? ''),
		displayName: String(event.chatter_user_name ?? ''),
		text: String((event.message as { text?: string } | undefined)?.text ?? ''),
		isBroadcaster: badges.includes('broadcaster') || event.chatter_user_id === event.broadcaster_user_id,
		isModerator: badges.includes('moderator') || badges.includes('lead_moderator'),
		isVip: badges.includes('vip'),
		isSubscriber: badges.includes('subscriber') || badges.includes('founder'),
		color: (event.color as string | undefined) || undefined,
		at,
	};
}

/**
 * Événements émis : 'status' (BotStatus), 'chat' (ChatMessage), 'alert' (BotAlert),
 * 'presence' (personnes présentes), 'log' (niveau, message).
 */
export class BotRuntime extends EventEmitter {
	readonly engine: BotEngine;
	readonly presence: PresenceTracker;
	private readonly avatars = new Map<string, string>();
	private presenceHandle: NodeJS.Timeout | null = null;
	private chatClient: EventSubClient | null = null;
	private eventsClient: EventSubClient | null = null;
	private timerHandle: NodeJS.Timeout | null = null;
	private running = false;
	private chatConnected = false;
	private eventsConnected = false;
	private lastError: string | null = null;
	private live = false;
	private channelCache: { at: number; value: { title: string; game: string } } | null = null;
	private streamCache: { at: number; value: { live: boolean; viewers: number; startedAt: string | null } } | null = null;

	constructor(private readonly options: BotRuntimeOptions) {
		super();
		this.engine = new BotEngine(options.loadSettings(), this.createServices());
		this.presence = new PresenceTracker({
			fetchChatters: () => options.helix.getChatters(),
			rules: () => this.engine.settings.alertRules,
			isLive: () => this.live,
			isEnabled: () => this.running && this.engine.settings.enabled,
			canListViewers: () => options.helix.hasScope('broadcaster', CHATTERS_SCOPE),
			onArrival: (rule, chatter) => {
				void this.avatarFor(chatter.login).then((avatarUrl) =>
					this.engine.fireAlertRule(rule, { ...chatter, avatarUrl }).catch((error) => this.emit('log', 'error', `Règle « ${rule.name} » : ${error instanceof Error ? error.message : String(error)}`)),
				);
			},
			onChange: (present) => void this.emitPresence(present),
			onError: (message) => this.emit('log', 'warn', `Star tracker : ${message}`),
		});
	}

	/** Avatar d'un compte, gardé en mémoire. Son absence n'empêche jamais l'alerte. */
	private async avatarFor(login: string): Promise<string | undefined> {
		const known = this.avatars.get(login);
		if (known) return known;
		try {
			const user = await this.options.helix.getUserByLogin(login);
			if (user?.avatarUrl) this.avatars.set(login, user.avatarUrl);
			return user?.avatarUrl;
		} catch {
			return undefined;
		}
	}

	private async emitPresence(present: Chatter[]): Promise<void> {
		const withAvatars: PresentStar[] = await Promise.all(present.map(async (chatter) => ({ ...chatter, avatarUrl: await this.avatarFor(chatter.login) })));
		this.emit('presence', withAvatars);
		this.emitStatus();
	}

	/** Personnes présentes, avec leur avatar déjà connu. */
	presentStars(): PresentStar[] {
		return this.presence.status().present.map((chatter) => ({ ...chatter, avatarUrl: this.avatars.get(chatter.login) }));
	}

	status(): BotStatus {
		return {
			running: this.running,
			chatConnected: this.chatConnected,
			eventsConnected: this.eventsConnected,
			broadcaster: this.options.accounts.get('broadcaster')?.displayName ?? null,
			bot: this.options.accounts.get('bot')?.displayName ?? null,
			lastError: this.lastError,
			presence: {
				...this.presence.status(),
				present: this.presentStars(),
				// Connexion antérieure à l'ajout du Star tracker : il faut reconnecter la chaîne.
				missingScope: !!this.options.accounts.get('broadcaster') && !this.options.helix.hasScope('broadcaster', CHATTERS_SCOPE),
			},
		};
	}

	/** Connecte le chat et les événements. Le compte streamer est requis. */
	async start(): Promise<void> {
		if (this.running) return;
		const broadcaster = this.options.accounts.get('broadcaster');
		if (!broadcaster) throw new Error("Connecte d'abord ta chaîne Twitch.");

		this.running = true;
		this.lastError = null;
		const chatRole: TwitchRole = this.options.accounts.get('bot') ? 'bot' : 'broadcaster';
		const separateClients = chatRole === 'bot';

		this.chatClient = this.createClient('chat', async (sessionId) => {
			const chatter = this.options.helix.requireAccount(chatRole);
			await this.options.helix.subscribeEventSub(
				chatRole,
				'channel.chat.message',
				'1',
				{ broadcaster_user_id: broadcaster.userId, user_id: chatter.userId },
				sessionId,
			);
			if (!separateClients) await this.subscribeChannelEvents(sessionId);
		});
		this.chatClient.on('connected', () => {
			this.chatConnected = true;
			if (!separateClients) this.eventsConnected = true;
			this.emitStatus();
		});
		this.chatClient.on('disconnected', () => {
			this.chatConnected = false;
			if (!separateClients) this.eventsConnected = false;
			this.emitStatus();
		});
		this.chatClient.start();

		// Un abonnement EventSub utilise le jeton de son propriétaire : deux comptes, deux connexions.
		if (separateClients) {
			this.eventsClient = this.createClient('événements', (sessionId) => this.subscribeChannelEvents(sessionId));
			this.eventsClient.on('connected', () => {
				this.eventsConnected = true;
				this.emitStatus();
			});
			this.eventsClient.on('disconnected', () => {
				this.eventsConnected = false;
				this.emitStatus();
			});
			this.eventsClient.start();
		}

		this.timerHandle = setInterval(() => void this.engine.tickTimers(), TIMER_TICK_MS);
		this.timerHandle.unref?.();

		this.presenceHandle = setInterval(() => void this.presence.poll(), this.options.presencePollMs ?? PRESENCE_POLL_MS);
		this.presenceHandle.unref?.();

		this.options.helix
			.getStream()
			.then((stream) => {
				this.setLive(stream.live);
				void this.presence.poll();
			})
			.catch(() => {});

		this.emitStatus();
	}

	stop(): void {
		this.running = false;
		this.chatClient?.stop();
		this.eventsClient?.stop();
		this.chatClient = null;
		this.eventsClient = null;
		this.chatConnected = false;
		this.eventsConnected = false;
		if (this.timerHandle) clearInterval(this.timerHandle);
		this.timerHandle = null;
		if (this.presenceHandle) clearInterval(this.presenceHandle);
		this.presenceHandle = null;
		this.emitStatus();
	}

	private setLive(live: boolean): void {
		this.live = live;
		this.engine.setLive(live);
	}

	/** Reconnecte après un changement de compte. */
	async restart(): Promise<void> {
		this.stop();
		await this.start();
	}

	private createClient(label: string, subscribe: (sessionId: string) => Promise<void>): EventSubClient {
		const client = new EventSubClient({ subscribe, url: this.options.eventSubUrl, label });
		client.on('notification', (type: string, event: Record<string, unknown>) => this.onNotification(type, event));
		client.on('error', (error: Error) => {
			this.lastError = error.message;
			this.emit('log', 'error', `EventSub (${label}) : ${error.message}`);
			this.emitStatus();
		});
		client.on('revoked', (type: string, status: string) => {
			this.emit('log', 'warn', `Abonnement ${type} révoqué par Twitch (${status}).`);
		});
		return client;
	}

	/**
	 * Abonnements de chaîne. Chacun est tenté séparément : l'échec d'un seul (compte sans droit
	 * aux abonnés, par exemple) ne doit pas priver le bot des autres.
	 */
	private async subscribeChannelEvents(sessionId: string): Promise<void> {
		const id = this.options.helix.requireAccount('broadcaster').userId;
		const broadcasterOnly = { broadcaster_user_id: id };
		const subscriptions: [string, string, Record<string, string>][] = [
			['channel.follow', '2', { broadcaster_user_id: id, moderator_user_id: id }],
			['channel.subscribe', '1', broadcasterOnly],
			['channel.subscription.message', '1', broadcasterOnly],
			['channel.subscription.gift', '1', broadcasterOnly],
			['channel.cheer', '1', broadcasterOnly],
			['channel.raid', '1', { to_broadcaster_user_id: id }],
			['channel.channel_points_custom_reward_redemption.add', '1', broadcasterOnly],
			['stream.online', '1', broadcasterOnly],
			['stream.offline', '1', broadcasterOnly],
		];

		const results = await Promise.allSettled(
			subscriptions.map(([type, version, condition]) => this.options.helix.subscribeEventSub('broadcaster', type, version, condition, sessionId)),
		);
		results.forEach((result, index) => {
			if (result.status === 'rejected') {
				const type = subscriptions[index]?.[0];
				this.emit('log', 'warn', `Événement ${type} indisponible : ${result.reason instanceof Error ? result.reason.message : String(result.reason)}`);
			}
		});
	}

	private onNotification(type: string, event: Record<string, unknown>): void {
		if (type === 'channel.chat.message') {
			const message = toChatMessage(event);
			this.emit('chat', message);
			this.presence.noteChatter(message.login, message.displayName);
			void this.engine.handleMessage(message);
			return;
		}
		if (type === 'stream.online' || type === 'stream.offline') {
			this.streamCache = null;
			this.setLive(type === 'stream.online');
			// Nouveau direct : chacun peut de nouveau déclencher son alerte.
			if (type === 'stream.online') {
				this.presence.resetSession();
				void this.presence.poll();
			} else {
				void this.presence.poll();
			}
		}
		void this.engine.handleChannelEvent(type, event);
	}

	private emitStatus(): void {
		this.emit('status', this.status());
	}

	private createServices(): BotServices {
		const { helix, accounts, obs } = this.options;
		const chatAccount = () => accounts.get('bot') ?? accounts.get('broadcaster');

		return {
			botUserId: () => chatAccount()?.userId ?? null,
			botLogin: () => chatAccount()?.login ?? null,
			channelName: () => accounts.get('broadcaster')?.displayName ?? '',
			say: async (text, replyToId) => {
				await helix.sendChatMessage(text, replyToId);
				// EventSub renvoie aussi nos propres messages, ce qui les affiche dans l'application.
			},
			deleteMessage: (messageId) => helix.deleteMessage(messageId),
			timeoutUser: (userId, seconds, reason) => helix.timeoutUser(userId, seconds, reason),
			channelInfo: async () => {
				if (this.channelCache && Date.now() - this.channelCache.at < CHANNEL_CACHE_MS) return this.channelCache.value;
				const channel = await helix.getChannel();
				const value = { title: channel.title, game: channel.game };
				this.channelCache = { at: Date.now(), value };
				return value;
			},
			streamInfo: async () => {
				if (this.streamCache && Date.now() - this.streamCache.at < CHANNEL_CACHE_MS) return this.streamCache.value;
				const value = await helix.getStream();
				this.streamCache = { at: Date.now(), value };
				return value;
			},
			updateChannel: async ({ title, game }) => {
				let gameId: string | undefined;
				if (game) {
					const category = await helix.findCategory(game);
					if (!category) throw new Error(`Catégorie introuvable : ${game}`);
					gameId = category.id;
				}
				await helix.updateChannel({ title, gameId });
				this.channelCache = null;
			},
			followedAt: (userId) => helix.getFollowedAt(userId),
			createClip: async () => {
				const clip = await helix.createClip();
				return `https://clips.twitch.tv/${clip.id}`;
			},
			createMarker: (description) => helix.createMarker(description),
			shoutout: async (login) => {
				const user = await helix.getUserByLogin(login);
				if (!user) return false;
				await helix.shoutout(user.id);
				return true;
			},
			listScenes: async () => {
				const { scenes } = await obs.call<{ scenes: { sceneName: string }[] }>('GetSceneList');
				return scenes.map((scene) => scene.sceneName).reverse();
			},
			switchScene: async (scene) => {
				await obs.call('SetCurrentProgramScene', { sceneName: scene });
			},
			runAction: (action, render) => runObsAction(obs, action, render),
			askAi: (request) => this.options.askAi(request),
			persist: (settings) => this.options.saveSettings(settings),
			alert: (alert: BotAlert) => this.emit('alert', alert),
			log: (level, message) => this.emit('log', level, message),
		};
	}
}
