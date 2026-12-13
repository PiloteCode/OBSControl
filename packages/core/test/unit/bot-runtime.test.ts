// Le bot complet (Helix + EventSub + moteur) face à un faux Twitch : tout sauf le vrai réseau.
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { WebSocketServer, type WebSocket as ServerSocket } from 'ws';
import { BotRuntime } from '../../src/bot/runtime.js';
import { defaultBotSettings, type BotAlert, type BotSettings } from '../../src/bot/types.js';
import { TwitchAuth, type TwitchAccount, type TwitchAccountStore, type TwitchRole } from '../../src/twitch/auth.js';
import { Helix } from '../../src/twitch/helix.js';
import type { ObsConnection } from '../../src/obs/connection.js';

const account = (userId: string, login: string): TwitchAccount => ({
	accessToken: `jeton-${login}`,
	refreshToken: 'r',
	expiresAt: Date.now() + 3_600_000,
	scopes: [],
	userId,
	login,
	displayName: login,
});

interface Fake {
	wsUrl: string;
	httpUrl: string;
	sockets: ServerSocket[];
	subscriptions: { token: string; type: string; condition: Record<string, string>; session: string }[];
	chatPosts: { token: string; body: Record<string, unknown> }[];
	deleted: string[];
	bans: unknown[];
	failSubscriptions: Set<string>;
	chatters: { user_login: string; user_name: string }[];
	chatterRequests: number;
	live: boolean;
	notify(socket: ServerSocket, type: string, event: unknown): void;
	close(): void;
}

async function startFakeTwitch(): Promise<Fake> {
	const fake: Partial<Fake> = {
		sockets: [],
		subscriptions: [],
		chatPosts: [],
		deleted: [],
		bans: [],
		failSubscriptions: new Set(),
		chatters: [],
		chatterRequests: 0,
		live: false,
	};
	let messageCounter = 0;
	let sessionCounter = 0;

	const server: Server = createServer((req, res) => {
		let raw = '';
		req.on('data', (chunk) => (raw += chunk));
		req.on('end', () => {
			const url = new URL(req.url ?? '/', 'http://x');
			const token = (req.headers.authorization ?? '').replace('Bearer ', '');
			const reply = (status: number, value: unknown) => {
				res.writeHead(status, { 'content-type': 'application/json' });
				res.end(JSON.stringify(value));
			};
			if (url.pathname === '/eventsub/subscriptions') {
				const body = JSON.parse(raw);
				if (fake.failSubscriptions!.has(body.type)) {
					reply(403, { message: 'scope manquant' });
					return;
				}
				fake.subscriptions!.push({ token, type: body.type, condition: body.condition, session: body.transport.session_id });
				reply(202, { data: [] });
			} else if (url.pathname === '/chat/messages') {
				fake.chatPosts!.push({ token, body: JSON.parse(raw) });
				reply(200, { data: [{ is_sent: true }] });
			} else if (url.pathname === '/moderation/chat') {
				fake.deleted!.push(url.searchParams.get('message_id') ?? '');
				reply(204, {});
			} else if (url.pathname === '/moderation/bans') {
				fake.bans!.push(JSON.parse(raw));
				reply(200, { data: [] });
			} else if (url.pathname === '/streams') {
				reply(200, { data: fake.live ? [{ viewer_count: 12, started_at: new Date().toISOString() }] : [] });
			} else if (url.pathname === '/chat/chatters') {
				fake.chatterRequests!++;
				reply(200, { data: fake.chatters, pagination: {} });
			} else if (url.pathname === '/users') {
				reply(
					200,
					{ data: url.searchParams.getAll('login').map((login) => ({ id: `id-${login}`, login, display_name: login.toUpperCase(), profile_image_url: `https://static-cdn.jtvnw.net/${login}.png` })) },
				);
			} else if (url.pathname === '/channels') {
				reply(200, { data: [{ title: 'Titre', game_name: 'Minecraft', game_id: '1', tags: [], broadcaster_language: 'fr' }] });
			} else {
				reply(404, { message: `inconnu : ${url.pathname}` });
			}
		});
	});
	await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));

	const wss = new WebSocketServer({ port: 0, host: '127.0.0.1' });
	await new Promise<void>((resolve) => wss.on('listening', () => resolve()));
	wss.on('connection', (socket) => {
		fake.sockets!.push(socket);
		sessionCounter++;
		socket.send(
			JSON.stringify({
				metadata: { message_id: `w${sessionCounter}`, message_type: 'session_welcome' },
				payload: { session: { id: `session-${sessionCounter}`, keepalive_timeout_seconds: 10, reconnect_url: null } },
			}),
		);
	});

	return Object.assign(fake, {
		wsUrl: `ws://127.0.0.1:${(wss.address() as AddressInfo).port}`,
		httpUrl: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
		notify(socket: ServerSocket, type: string, event: unknown) {
			messageCounter++;
			socket.send(JSON.stringify({ metadata: { message_id: `n${messageCounter}`, message_type: 'notification', subscription_type: type }, payload: { event } }));
		},
		close() {
			for (const socket of wss.clients) socket.terminate();
			wss.close();
			server.closeAllConnections();
			server.close();
		},
	}) as Fake;
}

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

