// Le code réseau Twitch, testé contre de faux serveurs locaux (HTTP et WebSocket).
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { WebSocketServer, type WebSocket as ServerSocket } from 'ws';
import { TwitchAuth, type TwitchAccount, type TwitchAccountStore, type TwitchRole } from '../../src/twitch/auth.js';
import { EventSubClient } from '../../src/twitch/eventsub.js';
import { Helix, HelixError } from '../../src/twitch/helix.js';

type Handler = (req: IncomingMessage, res: ServerResponse, body: string) => void;
const servers: Server[] = [];
const sockets: WebSocketServer[] = [];
const clients: EventSubClient[] = [];

async function startHttp(handler: Handler): Promise<string> {
	const server = createServer((req, res) => {
		let body = '';
		req.on('data', (chunk) => (body += chunk));
		req.on('end', () => handler(req, res, body));
	});
	await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
	servers.push(server);
	return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}

function json(res: ServerResponse, status: number, value: unknown): void {
	res.writeHead(status, { 'content-type': 'application/json' });
	res.end(JSON.stringify(value));
}

afterEach(async () => {
	for (const client of clients.splice(0)) client.stop();
	for (const wss of sockets.splice(0)) {
		for (const socket of wss.clients) socket.terminate();
		wss.close();
	}
	for (const server of servers.splice(0)) {
		server.closeAllConnections();
		server.close();
	}
});

function memoryStore(initial: Partial<Record<TwitchRole, TwitchAccount>> = {}): TwitchAccountStore & { data: Partial<Record<TwitchRole, TwitchAccount | null>> } {
	const data: Partial<Record<TwitchRole, TwitchAccount | null>> = { ...initial };
	return {
		data,
		get: (role) => data[role] ?? null,
		set: (role, account) => {
			data[role] = account;
		},
	};
}

const account = (overrides: Partial<TwitchAccount> = {}): TwitchAccount => ({
	accessToken: 'jeton',
	refreshToken: 'rafraichir',
	expiresAt: Date.now() + 3_600_000,
	scopes: [],
	userId: '100',
	login: 'streamer',
	displayName: 'Streamer',
	...overrides,
});

describe('connexion par code d\'appareil', () => {
	it('attend la validation puis rend le compte', async () => {
		let polls = 0;
		const base = await startHttp((req, res, body) => {
			if (req.url === '/oauth2/device') {
				expect(new URLSearchParams(body).get('client_id')).toBe('mon-client');
				json(res, 200, { device_code: 'dc', user_code: 'ABCD', verification_uri: 'https://twitch.tv/activate', expires_in: 60, interval: 0 });
			} else if (req.url === '/oauth2/token') {
				polls++;
				if (polls < 3) json(res, 400, { status: 400, message: 'authorization_pending' });
				else json(res, 200, { access_token: 'at', refresh_token: 'rt', expires_in: 3600, scope: ['user:read:chat'] });
			} else if (req.url === '/helix/users') {
				expect(req.headers.authorization).toBe('Bearer at');
				json(res, 200, { data: [{ id: '42', login: 'moi', display_name: 'Moi' }] });
			} else json(res, 404, {});
		});
		const auth = new TwitchAuth(() => 'mon-client', { idBaseUrl: `${base}/oauth2`, helixBaseUrl: `${base}/helix` });
		const code = await auth.startDeviceFlow(['user:read:chat']);
		expect(code.userCode).toBe('ABCD');
		const connected = await auth.waitForDeviceAuthorization({ ...code, intervalSec: 0.01 }, ['user:read:chat']);
		expect(connected).toMatchObject({ accessToken: 'at', refreshToken: 'rt', userId: '42', login: 'moi', scopes: ['user:read:chat'] });
		expect(polls).toBe(3);
	});

	it('remonte un refus', async () => {
		const base = await startHttp((_req, res) => json(res, 400, { message: 'invalid device code' }));
		const auth = new TwitchAuth(() => 'c', { idBaseUrl: base });
		await expect(
			auth.waitForDeviceAuthorization({ deviceCode: 'x', userCode: 'y', verificationUri: '', expiresInSec: 5, intervalSec: 0.01 }, []),
		).rejects.toThrow(/invalid device code/);
	});

	it('peut être annulée', async () => {
		const base = await startHttp((_req, res) => json(res, 400, { message: 'authorization_pending' }));
		const auth = new TwitchAuth(() => 'c', { idBaseUrl: base });
		const controller = new AbortController();
		const promise = auth.waitForDeviceAuthorization({ deviceCode: 'x', userCode: 'y', verificationUri: '', expiresInSec: 60, intervalSec: 0.05 }, [], controller.signal);
		setTimeout(() => controller.abort(), 10);
		await expect(promise).rejects.toThrow(/annulée/);
	});

	it('exige un Client ID', async () => {
		const auth = new TwitchAuth(() => '');
		await expect(auth.startDeviceFlow([])).rejects.toThrow(/Client ID/);
	});
});

