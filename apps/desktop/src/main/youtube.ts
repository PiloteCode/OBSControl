// YouTube : connexion OAuth (boucle locale + PKCE) et gestion du direct via l'API Data v3.
// Optionnel : le multistream n'a besoin que d'une clé de stream. Ceci sert au titre, à la description, à la visibilité.
import { createHash, randomBytes } from 'node:crypto';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import type { Store, YouTubeTokens } from './store.js';

const AUTH_URL = 'https://accounts.google.com/o/oauth2/v2/auth';
const TOKEN_URL = 'https://oauth2.googleapis.com/token';
const API = 'https://www.googleapis.com/youtube/v3';
const SCOPE = 'https://www.googleapis.com/auth/youtube';
const LOGIN_TIMEOUT_MS = 5 * 60_000;

interface TokenResponse {
	access_token: string;
	refresh_token?: string;
	expires_in: number;
}

export interface YouTubeBroadcast {
	id: string;
	title: string;
	description: string;
	privacy: string;
	lifeCycle: string;
	url: string;
}

function base64Url(buffer: Buffer): string {
	return buffer.toString('base64url');
}

export class YouTubeService {
	constructor(
		private readonly store: Store,
		private readonly openExternal: (url: string) => void,
	) {}

	get connected(): boolean {
		return !!this.store.secrets().youtubeTokens;
	}

	private credentials(): { clientId: string; clientSecret: string } {
		const clientId = this.store.settings.youtubeClientId;
		const clientSecret = this.store.secrets().youtubeSecret;
		if (!clientId || !clientSecret) throw new Error("Renseigne le Client ID et le secret Google dans les réglages de l'application.");
		return { clientId, clientSecret };
	}

	/** Ouvre le navigateur, attend le retour sur un port local, puis enregistre les jetons. */
	async connect(): Promise<void> {
		const { clientId, clientSecret } = this.credentials();
		const verifier = base64Url(randomBytes(32));
		const challenge = base64Url(createHash('sha256').update(verifier).digest());
		const state = base64Url(randomBytes(16));

		const { code, redirectUri } = await new Promise<{ code: string; redirectUri: string }>((resolve, reject) => {
			const server = createServer((req, res) => {
				const url = new URL(req.url ?? '/', 'http://127.0.0.1');
				if (url.pathname !== '/callback') {
					res.writeHead(404).end();
					return;
				}
				const finish = (title: string) => {
					res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
					res.end(`<!doctype html><meta charset="utf-8"><title>OBSControl</title><body style="font-family:sans-serif;background:#111;color:#eee;padding:48px"><h2>${title}</h2><p>Tu peux fermer cette page.</p></body>`);
					clearTimeout(timer);
					server.close();
				};
				if (url.searchParams.get('state') !== state) {
					finish('Connexion refusée');
					reject(new Error('Réponse de Google invalide (state).'));
					return;
				}
				const error = url.searchParams.get('error');
				const received = url.searchParams.get('code');
				if (error || !received) {
					finish('Connexion annulée');
					reject(new Error(`Connexion YouTube refusée : ${error ?? 'code absent'}`));
					return;
				}
				finish('Compte YouTube connecté');
				resolve({ code: received, redirectUri: `http://127.0.0.1:${(server.address() as AddressInfo).port}/callback` });
			});

			const timer = setTimeout(() => {
				server.close();
				reject(new Error('Connexion YouTube expirée.'));
			}, LOGIN_TIMEOUT_MS);

			server.listen(0, '127.0.0.1', () => {
				const port = (server.address() as AddressInfo).port;
				const auth = new URL(AUTH_URL);
				auth.searchParams.set('client_id', clientId);
				auth.searchParams.set('redirect_uri', `http://127.0.0.1:${port}/callback`);
				auth.searchParams.set('response_type', 'code');
				auth.searchParams.set('scope', SCOPE);
				auth.searchParams.set('access_type', 'offline');
				auth.searchParams.set('prompt', 'consent');
				auth.searchParams.set('state', state);
				auth.searchParams.set('code_challenge', challenge);
				auth.searchParams.set('code_challenge_method', 'S256');
				this.openExternal(auth.toString());
			});
		});

		const token = await this.tokenRequest({
			client_id: clientId,
			client_secret: clientSecret,
			code,
			code_verifier: verifier,
			grant_type: 'authorization_code',
			redirect_uri: redirectUri,
		});
		if (!token.refresh_token) throw new Error("Google n'a pas fourni de jeton de renouvellement. Réessaie.");
		this.saveTokens(token, token.refresh_token);
	}

	disconnect(): void {
		this.store.updateSecrets({ youtubeTokens: undefined });
	}

	private saveTokens(token: TokenResponse, refreshToken: string): string {
		const tokens: YouTubeTokens = {
			accessToken: token.access_token,
			refreshToken,
			expiresAt: Date.now() + token.expires_in * 1000,
		};
		this.store.updateSecrets({ youtubeTokens: tokens });
		return tokens.accessToken;
	}

