// Connexion Twitch par code d'appareil (Device Code Flow) : aucun secret ni serveur de redirection.
// L'utilisateur crée une application « publique » sur dev.twitch.tv et n'a besoin que de son Client ID.

/** Compte du streamer : gestion de la chaîne et événements. */
export const BROADCASTER_SCOPES = [
	'channel:manage:broadcast',
	'channel:read:subscriptions',
	'channel:read:redemptions',
	'channel:read:stream_key',
	'channel:edit:commercial',
	'channel:manage:raids',
	'clips:edit',
	'bits:read',
	'moderator:read:followers',
	'moderator:read:chatters',
	'moderator:manage:shoutouts',
	'moderator:manage:announcements',
	'moderator:manage:banned_users',
	'moderator:manage:chat_messages',
	'user:read:chat',
	'user:write:chat',
];

/** Compte du bot, s'il est distinct : discuter et modérer. */
export const BOT_SCOPES = ['user:read:chat', 'user:write:chat', 'moderator:manage:banned_users', 'moderator:manage:chat_messages'];

export interface TwitchAccount {
	accessToken: string;
	refreshToken: string;
	/** Horodatage d'expiration du jeton d'accès, en millisecondes. */
	expiresAt: number;
	scopes: string[];
	userId: string;
	login: string;
	displayName: string;
}

export type TwitchRole = 'broadcaster' | 'bot';

export interface TwitchAccountStore {
	get(role: TwitchRole): TwitchAccount | null;
	set(role: TwitchRole, account: TwitchAccount | null): void;
}

export interface DeviceCode {
	deviceCode: string;
	userCode: string;
	verificationUri: string;
	expiresInSec: number;
	intervalSec: number;
}

interface TokenResponse {
	access_token: string;
	refresh_token: string;
	expires_in: number;
	scope?: string[] | string;
}

export class TwitchAuthError extends Error {
	override name = 'TwitchAuthError';
}

export interface TwitchAuthOptions {
	/** Remplacé par les tests. */
	idBaseUrl?: string;
	helixBaseUrl?: string;
}

const DEFAULT_ID_BASE = 'https://id.twitch.tv/oauth2';
const DEFAULT_HELIX_BASE = 'https://api.twitch.tv/helix';

function form(values: Record<string, string>): URLSearchParams {
	return new URLSearchParams(values);
}

async function readError(response: Response): Promise<string> {
	try {
		const body = (await response.json()) as { message?: string; error?: string };
		return body.message ?? body.error ?? `HTTP ${response.status}`;
	} catch {
		return `HTTP ${response.status}`;
	}
}

export class TwitchAuth {
	private readonly idBase: string;
	private readonly helixBase: string;

	constructor(
		private readonly clientId: () => string,
		options: TwitchAuthOptions = {},
	) {
		this.idBase = options.idBaseUrl ?? DEFAULT_ID_BASE;
		this.helixBase = options.helixBaseUrl ?? DEFAULT_HELIX_BASE;
	}

	private requireClientId(): string {
		const id = this.clientId();
		if (!id) throw new TwitchAuthError("Client ID Twitch manquant : renseigne-le dans les réglages de l'application.");
		return id;
	}

	async startDeviceFlow(scopes: string[]): Promise<DeviceCode> {
		const response = await fetch(`${this.idBase}/device`, {
			method: 'POST',
			body: form({ client_id: this.requireClientId(), scopes: scopes.join(' ') }),
		});
		if (!response.ok) throw new TwitchAuthError(`Twitch a refusé la demande de connexion : ${await readError(response)}`);
		const body = (await response.json()) as {
			device_code: string;
			user_code: string;
			verification_uri: string;
			expires_in: number;
			interval: number;
		};
		return {
			deviceCode: body.device_code,
			userCode: body.user_code,
			verificationUri: body.verification_uri,
			expiresInSec: body.expires_in,
			intervalSec: body.interval,
		};
	}

	/** Attend que l'utilisateur valide le code, puis rend le compte connecté. */
	async waitForDeviceAuthorization(code: DeviceCode, scopes: string[], signal?: AbortSignal): Promise<TwitchAccount> {
		const clientId = this.requireClientId();
		const deadline = Date.now() + code.expiresInSec * 1000;
		let delayMs = Math.max(code.intervalSec, 1) * 1000;

		while (Date.now() < deadline) {
			await abortableSleep(delayMs, signal);
			const response = await fetch(`${this.idBase}/token`, {
				method: 'POST',
				body: form({
					client_id: clientId,
					scopes: scopes.join(' '),
					device_code: code.deviceCode,
					grant_type: 'urn:ietf:params:oauth:grant-type:device_code',
				}),
			});
			if (response.ok) return this.toAccount((await response.json()) as TokenResponse, scopes);

			const message = await readError(response);
			if (message === 'authorization_pending') continue;
			if (message === 'slow_down') {
				delayMs += 5000;
				continue;
			}
			throw new TwitchAuthError(`Connexion Twitch refusée : ${message}`);
		}
		throw new TwitchAuthError('Le code de connexion Twitch a expiré. Recommence.');
	}

	async refresh(account: TwitchAccount): Promise<TwitchAccount> {
		const response = await fetch(`${this.idBase}/token`, {
			method: 'POST',
			body: form({
				client_id: this.requireClientId(),
				grant_type: 'refresh_token',
				refresh_token: account.refreshToken,
			}),
		});
		if (!response.ok) {
			throw new TwitchAuthError(`La session Twitch de ${account.login} a expiré : reconnecte ce compte (${await readError(response)}).`);
		}
		const body = (await response.json()) as TokenResponse;
		return {
			...account,
			accessToken: body.access_token,
			refreshToken: body.refresh_token ?? account.refreshToken,
			expiresAt: Date.now() + body.expires_in * 1000,
			scopes: normalizeScopes(body.scope) ?? account.scopes,
		};
	}

	private async toAccount(token: TokenResponse, requestedScopes: string[]): Promise<TwitchAccount> {
		const response = await fetch(`${this.helixBase}/users`, {
			headers: { authorization: `Bearer ${token.access_token}`, 'client-id': this.requireClientId() },
		});
		if (!response.ok) throw new TwitchAuthError(`Impossible de lire le compte Twitch : ${await readError(response)}`);
		const { data } = (await response.json()) as { data: { id: string; login: string; display_name: string }[] };
		const user = data[0];
		if (!user) throw new TwitchAuthError('Compte Twitch introuvable.');
		return {
			accessToken: token.access_token,
			refreshToken: token.refresh_token,
			expiresAt: Date.now() + token.expires_in * 1000,
			scopes: normalizeScopes(token.scope) ?? requestedScopes,
			userId: user.id,
			login: user.login,
			displayName: user.display_name,
		};
	}
}

function normalizeScopes(scope: TokenResponse['scope']): string[] | null {
	if (Array.isArray(scope)) return scope;
	if (typeof scope === 'string') return scope.split(' ').filter(Boolean);
	return null;
}

function abortableSleep(ms: number, signal?: AbortSignal): Promise<void> {
	return new Promise((resolve, reject) => {
		if (signal?.aborted) {
			reject(new TwitchAuthError('Connexion annulée.'));
			return;
		}
		const timer = setTimeout(resolve, ms);
		signal?.addEventListener(
			'abort',
			() => {
				clearTimeout(timer);
				reject(new TwitchAuthError('Connexion annulée.'));
			},
			{ once: true },
		);
	});
}