describe('API Helix', () => {
	function setup(handler: Handler, store = memoryStore({ broadcaster: account() })) {
		return startHttp(handler).then((base) => {
			const auth = new TwitchAuth(() => 'cid', { idBaseUrl: `${base}/oauth2`, helixBaseUrl: `${base}/helix` });
			return { helix: new Helix(() => 'cid', auth, store, `${base}/helix`), store };
		});
	}

	it('envoie les bons en-têtes', async () => {
		const { helix } = await setup((req, res) => {
			expect(req.headers.authorization).toBe('Bearer jeton');
			expect(req.headers['client-id']).toBe('cid');
			json(res, 200, { data: [{ title: 'T', game_name: 'G', game_id: '1', tags: ['a'], broadcaster_language: 'fr' }] });
		});
		await expect(helix.getChannel()).resolves.toEqual({ title: 'T', game: 'G', gameId: '1', tags: ['a'], language: 'fr' });
	});

	it('renouvelle un jeton expiré et l\'enregistre', async () => {
		const store = memoryStore({ broadcaster: account({ expiresAt: Date.now() - 1000 }) });
		const { helix } = await setup((req, res) => {
			if (req.url === '/oauth2/token') json(res, 200, { access_token: 'neuf', refresh_token: 'rt2', expires_in: 3600 });
			else {
				expect(req.headers.authorization).toBe('Bearer neuf');
				json(res, 200, { data: [] });
			}
		}, store);
		await helix.getStream();
		expect(store.data.broadcaster?.accessToken).toBe('neuf');
		expect(store.data.broadcaster?.refreshToken).toBe('rt2');
	});

	it('renouvelle et réessaie après un 401', async () => {
		let calls = 0;
		const { helix } = await setup((req, res) => {
			if (req.url === '/oauth2/token') json(res, 200, { access_token: 'neuf', refresh_token: 'rt2', expires_in: 3600 });
			else {
				calls++;
				if (calls === 1) json(res, 401, { message: 'invalid token' });
				else json(res, 200, { data: [] });
			}
		});
		await expect(helix.getStream()).resolves.toEqual({ live: false, viewers: 0, startedAt: null });
		expect(calls).toBe(2);
	});

	it('des appels simultanés ne consomment qu\'un seul renouvellement', async () => {
		let refreshes = 0;
		const store = memoryStore({ broadcaster: account({ expiresAt: 0 }) });
		const { helix } = await setup((req, res) => {
			if (req.url === '/oauth2/token') {
				refreshes++;
				setTimeout(() => json(res, 200, { access_token: 'neuf', refresh_token: 'rt2', expires_in: 3600 }), 20);
			} else json(res, 200, { data: [] });
		}, store);
		await Promise.all([helix.getStream(), helix.getStream(), helix.getStream()]);
		expect(refreshes).toBe(1);
	});

	it('patiente et réessaie après un 429', async () => {
		let calls = 0;
		const { helix } = await setup((_req, res) => {
			calls++;
			if (calls === 1) {
				res.writeHead(429, { 'ratelimit-reset': String(Math.floor(Date.now() / 1000)) });
				res.end('{}');
			} else json(res, 200, { data: [] });
		});
		await helix.getStream();
		expect(calls).toBe(2);
	});

	it('rend une erreur explicite', async () => {
		const { helix } = await setup((_req, res) => json(res, 403, { message: 'Missing scope' }));
		const error = await helix.getChannel().catch((e) => e);
		expect(error).toBeInstanceOf(HelixError);
		expect(error.status).toBe(403);
		expect(error.message).toContain('Missing scope');
	});

	it('exige un compte connecté', async () => {
		const { helix } = await setup((_req, res) => json(res, 200, {}), memoryStore());
		await expect(helix.getStream()).rejects.toThrow(/connecte ta chaîne/);
	});

	it('écrit dans le chat avec le compte bot quand il existe', async () => {
		const store = memoryStore({ broadcaster: account(), bot: account({ accessToken: 'jeton-bot', userId: '200', login: 'bot' }) });
		let body: Record<string, unknown> = {};
		const { helix } = await setup((req, res, raw) => {
			expect(req.headers.authorization).toBe('Bearer jeton-bot');
			body = JSON.parse(raw);
			json(res, 200, { data: [{ is_sent: true }] });
		}, store);
		await helix.sendChatMessage('salut', 'parent');
		expect(body).toEqual({ broadcaster_id: '100', sender_id: '200', message: 'salut', reply_parent_message_id: 'parent' });
	});

	it('signale un message refusé par Twitch', async () => {
		const { helix } = await setup((_req, res) => json(res, 200, { data: [{ is_sent: false, drop_reason: { message: 'AutoMod' } }] }));
		await expect(helix.sendChatMessage('x')).rejects.toThrow(/AutoMod/);
	});

	it('choisit la catégorie exacte', async () => {
		const { helix } = await setup((_req, res) => json(res, 200, { data: [{ id: '1', name: 'Minecraft Dungeons' }, { id: '2', name: 'Minecraft' }] }));
		await expect(helix.findCategory('minecraft')).resolves.toEqual({ id: '2', name: 'Minecraft' });
	});
});