const chatEvent = (overrides: Record<string, unknown> = {}) => ({
	broadcaster_user_id: '100',
	chatter_user_id: '500',
	chatter_user_login: 'viewer',
	chatter_user_name: 'Viewer',
	message_id: `m${Math.random()}`,
	message: { text: 'salut' },
	badges: [],
	...overrides,
});

const cleanups: (() => void)[] = [];
afterEach(() => {
	for (const cleanup of cleanups.splice(0)) cleanup();
});

function setup(fake: Fake, accounts: Partial<Record<TwitchRole, TwitchAccount>>, settings: BotSettings = defaultBotSettings()) {
	const store: TwitchAccountStore = { get: (role) => accounts[role] ?? null, set: () => {} };
	const auth = new TwitchAuth(() => 'cid', { helixBaseUrl: fake.httpUrl });
	const helix = new Helix(() => 'cid', auth, store, fake.httpUrl);
	const obsCalls: { type: string; data: unknown }[] = [];
	const obs = {
		call: async (type: string, data: unknown) => {
			obsCalls.push({ type, data });
			if (type === 'GetSceneList') return { scenes: [{ sceneName: 'Pause' }, { sceneName: 'Jeu' }] };
			return {};
		},
	} as unknown as ObsConnection;
	const saved: BotSettings[] = [];
	const runtime = new BotRuntime({
		helix,
		accounts: store,
		obs,
		loadSettings: () => settings,
		saveSettings: (value) => saved.push(value),
		askAi: async () => 'réponse',
		eventSubUrl: fake.wsUrl,
	});
	cleanups.push(() => runtime.stop());
	return { runtime, obsCalls, saved };
}

