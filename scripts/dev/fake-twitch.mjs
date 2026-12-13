// Faux Twitch pour les tests pilotés : comptes, API et événements, sur la machine locale.
// Il permet d'exercer le vrai chemin de l'application sans toucher au vrai service.
import { createServer } from 'node:http';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const { WebSocketServer } = await import(pathToFileURL(join(root, 'packages', 'core', 'node_modules', 'ws', 'wrapper.mjs')).href);

const BROADCASTER = { id: '100', login: 'pilote_production', display_name: 'Pilote_Production' };

export async function startFakeTwitch() {
	const fake = {
		/** Spectateurs renvoyés par l'API. */
		chatters: [],
		live: true,
		/** Autorisations accordées à la prochaine connexion : null pour tout ce qui est demandé. */
		grantedScopes: null,
		/** Profils connus : un pseudo absent est « introuvable sur Twitch ». */
		profiles: new Map(),
		chatPosts: [],
		chatterRequests: 0,
		sockets: [],
		subscriptions: [],
		lastCursorPages: 0,
		addProfile(login, displayName, avatar = `https://static-cdn.jtvnw.net/${login}.png`) {
			fake.profiles.set(login, { id: `id-${login}`, login, display_name: displayName, profile_image_url: avatar });
		},
		notify(type, event) {
			counter++;
			for (const socket of fake.sockets) {
				if (socket.readyState === 1) socket.send(JSON.stringify({ metadata: { message_id: `n${counter}`, message_type: 'notification', subscription_type: type }, payload: { event } }));
			}
		},
		chat(login, displayName, text = 'salut') {
			counter++;
			fake.notify('channel.chat.message', { broadcaster_user_id: BROADCASTER.id, chatter_user_id: `id-${login}`, chatter_user_login: login, chatter_user_name: displayName, message_id: `m${counter}`, message: { text }, badges: [] });
		},
		close() {
			for (const socket of wss.clients) socket.terminate();
			wss.close();
			server.closeAllConnections();
			server.close();
		},
	};
	let counter = 0;
	let session = 0;
	let requestedScopes = [];

	const server = createServer((req, res) => {
		let raw = '';
		req.on('data', (chunk) => (raw += chunk));
		req.on('end', () => {
			const url = new URL(req.url ?? '/', 'http://x');
			const reply = (status, value) => {
				res.writeHead(status, { 'content-type': 'application/json' });
				res.end(JSON.stringify(value));
			};
			const path = url.pathname;

			if (path === '/oauth2/device') {
				requestedScopes = new URLSearchParams(raw).get('scopes')?.split(' ') ?? [];
				reply(200, { device_code: 'code-appareil', user_code: 'ABCD-1234', verification_uri: 'https://www.twitch.tv/activate', expires_in: 1800, interval: 1 });
			} else if (path === '/oauth2/token') {
				reply(200, { access_token: `jeton-${Date.now()}`, refresh_token: 'renouvellement', expires_in: 14_000, scope: fake.grantedScopes ?? requestedScopes });
			} else if (path === '/helix/users') {
				const logins = url.searchParams.getAll('login');
				if (logins.length === 0) reply(200, { data: [{ ...BROADCASTER, profile_image_url: '' }] });
				else reply(200, { data: logins.map((login) => fake.profiles.get(login)).filter(Boolean) });
			} else if (path === '/helix/streams') {
				reply(200, { data: fake.live ? [{ viewer_count: 42, started_at: new Date().toISOString() }] : [] });
			} else if (path === '/helix/channels') {
				reply(200, { data: [{ title: 'Titre de test', game_name: 'Minecraft', game_id: '1', tags: [], broadcaster_language: 'fr' }] });
			} else if (path === '/helix/chat/chatters') {
				fake.chatterRequests++;
				reply(200, { data: fake.chatters.map(([user_login, user_name]) => ({ user_id: `id-${user_login}`, user_login, user_name })), pagination: {} });
			} else if (path === '/helix/chat/messages') {
				fake.chatPosts.push(JSON.parse(raw));
				reply(200, { data: [{ is_sent: true }] });
			} else if (path === '/helix/eventsub/subscriptions') {
				const body = JSON.parse(raw);
				fake.subscriptions.push(body.type);
				reply(202, { data: [] });
			} else {
				reply(404, { message: `inconnu : ${path}` });
			}
		});
	});
	await new Promise((done) => server.listen(0, '127.0.0.1', done));

	const wss = new WebSocketServer({ port: 0, host: '127.0.0.1' });
	await new Promise((done) => wss.on('listening', done));
	wss.on('connection', (socket) => {
		fake.sockets.push(socket);
		session++;
		socket.send(JSON.stringify({ metadata: { message_id: `w${session}`, message_type: 'session_welcome' }, payload: { session: { id: `session-${session}`, keepalive_timeout_seconds: 30, reconnect_url: null } } }));
	});

	fake.httpUrl = `http://127.0.0.1:${server.address().port}`;
	fake.wsUrl = `ws://127.0.0.1:${wss.address().port}`;
	return fake;
}