describe('EventSub', () => {
	interface FakeTwitch {
		url: string;
		connections: ServerSocket[];
		wss: WebSocketServer;
	}

	async function startEventSub(onConnection: (socket: ServerSocket, index: number) => void): Promise<FakeTwitch> {
		const wss = new WebSocketServer({ port: 0, host: '127.0.0.1' });
		await new Promise<void>((resolve) => wss.on('listening', () => resolve()));
		sockets.push(wss);
		const connections: ServerSocket[] = [];
		wss.on('connection', (socket) => {
			connections.push(socket);
			onConnection(socket, connections.length - 1);
		});
		return { url: `ws://127.0.0.1:${(wss.address() as AddressInfo).port}`, connections, wss };
	}

	const welcome = (id: string, keepalive = 10) =>
		JSON.stringify({ metadata: { message_id: `w-${id}`, message_type: 'session_welcome' }, payload: { session: { id, keepalive_timeout_seconds: keepalive, reconnect_url: null } } });
	const notification = (id: string, type: string, event: unknown) =>
		JSON.stringify({ metadata: { message_id: id, message_type: 'notification', subscription_type: type }, payload: { event } });
	const waitFor = (predicate: () => boolean, timeout = 3000) =>
		new Promise<void>((resolve, reject) => {
			const start = Date.now();
			const check = () => {
				if (predicate()) resolve();
				else if (Date.now() - start > timeout) reject(new Error('délai dépassé'));
				else setTimeout(check, 10);
			};
			check();
		});

	function client(url: string, subscribe: (id: string) => Promise<void> = async () => {}) {
		const instance = new EventSubClient({ url, subscribe });
		clients.push(instance);
		return instance;
	}

	it('s\'abonne après le message de bienvenue et transmet les notifications', async () => {
		const server = await startEventSub((socket) => {
			socket.send(welcome('s1'));
			socket.send(notification('n1', 'channel.follow', { user_name: 'Bob' }));
		});
		const sessions: string[] = [];
		const received: unknown[] = [];
		const instance = client(server.url, async (id) => {
			sessions.push(id);
		});
		instance.on('notification', (type, event) => received.push([type, event]));
		instance.start();
		await waitFor(() => received.length === 1);
		expect(sessions).toEqual(['s1']);
		expect(received[0]).toEqual(['channel.follow', { user_name: 'Bob' }]);
	});

	it('ignore les doublons', async () => {
		const server = await startEventSub((socket) => {
			socket.send(welcome('s1'));
			socket.send(notification('same', 't', {}));
			socket.send(notification('same', 't', {}));
			socket.send(notification('other', 't', {}));
		});
		const received: string[] = [];
		const instance = client(server.url);
		instance.on('notification', (type) => received.push(type));
		instance.start();
		await waitFor(() => received.length >= 2);
		await new Promise((r) => setTimeout(r, 50));
		expect(received).toHaveLength(2);
	});

	it('se reconnecte après une coupure et se réabonne', async () => {
		const server = await startEventSub((socket, index) => {
			socket.send(welcome(`s${index}`));
			if (index === 0) setTimeout(() => socket.close(), 20);
		});
		const sessions: string[] = [];
		const instance = client(server.url, async (id) => {
			sessions.push(id);
		});
		instance.start();
		await waitFor(() => sessions.length === 2, 4000);
		expect(sessions).toEqual(['s0', 's1']);
	});

	it('migration demandée par Twitch : pas de réabonnement, ancienne connexion fermée', async () => {
		let second: FakeTwitch | null = null;
		second = await startEventSub((socket) => {
			socket.send(welcome('nouvelle'));
			socket.send(notification('n2', 'after', {}));
		});
		let firstClosed = false;
		const first = await startEventSub((socket) => {
			socket.on('close', () => {
				firstClosed = true;
			});
			socket.send(welcome('ancienne'));
			setTimeout(() => {
				socket.send(JSON.stringify({ metadata: { message_id: 'r', message_type: 'session_reconnect' }, payload: { session: { id: 'ancienne', keepalive_timeout_seconds: null, reconnect_url: second!.url } } }));
			}, 20);
		});
		const sessions: string[] = [];
		const received: string[] = [];
		const instance = client(first.url, async (id) => {
			sessions.push(id);
		});
		instance.on('notification', (type) => received.push(type));
		instance.start();
		await waitFor(() => received.includes('after') && firstClosed);
		expect(sessions).toEqual(['ancienne']);
	});

	it('détecte une connexion morte grâce au message de vie', async () => {
		const server = await startEventSub((socket, index) => {
			// Le client ajoute 5 s de marge à la durée annoncée : -4,95 s donne un délai de 50 ms, pour un test rapide.
			socket.send(welcome(`s${index}`, -4.95));
		});
		const sessions: string[] = [];
		const instance = client(server.url, async (id) => {
			sessions.push(id);
		});
		instance.start();
		await waitFor(() => sessions.length >= 2, 5000);
		expect(sessions.slice(0, 2)).toEqual(['s0', 's1']);
	});

	it('remonte une révocation', async () => {
		const server = await startEventSub((socket) => {
			socket.send(welcome('s'));
			socket.send(JSON.stringify({ metadata: { message_id: 'x', message_type: 'revocation' }, payload: { subscription: { type: 'channel.follow', status: 'authorization_revoked' } } }));
		});
		const revoked: string[] = [];
		const instance = client(server.url);
		instance.on('revoked', (type, status) => revoked.push(`${type}:${status}`));
		instance.start();
		await waitFor(() => revoked.length === 1);
		expect(revoked[0]).toBe('channel.follow:authorization_revoked');
	});

	it('remonte un échec d\'abonnement sans s\'arrêter', async () => {
		const server = await startEventSub((socket) => socket.send(welcome('s')));
		const errors: string[] = [];
		const instance = client(server.url, async () => {
			throw new Error('scope manquant');
		});
		instance.on('error', (error) => errors.push(error.message));
		instance.start();
		await waitFor(() => errors.length === 1);
		expect(errors[0]).toBe('scope manquant');
	});

	it('stop n\'essaie plus de se reconnecter', async () => {
		let connections = 0;
		const server = await startEventSub((socket) => {
			connections++;
			socket.send(welcome('s'));
		});
		const instance = client(server.url);
		instance.start();
		await waitFor(() => connections === 1);
		instance.stop();
		await new Promise((r) => setTimeout(r, 1200));
		expect(connections).toBe(1);
	});
});
