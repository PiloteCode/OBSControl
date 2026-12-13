// Client de l'API Twitch Helix : renouvelle les jetons et gère les limites de débit.
import type { TwitchAccount, TwitchAccountStore, TwitchAuth, TwitchRole } from './auth.js';

export class HelixError extends Error {
	override name = 'HelixError';
	constructor(
		message: string,
		readonly status: number,
	) {
		super(message);
	}
}

export interface ChannelInfo {
	title: string;
	game: string;
	gameId: string;
	tags: string[];
	language: string;
}

export interface StreamInfo {
	live: boolean;
	viewers: number;
	startedAt: string | null;
}

/** Renouvelle un jeton une minute avant son expiration. */
const REFRESH_MARGIN_MS = 60_000;

export interface TwitchUser {
	id: string;
	login: string;
	displayName: string;
	avatarUrl: string;
}

type Query = Record<string, string | number | string[] | undefined>;

/** Limite du nombre de pages lues, soit 20 000 spectateurs : largement assez pour repérer une liste. */
const MAX_CHATTER_PAGES = 20;

export class Helix {
	private readonly refreshing = new Map<TwitchRole, Promise<TwitchAccount>>();

	constructor(
		private readonly clientId: () => string,
		private readonly auth: TwitchAuth,
		private readonly accounts: TwitchAccountStore,
		private readonly baseUrl = 'https://api.twitch.tv/helix',
	) {}

	account(role: TwitchRole): TwitchAccount | null {
		return this.accounts.get(role);
	}

	/** Compte qui écrit dans le chat : le bot s'il existe, sinon le streamer. */
	chatRole(): TwitchRole {
		return this.accounts.get('bot') ? 'bot' : 'broadcaster';
	}

	requireAccount(role: TwitchRole): TwitchAccount {
		const account = this.accounts.get(role);
		if (!account) throw new HelixError(role === 'broadcaster' ? "Aucun compte Twitch connecté : connecte ta chaîne dans l'application OBSControl." : "Aucun compte bot connecté.", 401);
		return account;
	}

	/** Rend un jeton valide, en le renouvelant si besoin. Sert aussi à l'authentification EventSub. */
	async freshToken(role: TwitchRole, force = false): Promise<string> {
		const account = this.requireAccount(role);
		if (!force && account.expiresAt - Date.now() > REFRESH_MARGIN_MS) return account.accessToken;

		// Un jeton de rafraîchissement n'est utilisable qu'une fois : les appels simultanés partagent le même renouvellement.
		let pending = this.refreshing.get(role);
		if (!pending) {
			pending = this.auth
				.refresh(account)
				.then((updated) => {
					this.accounts.set(role, updated);
					return updated;
				})
				.finally(() => this.refreshing.delete(role));
			this.refreshing.set(role, pending);
		}
		return (await pending).accessToken;
	}

	async request<T>(method: string, path: string, options: { query?: Query; body?: unknown; role?: TwitchRole } = {}): Promise<T> {
		const role = options.role ?? 'broadcaster';
		const url = new URL(this.baseUrl + path);
		for (const [name, value] of Object.entries(options.query ?? {})) {
			if (Array.isArray(value)) for (const entry of value) url.searchParams.append(name, entry);
			else if (value !== undefined && value !== '') url.searchParams.set(name, String(value));
		}

		const send = async (token: string) =>
			fetch(url, {
				method,
				headers: {
					authorization: `Bearer ${token}`,
					'client-id': this.clientId(),
					...(options.body ? { 'content-type': 'application/json' } : {}),
				},
				body: options.body ? JSON.stringify(options.body) : undefined,
			});

		let response = await send(await this.freshToken(role));
		if (response.status === 401) response = await send(await this.freshToken(role, true));
		if (response.status === 429) {
			const reset = Number(response.headers.get('ratelimit-reset')) * 1000;
			const waitMs = Number.isFinite(reset) && reset > 0 ? Math.min(Math.max(reset - Date.now(), 250), 10_000) : 1000;
			await new Promise((resolve) => setTimeout(resolve, waitMs));
			response = await send(await this.freshToken(role));
		}

		if (!response.ok) {
			let message = `HTTP ${response.status}`;
			try {
				const body = (await response.json()) as { message?: string };
				if (body.message) message = body.message;
			} catch {
				// corps vide ou non JSON
			}
			throw new HelixError(`Twitch ${method} ${path} : ${message}`, response.status);
		}
		if (response.status === 204) return undefined as T;
		const text = await response.text();
		return (text ? JSON.parse(text) : undefined) as T;
	}