	private async tokenRequest(values: Record<string, string>): Promise<TokenResponse> {
		const response = await fetch(TOKEN_URL, { method: 'POST', body: new URLSearchParams(values) });
		if (!response.ok) throw new Error(`Google a refusé l'authentification (${response.status}) : reconnecte le compte YouTube.`);
		return (await response.json()) as TokenResponse;
	}

	private async accessToken(): Promise<string> {
		const tokens = this.store.secrets().youtubeTokens;
		if (!tokens) throw new Error("Compte YouTube non connecté : connecte-le dans les réglages de l'application.");
		if (tokens.expiresAt - Date.now() > 60_000) return tokens.accessToken;
		const { clientId, clientSecret } = this.credentials();
		const token = await this.tokenRequest({
			client_id: clientId,
			client_secret: clientSecret,
			grant_type: 'refresh_token',
			refresh_token: tokens.refreshToken,
		});
		return this.saveTokens(token, token.refresh_token ?? tokens.refreshToken);
	}

	private async api<T>(method: string, path: string, query: Record<string, string>, body?: unknown): Promise<T> {
		const url = new URL(API + path);
		for (const [name, value] of Object.entries(query)) url.searchParams.set(name, value);
		const response = await fetch(url, {
			method,
			headers: {
				authorization: `Bearer ${await this.accessToken()}`,
				...(body ? { 'content-type': 'application/json' } : {}),
			},
			body: body ? JSON.stringify(body) : undefined,
		});
		if (!response.ok) {
			let detail = `HTTP ${response.status}`;
			try {
				const parsed = (await response.json()) as { error?: { message?: string } };
				if (parsed.error?.message) detail = parsed.error.message;
			} catch {
				// corps non JSON
			}
			throw new Error(`YouTube : ${detail}`);
		}
		return (await response.json()) as T;
	}

	/** Le direct en cours ; à défaut, le prochain programmé ou le direct permanent. */
	async getBroadcast(): Promise<YouTubeBroadcast | null> {
		type Item = {
			id: string;
			snippet: { title: string; description: string };
			status: { privacyStatus: string; lifeCycleStatus: string };
		};
		const list = (query: Record<string, string>) =>
			this.api<{ items?: Item[] }>('GET', '/liveBroadcasts', { part: 'id,snippet,status', maxResults: '10', ...query });

		const active = await list({ broadcastStatus: 'active', broadcastType: 'all' });
		let item = active.items?.[0];
		if (!item) {
			const mine = await list({ mine: 'true', broadcastType: 'all' });
			item = mine.items?.find((entry) => ['ready', 'testing', 'created'].includes(entry.status.lifeCycleStatus)) ?? mine.items?.[0];
		}
		if (!item) return null;
		return {
			id: item.id,
			title: item.snippet.title,
			description: item.snippet.description,
			privacy: item.status.privacyStatus,
			lifeCycle: item.status.lifeCycleStatus,
			url: `https://www.youtube.com/watch?v=${item.id}`,
		};
	}

	/** Passe par videos.update, seule méthode valable aussi pour le direct permanent. */
	async updateBroadcast(change: { title?: string; description?: string; privacy?: string }): Promise<YouTubeBroadcast> {
		const broadcast = await this.getBroadcast();
		if (!broadcast) throw new Error('Aucun direct YouTube trouvé : crée-en un dans YouTube Studio.');

		const { items } = await this.api<{ items?: { snippet: { title: string; description: string; categoryId: string; tags?: string[] } }[] }>('GET', '/videos', {
			part: 'snippet',
			id: broadcast.id,
		});
		const video = items?.[0];
		if (!video) throw new Error('Vidéo du direct introuvable.');

		const parts = ['snippet'];
		const body: Record<string, unknown> = {
			id: broadcast.id,
			snippet: {
				title: change.title ?? video.snippet.title,
				description: change.description ?? video.snippet.description,
				categoryId: video.snippet.categoryId,
				tags: video.snippet.tags,
			},
		};
		if (change.privacy) {
			parts.push('status');
			body.status = { privacyStatus: change.privacy };
		}
		await this.api('PUT', '/videos', { part: parts.join(',') }, body);
		return (await this.getBroadcast()) ?? broadcast;
	}

	/** Clé et serveur du flux YouTube par défaut. */
	async getStreamKey(): Promise<{ server: string; key: string }> {
		const { items } = await this.api<{ items?: { cdn?: { ingestionInfo?: { streamName?: string; rtmpsIngestionAddress?: string; ingestionAddress?: string } } }[] }>(
			'GET',
			'/liveStreams',
			{ part: 'cdn', mine: 'true', maxResults: '5' },
		);
		const info = items?.find((item) => item.cdn?.ingestionInfo?.streamName)?.cdn?.ingestionInfo;
		if (!info?.streamName) throw new Error('Aucun flux trouvé sur ce compte YouTube : crée-en un dans YouTube Studio.');
		return { server: info.rtmpsIngestionAddress ?? info.ingestionAddress ?? 'rtmps://a.rtmps.youtube.com:443/live2', key: info.streamName };
	}
}