describe('bot complet', () => {
	const CHATTERS = 'moderator:read:chatters';
	const starRule = (logins: string[]) => ({
		id: 'stars',
		name: 'Stars',
		enabled: true,
		trigger: { type: 'viewer_joined' as const, logins, onlyWhenLive: true, cooldownMin: 180 },
		label: 'Une star est là',
		message: '$(user) regarde',
		chatMessage: 'Bienvenue $(user) !',
		mediaPath: '',
		durationSec: 6,
	});

	function starSetup(fake: Fake, scopes: string[]) {
		const settings = defaultBotSettings();
		settings.alertRules = [starRule(['zerator'])];
		const broadcaster = { ...account('100', 'streamer'), scopes };
		const store: TwitchAccountStore = { get: (role) => (role === 'broadcaster' ? broadcaster : null), set: () => {} };
		const auth = new TwitchAuth(() => 'cid', { helixBaseUrl: fake.httpUrl });
		const runtime = new BotRuntime({
			helix: new Helix(() => 'cid', auth, store, fake.httpUrl),
			accounts: store,
			obs: { call: async () => ({}) } as unknown as ObsConnection,
			loadSettings: () => settings,
			saveSettings: () => {},
			askAi: async () => '',
			eventSubUrl: fake.wsUrl,
			presencePollMs: 40,
		});
		cleanups.push(() => runtime.stop());
		const alerts: BotAlert[] = [];
		runtime.on('alert', (alert) => alerts.push(alert));
		return { runtime, alerts };
	}

	it('Star tracker : une star qui arrive déclenche son alerte, avec son avatar, et le signale', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		fake.live = true;
		const { runtime, alerts } = starSetup(fake, [CHATTERS]);
		const presences: unknown[] = [];
		runtime.on('presence', (present) => presences.push(present));
		await runtime.start();
		await waitFor(() => fake.chatterRequests > 0);
		expect(alerts).toEqual([]);

		fake.chatters = [{ user_login: 'quelquun', user_name: 'Quelquun' }];
		await new Promise((r) => setTimeout(r, 100));
		expect(alerts).toEqual([]);

		fake.chatters.push({ user_login: 'zerator', user_name: 'ZeratoR' });
		await waitFor(() => alerts.length === 1 && fake.chatPosts.length === 1);
		expect(alerts[0]).toMatchObject({ type: 'custom', ruleId: 'stars', user: 'ZeratoR', label: 'Une star est là', message: 'ZeratoR regarde', avatarUrl: 'https://static-cdn.jtvnw.net/zerator.png' });
		expect(fake.chatPosts[0]?.body).toMatchObject({ message: 'Bienvenue ZeratoR !' });

		await waitFor(() => runtime.status().presence.present.length === 1);
		expect(runtime.status().presence).toMatchObject({ active: true, missingScope: false, error: null });
		expect(runtime.presentStars()[0]).toMatchObject({ login: 'zerator', avatarUrl: 'https://static-cdn.jtvnw.net/zerator.png' });
		expect(presences.at(-1)).toEqual([{ login: 'zerator', displayName: 'ZeratoR', avatarUrl: 'https://static-cdn.jtvnw.net/zerator.png' }]);

		await new Promise((r) => setTimeout(r, 150));
		expect(alerts).toHaveLength(1);
	});

	it('Star tracker : hors direct rien, puis le passage en direct déclenche', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		fake.chatters = [{ user_login: 'zerator', user_name: 'ZeratoR' }];
		const { runtime, alerts } = starSetup(fake, [CHATTERS]);
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);
		await new Promise((r) => setTimeout(r, 120));
		expect(fake.chatterRequests).toBe(0);
		expect(alerts).toEqual([]);

		fake.notify(fake.sockets[0]!, 'stream.online', { broadcaster_user_id: '100' });
		await waitFor(() => alerts.length === 1);
	});

	it("Star tracker : connexion trop ancienne, Twitch n'est pas interrogé, le chat déclenche quand même", async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		fake.live = true;
		fake.chatters = [{ user_login: 'zerator', user_name: 'ZeratoR' }];
		const { runtime, alerts } = starSetup(fake, []);
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);
		await new Promise((r) => setTimeout(r, 120));
		expect(fake.chatterRequests).toBe(0);
		expect(alerts).toEqual([]);
		expect(runtime.status().presence).toMatchObject({ missingScope: true, active: false });

		fake.notify(fake.sockets[0]!, 'channel.chat.message', chatEvent({ chatter_user_login: 'zerator', chatter_user_name: 'ZeratoR' }));
		await waitFor(() => alerts.length === 1);
		expect(alerts[0]).toMatchObject({ user: 'ZeratoR', ruleId: 'stars' });
	});

	it('Star tracker : bot arrêté, un relevé ne déclenche rien', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		fake.live = true;
		fake.chatters = [{ user_login: 'zerator', user_name: 'ZeratoR' }];
		const { runtime, alerts } = starSetup(fake, [CHATTERS]);
		await runtime.presence.poll();
		expect(fake.chatterRequests).toBe(0);
		expect(alerts).toEqual([]);
	});

	it('compte unique : une connexion, le chat et les événements dessus', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const { runtime } = setup(fake, { broadcaster: account('100', 'streamer') });
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);

		expect(fake.sockets).toHaveLength(1);
		const chat = fake.subscriptions.find((sub) => sub.type === 'channel.chat.message');
		expect(chat?.condition).toEqual({ broadcaster_user_id: '100', user_id: '100' });
		expect(fake.subscriptions.find((sub) => sub.type === 'channel.follow')?.condition).toEqual({ broadcaster_user_id: '100', moderator_user_id: '100' });
		expect(fake.subscriptions.find((sub) => sub.type === 'channel.raid')?.condition).toEqual({ to_broadcaster_user_id: '100' });
		expect(new Set(fake.subscriptions.map((sub) => sub.session)).size).toBe(1);
		expect(runtime.status().eventsConnected).toBe(true);
	});

	it('compte bot séparé : deux connexions, chacune avec son jeton', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const { runtime } = setup(fake, { broadcaster: account('100', 'streamer'), bot: account('200', 'monbot') });
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected && runtime.status().eventsConnected);

		expect(fake.sockets).toHaveLength(2);
		const chat = fake.subscriptions.find((sub) => sub.type === 'channel.chat.message');
		expect(chat?.token).toBe('jeton-monbot');
		expect(chat?.condition).toEqual({ broadcaster_user_id: '100', user_id: '200' });
		expect(fake.subscriptions.find((sub) => sub.type === 'channel.follow')?.token).toBe('jeton-streamer');
	});

	it('un message du chat déclenche une commande : réponse envoyée à Twitch', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const settings = defaultBotSettings();
		const { runtime } = setup(fake, { broadcaster: account('100', 'streamer'), bot: account('200', 'monbot') }, settings);
		runtime.engine.upsertCommand({ name: 'salut', response: 'Salut $(user) !' });
		const received: string[] = [];
		runtime.on('chat', (message) => received.push(message.text));
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);

		fake.notify(fake.sockets[0]!, 'channel.chat.message', chatEvent({ message: { text: '!salut' } }));
		await waitFor(() => fake.chatPosts.length === 1);

		expect(received).toEqual(['!salut']);
		expect(fake.chatPosts[0]?.token).toBe('jeton-monbot');
		expect(fake.chatPosts[0]?.body).toMatchObject({ broadcaster_id: '100', sender_id: '200', message: 'Salut Viewer !' });
	});

	it('un modérateur change de scène depuis le chat ; un spectateur non', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const { runtime, obsCalls } = setup(fake, { broadcaster: account('100', 'streamer') });
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);
		const socket = fake.sockets[0]!;

		fake.notify(socket, 'channel.chat.message', chatEvent({ message: { text: '!scene pause' } }));
		await new Promise((r) => setTimeout(r, 100));
		expect(obsCalls.some((call) => call.type === 'SetCurrentProgramScene')).toBe(false);

		fake.notify(socket, 'channel.chat.message', chatEvent({ message: { text: '!scene pause' }, badges: [{ set_id: 'moderator' }] }));
		await waitFor(() => obsCalls.some((call) => call.type === 'SetCurrentProgramScene'));
		expect(obsCalls.find((call) => call.type === 'SetCurrentProgramScene')?.data).toEqual({ sceneName: 'Pause' });
	});

	it('modération : le message est effacé via Twitch', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const settings = defaultBotSettings();
		settings.moderation.enabled = true;
		settings.moderation.warnInChat = false;
		const { runtime } = setup(fake, { broadcaster: account('100', 'streamer') }, settings);
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);

		fake.notify(fake.sockets[0]!, 'channel.chat.message', chatEvent({ message_id: 'pub', message: { text: 'va sur arnaque.xyz' } }));
		await waitFor(() => fake.deleted.length === 1);
		expect(fake.deleted).toEqual(['pub']);
	});

	it('un événement de chaîne produit un message et une alerte', async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const { runtime } = setup(fake, { broadcaster: account('100', 'streamer') });
		const alerts: BotAlert[] = [];
		runtime.on('alert', (alert) => alerts.push(alert));
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);

		fake.notify(fake.sockets[0]!, 'channel.follow', { user_name: 'Nouveau' });
		await waitFor(() => fake.chatPosts.length === 1);
		expect(alerts[0]).toMatchObject({ type: 'follow', user: 'Nouveau' });
		expect(fake.chatPosts[0]?.body.message).toBe('Merci pour le follow Nouveau !');
	});

	it("un abonnement refusé par Twitch n'empêche pas les autres", async () => {
		const fake = await startFakeTwitch();
		fake.failSubscriptions.add('channel.subscribe');
		cleanups.push(() => fake.close());
		const { runtime } = setup(fake, { broadcaster: account('100', 'streamer') });
		const logs: string[] = [];
		runtime.on('log', (_level, message) => logs.push(message));
		await runtime.start();
		await waitFor(() => runtime.status().chatConnected);

		expect(fake.subscriptions.some((sub) => sub.type === 'channel.raid')).toBe(true);
		expect(logs.join()).toContain('channel.subscribe');
	});

	it("exige un compte connecté", async () => {
		const fake = await startFakeTwitch();
		cleanups.push(() => fake.close());
		const { runtime } = setup(fake, {});
		await expect(runtime.start()).rejects.toThrow(/Connecte/);
		expect(runtime.status().running).toBe(false);
	});
});