	private get broadcasterId(): string {
		return this.requireAccount('broadcaster').userId;
	}

	async getUserByLogin(login: string): Promise<TwitchUser | null> {
		return (await this.getUsers([login]))[0] ?? null;
	}

	/** Comptes correspondant à ces pseudos. Les pseudos inconnus sont simplement absents du résultat. */
	async getUsers(logins: string[]): Promise<TwitchUser[]> {
		const users: TwitchUser[] = [];
		const cleaned = logins.map((login) => login.replace(/^@/, '').toLowerCase()).filter(Boolean);
		for (let i = 0; i < cleaned.length; i += 100) {
			const { data } = await this.request<{ data: { id: string; login: string; display_name: string; profile_image_url: string }[] }>('GET', '/users', {
				query: { login: cleaned.slice(i, i + 100) },
			});
			for (const user of data) users.push({ id: user.id, login: user.login, displayName: user.display_name, avatarUrl: user.profile_image_url });
		}
		return users;
	}

	/** Vrai si le compte a accordé cette autorisation. Une connexion plus ancienne peut ne pas l'avoir. */
	hasScope(role: TwitchRole, scope: string): boolean {
		return this.accounts.get(role)?.scopes.includes(scope) ?? false;
	}

	/** Spectateurs connectés au chat. Exige l'autorisation moderator:read:chatters. */
	async getChatters(): Promise<{ login: string; displayName: string }[]> {
		const id = this.broadcasterId;
		const chatters: { login: string; displayName: string }[] = [];
		let after: string | undefined;
		for (let page = 0; page < MAX_CHATTER_PAGES; page++) {
			const response = await this.request<{ data: { user_login: string; user_name: string }[]; pagination?: { cursor?: string } }>('GET', '/chat/chatters', {
				query: { broadcaster_id: id, moderator_id: id, first: 1000, after },
			});
			for (const chatter of response.data) chatters.push({ login: chatter.user_login, displayName: chatter.user_name });
			after = response.pagination?.cursor;
			if (!after) break;
		}
		return chatters;
	}

	async getChannel(): Promise<ChannelInfo> {
		const { data } = await this.request<{
			data: { title: string; game_name: string; game_id: string; tags: string[]; broadcaster_language: string }[];
		}>('GET', '/channels', { query: { broadcaster_id: this.broadcasterId } });
		const channel = data[0];
		if (!channel) throw new HelixError('Chaîne introuvable.', 404);
		return {
			title: channel.title,
			game: channel.game_name,
			gameId: channel.game_id,
			tags: channel.tags ?? [],
			language: channel.broadcaster_language,
		};
	}

	async updateChannel(change: { title?: string; gameId?: string; tags?: string[] }): Promise<void> {
		await this.request('PATCH', '/channels', {
			query: { broadcaster_id: this.broadcasterId },
			body: {
				...(change.title !== undefined ? { title: change.title } : {}),
				...(change.gameId !== undefined ? { game_id: change.gameId } : {}),
				...(change.tags !== undefined ? { tags: change.tags } : {}),
			},
		});
	}

	async getStream(): Promise<StreamInfo> {
		const { data } = await this.request<{ data: { viewer_count: number; started_at: string }[] }>('GET', '/streams', {
			query: { user_id: this.broadcasterId },
		});
		const stream = data[0];
		return stream ? { live: true, viewers: stream.viewer_count, startedAt: stream.started_at } : { live: false, viewers: 0, startedAt: null };
	}

	async findCategory(name: string): Promise<{ id: string; name: string } | null> {
		const { data } = await this.request<{ data: { id: string; name: string }[] }>('GET', '/search/categories', {
			query: { query: name, first: 20 },
		});
		const wanted = name.trim().toLowerCase();
		return data.find((category) => category.name.toLowerCase() === wanted) ?? data[0] ?? null;
	}

	async getStreamKey(): Promise<string> {
		const { data } = await this.request<{ data: { stream_key: string }[] }>('GET', '/streams/key', {
			query: { broadcaster_id: this.broadcasterId },
		});
		const key = data[0]?.stream_key;
		if (!key) throw new HelixError('Twitch n\'a pas renvoyé de clé de stream.', 404);
		return key;
	}

	async sendChatMessage(message: string, replyToId?: string): Promise<void> {
		const role = this.chatRole();
		const { data } = await this.request<{ data: { is_sent: boolean; drop_reason?: { message: string } | null }[] }>('POST', '/chat/messages', {
			role,
			body: {
				broadcaster_id: this.broadcasterId,
				sender_id: this.requireAccount(role).userId,
				message,
				...(replyToId ? { reply_parent_message_id: replyToId } : {}),
			},
		});
		const result = data[0];
		if (result && !result.is_sent) throw new HelixError(`Message non envoyé : ${result.drop_reason?.message ?? 'raison inconnue'}`, 400);
	}

	async deleteMessage(messageId: string): Promise<void> {
		const role = this.chatRole();
		await this.request('DELETE', '/moderation/chat', {
			role,
			query: { broadcaster_id: this.broadcasterId, moderator_id: this.requireAccount(role).userId, message_id: messageId },
		});
	}

	async timeoutUser(userId: string, seconds: number, reason: string): Promise<void> {
		const role = this.chatRole();
		await this.request('POST', '/moderation/bans', {
			role,
			query: { broadcaster_id: this.broadcasterId, moderator_id: this.requireAccount(role).userId },
			body: { data: { user_id: userId, duration: seconds, reason: reason.slice(0, 500) } },
		});
	}

	async createClip(): Promise<{ id: string; editUrl: string }> {
		const { data } = await this.request<{ data: { id: string; edit_url: string }[] }>('POST', '/clips', {
			query: { broadcaster_id: this.broadcasterId },
		});
		const clip = data[0];
		if (!clip) throw new HelixError('Twitch n\'a pas créé le clip.', 500);
		return { id: clip.id, editUrl: clip.edit_url };
	}

	async createMarker(description?: string): Promise<void> {
		await this.request('POST', '/streams/markers', {
			body: { user_id: this.broadcasterId, ...(description ? { description: description.slice(0, 140) } : {}) },
		});
	}

	async shoutout(toUserId: string): Promise<void> {
		await this.request('POST', '/chat/shoutouts', {
			query: { from_broadcaster_id: this.broadcasterId, to_broadcaster_id: toUserId, moderator_id: this.broadcasterId },
		});
	}

	async announce(message: string, color?: string): Promise<void> {
		await this.request('POST', '/chat/announcements', {
			query: { broadcaster_id: this.broadcasterId, moderator_id: this.broadcasterId },
			body: { message: message.slice(0, 500), ...(color ? { color } : {}) },
		});
	}

	async startRaid(toUserId: string): Promise<void> {
		await this.request('POST', '/raids', {
			query: { from_broadcaster_id: this.broadcasterId, to_broadcaster_id: toUserId },
		});
	}

	async startCommercial(lengthSec: number): Promise<void> {
		await this.request('POST', '/channels/commercial', {
			body: { broadcaster_id: this.broadcasterId, length: lengthSec },
		});
	}

	/** Date de suivi d'un spectateur, null s'il ne suit pas la chaîne. */
	async getFollowedAt(userId: string): Promise<string | null> {
		const { data } = await this.request<{ data: { followed_at: string }[] }>('GET', '/channels/followers', {
			query: { broadcaster_id: this.broadcasterId, user_id: userId },
		});
		return data[0]?.followed_at ?? null;
	}

	async subscribeEventSub(role: TwitchRole, type: string, version: string, condition: Record<string, string>, sessionId: string): Promise<void> {
		await this.request('POST', '/eventsub/subscriptions', {
			role,
			body: { type, version, condition, transport: { method: 'websocket', session_id: sessionId } },
		});
	}
}
