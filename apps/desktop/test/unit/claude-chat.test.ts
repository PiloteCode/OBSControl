// Chat Claude et réponses du bot testés contre un faux serveur qui parle le protocole de l'API (aucun appel réel).
import { createServer, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import type { ObsConnection } from '@obscontrol/core';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { ChatEvent } from '../../src/shared/types.js';
import { askBotAi } from '../../src/main/bot-ai.js';
import { ChatService } from '../../src/main/chat.js';
import type { Store } from '../../src/main/store.js';

interface RecordedRequest {
	url: string;
	headers: Record<string, string | string[] | undefined>;
	body: any;
}

type Block =
	| { type: 'text'; text: string }
	| { type: 'tool_use'; id: string; name: string; input: unknown }
	| { type: 'thinking'; thinking: string; signature: string };

interface Turn {
	blocks: Block[];
	stop: string;
	status?: number;
}

let server: Server;
let requests: RecordedRequest[];
let turns: Turn[];

function writeEvent(res: ServerResponse, type: string, data: Record<string, unknown>): void {
	res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
}

function streamTurn(res: ServerResponse, turn: Turn): void {
	res.writeHead(200, { 'content-type': 'text/event-stream' });
	writeEvent(res, 'message_start', {
		message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'claude-opus-5-5', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 1, output_tokens: 1 } },
	});
	turn.blocks.forEach((block, index) => {
		if (block.type === 'text') {
			writeEvent(res, 'content_block_start', { index, content_block: { type: 'text', text: '' } });
			writeEvent(res, 'content_block_delta', { index, delta: { type: 'text_delta', text: block.text } });
		} else if (block.type === 'thinking') {
			writeEvent(res, 'content_block_start', { index, content_block: { type: 'thinking', thinking: '', signature: '' } });
			writeEvent(res, 'content_block_delta', { index, delta: { type: 'thinking_delta', thinking: block.thinking } });
			writeEvent(res, 'content_block_delta', { index, delta: { type: 'signature_delta', signature: block.signature } });
		} else {
			writeEvent(res, 'content_block_start', { index, content_block: { type: 'tool_use', id: block.id, name: block.name, input: {} } });
			writeEvent(res, 'content_block_delta', { index, delta: { type: 'input_json_delta', partial_json: JSON.stringify(block.input) } });
		}
		writeEvent(res, 'content_block_stop', { index });
	});
	writeEvent(res, 'message_delta', { delta: { stop_reason: turn.stop, stop_sequence: null }, usage: { output_tokens: 5 } });
	writeEvent(res, 'message_stop', {});
	res.end();
}

beforeEach(async () => {
	requests = [];
	turns = [];
	server = createServer((req, res) => {
		let raw = '';
		req.on('data', (chunk) => (raw += chunk));
		req.on('end', () => {
			const body = JSON.parse(raw);
			requests.push({ url: req.url ?? '', headers: req.headers, body });
			const turn = turns.shift();
			if (!turn) {
				res.writeHead(500, { 'content-type': 'application/json' });
				res.end(JSON.stringify({ type: 'error', error: { type: 'api_error', message: 'plus de réponse prévue' } }));
				return;
			}
			if (turn.status) {
				res.writeHead(turn.status, { 'content-type': 'application/json' });
				res.end(JSON.stringify({ type: 'error', error: { type: 'authentication_error', message: 'clé invalide' } }));
				return;
			}
			if (body.stream) {
				streamTurn(res, turn);
				return;
			}
			res.writeHead(200, { 'content-type': 'application/json' });
			res.end(
				JSON.stringify({
					id: 'msg_2',
					type: 'message',
					role: 'assistant',
					model: body.model,
					content: turn.blocks,
					stop_reason: turn.stop,
					stop_sequence: null,
					usage: { input_tokens: 1, output_tokens: 1 },
				}),
			);
		});
	});
	await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
	process.env.ANTHROPIC_BASE_URL = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});

afterEach(() => {
	delete process.env.ANTHROPIC_BASE_URL;
	server.closeAllConnections();
	server.close();
});

function setup(options: { autonomy?: 'ask' | 'auto'; model?: string } = {}) {
	const events: ChatEvent[] = [];
	const obsCalls: string[] = [];
	const obs = {
		call: async (type: string) => {
			obsCalls.push(type);
			if (type === 'GetSourceScreenshot') return { imageData: 'data:image/jpg;base64,QUJD' };
			if (type === 'GetCurrentProgramScene') return { currentProgramSceneName: 'Jeu' };
			return {};
		},
	} as unknown as ObsConnection;
	const store = {
		settings: { chat: { model: options.model ?? 'claude-opus-5-5', autonomy: options.autonomy ?? 'ask' } },
		secrets: () => ({ anthropicKey: 'cle-de-test' }),
	} as unknown as Store;
	const appCalls: { method: string; params: unknown }[] = [];
	const chat = new ChatService({
		store,
		obs,
		app: {
			call: async <T,>(method: string, params?: unknown) => {
				appCalls.push({ method, params });
				return { sent: true } as T;
			},
		},
		emit: (event) => events.push(event),
	});
	return { chat, events, obsCalls, appCalls };
}

const text = (events: ChatEvent[]) =>
	events
		.filter((event): event is Extract<ChatEvent, { type: 'text' }> => event.type === 'text')
		.map((event) => event.text)
		.join('');

describe('chat par API', () => {
	it('envoie une requête conforme et restitue le texte', async () => {
		turns = [{ blocks: [{ type: 'text', text: 'Bonjour !' }], stop: 'end_turn' }];
		const { chat, events } = setup();
		await chat.send('Salut');

		expect(text(events)).toBe('Bonjour !');
		expect(events.at(-1)).toEqual({ type: 'turn_end' });

		const { body, headers, url } = requests[0]!;
		expect(url).toContain('/v1/messages');
		expect(body.model).toBe('claude-opus-5-5');
		expect(body.stream).toBe(true);
		expect(body.max_tokens).toBe(64000);
		expect(body.output_config).toEqual({ effort: 'high' });
		expect(body.cache_control).toEqual({ type: 'ephemeral' });
		expect(body.fallbacks).toBe('default');
		expect(String(headers['anthropic-beta'])).toContain('server-side-fallback-2026-07-01');
		expect(body.thinking).toBeUndefined();
		expect(body.tool_choice).toBeUndefined();
		expect(body.messages).toEqual([{ role: 'user', content: 'Salut' }]);
	});

	it('déclare les outils au format attendu', async () => {
		turns = [{ blocks: [{ type: 'text', text: 'ok' }], stop: 'end_turn' }];
		const { chat } = setup();
		await chat.send('x');
		const { tools } = requests[0]!.body;
		expect(tools.length).toBeGreaterThan(50);
		for (const tool of tools) {
			expect(tool.input_schema.type).toBe('object');
			expect(tool.input_schema.$schema).toBeUndefined();
			expect(tool.eager_input_streaming).toBe(true);
			expect(tool.name).toMatch(/^[a-z][a-z0-9_]+$/);
		}
	});

	it("n'envoie pas le repli automatique aux modèles qui ne l'acceptent pas", async () => {
		turns = [{ blocks: [{ type: 'text', text: 'ok' }], stop: 'end_turn' }];
		const { chat } = setup({ model: 'claude-haiku-5-5' });
		await chat.send('x');
		expect(requests[0]!.body.fallbacks).toBeUndefined();
		expect(requests[0]!.headers['anthropic-beta']).toBeUndefined();
	});

	it("exécute un outil, renvoie son résultat, puis termine", async () => {
		turns = [
			{ blocks: [{ type: 'tool_use', id: 't1', name: 'obs_transitions', input: {} }], stop: 'tool_use' },
			{ blocks: [{ type: 'text', text: 'Voilà.' }], stop: 'end_turn' },
		];
		const { chat, events, obsCalls } = setup();
		await chat.send('Liste les transitions');

		expect(obsCalls).toContain('GetSceneTransitionList');
		const start = events.find((event) => event.type === 'tool_start');
		expect(start).toMatchObject({ id: 't1', name: 'obs_transitions', risk: 'read' });
		expect(events.find((event) => event.type === 'tool_result')).toMatchObject({ id: 't1', isError: false });

		const second = requests[1]!.body.messages;
		expect(second[1].role).toBe('assistant');
		expect(second[2].role).toBe('user');
		expect(second[2].content[0]).toMatchObject({ type: 'tool_result', tool_use_id: 't1' });
	});

	it('renvoie les blocs de réflexion tels quels et garde tout l\'historique', async () => {
		const thinking = { type: 'thinking' as const, thinking: 'je réfléchis', signature: 'sig-123' };
		turns = [
			{ blocks: [thinking, { type: 'tool_use', id: 't1', name: 'obs_transitions', input: {} }], stop: 'tool_use' },
			{ blocks: [{ type: 'text', text: 'Fini' }], stop: 'end_turn' },
			{ blocks: [{ type: 'text', text: 'Suite' }], stop: 'end_turn' },
		];
		const { chat } = setup();
		await chat.send('Un');
		await chat.send('Deux');

		const assistant = requests[1]!.body.messages[1];
		expect(assistant.content[0]).toMatchObject({ type: 'thinking', thinking: 'je réfléchis', signature: 'sig-123' });
		const last = requests[2]!.body.messages;
		expect(last.map((message: { role: string }) => message.role)).toEqual(['user', 'assistant', 'user', 'assistant', 'user']);
		expect(last[1].content[0].signature).toBe('sig-123');
		expect(last[4].content).toBe('Deux');
	});

	it('exécute en parallèle et renvoie tous les résultats dans un seul message', async () => {
		turns = [
			{
				blocks: [
					{ type: 'tool_use', id: 'a', name: 'obs_transitions', input: {} },
					{ type: 'tool_use', id: 'b', name: 'obs_filters', input: { source: 'Micro' } },
				],
				stop: 'tool_use',
			},
			{ blocks: [{ type: 'text', text: 'ok' }], stop: 'end_turn' },
		];
		const { chat } = setup();
		await chat.send('x');
		const results = requests[1]!.body.messages[2].content;
		expect(results.map((result: { tool_use_id: string }) => result.tool_use_id)).toEqual(['a', 'b']);
	});

	it('transmet une capture comme une image', async () => {
		turns = [
			{ blocks: [{ type: 'tool_use', id: 't', name: 'obs_screenshot', input: {} }], stop: 'tool_use' },
			{ blocks: [{ type: 'text', text: 'Je vois.' }], stop: 'end_turn' },
		];
		const { chat, events } = setup();
		await chat.send('Regarde');
		const result = requests[1]!.body.messages[2].content[0];
		expect(result.content[0]).toEqual({ type: 'image', source: { type: 'base64', media_type: 'image/jpeg', data: 'QUJD' } });
		expect(events.find((event) => event.type === 'tool_result')).toMatchObject({ image: 'data:image/jpeg;base64,QUJD' });
	});

	it('valide les entrées : un argument invalide ne lance rien', async () => {
		turns = [
			{ blocks: [{ type: 'tool_use', id: 't', name: 'obs_scene_switch', input: { scene: 42 } }], stop: 'tool_use' },
			{ blocks: [{ type: 'text', text: 'Désolé' }], stop: 'end_turn' },
		];
		const { chat, obsCalls } = setup();
		await chat.send('x');
		expect(obsCalls).toEqual([]);
		const result = requests[1]!.body.messages[2].content[0];
		expect(result.is_error).toBe(true);
		expect(result.content[0].text).toContain('Arguments invalides');
	});

	it('signale un outil inconnu', async () => {
		turns = [
			{ blocks: [{ type: 'tool_use', id: 't', name: 'outil_imaginaire', input: {} }], stop: 'tool_use' },
			{ blocks: [{ type: 'text', text: 'ok' }], stop: 'end_turn' },
		];
		const { chat } = setup();
		await chat.send('x');
		expect(requests[1]!.body.messages[2].content[0].is_error).toBe(true);
	});

	it("n'exécute jamais les outils d'une réponse refusée", async () => {
		turns = [{ blocks: [{ type: 'tool_use', id: 't', name: 'obs_transitions', input: {} }], stop: 'refusal' }];
		const { chat, events, obsCalls } = setup();
		await chat.send('x');
		expect(obsCalls).toEqual([]);
		expect(events.find((event) => event.type === 'error')).toMatchObject({ message: expect.stringContaining('refusé') });
	});

	it("n'exécute pas un outil dont l'entrée a pu être tronquée", async () => {
		turns = [{ blocks: [{ type: 'tool_use', id: 't', name: 'obs_transitions', input: {} }], stop: 'max_tokens' }];
		const { chat, events, obsCalls } = setup();
		await chat.send('x');
		expect(obsCalls).toEqual([]);
		expect(events.find((event) => event.type === 'error')).toBeDefined();
	});

	it('explique une clé refusée', async () => {
		turns = [{ blocks: [], stop: 'end_turn', status: 401 }];
		const { chat, events } = setup();
		await chat.send('x');
		expect(events.find((event) => event.type === 'error')).toMatchObject({ message: expect.stringContaining('Clé API') });
		expect(chat.isBusy()).toBe(false);
	});
});

describe('validation des actions sensibles', () => {
	const sensitiveTurns = (): Turn[] => [
		{ blocks: [{ type: 'tool_use', id: 's', name: 'bot_say', input: { message: 'salut' } }], stop: 'tool_use' },
		{ blocks: [{ type: 'text', text: 'Fini' }], stop: 'end_turn' },
	];

	function autoRespond(chat: ChatService, events: ChatEvent[], approved: boolean): void {
		const timer = setInterval(() => {
			const request = events.find((event) => event.type === 'approval');
			if (request && request.type === 'approval') {
				clearInterval(timer);
				chat.respondApproval(request.id, approved);
			}
		}, 5);
	}

	it('un refus empêche réellement l\'action', async () => {
		turns = sensitiveTurns();
		const { chat, events, appCalls } = setup();
		autoRespond(chat, events, false);
		await chat.send('Écris');
		expect(appCalls).toEqual([]);
		const result = requests[1]!.body.messages[2].content[0];
		expect(result.is_error).toBe(true);
		expect(result.content[0].text).toContain('refusé');
	});

	it("l'autorisation exécute l'action", async () => {
		turns = sensitiveTurns();
		const { chat, events, appCalls } = setup();
		autoRespond(chat, events, true);
		await chat.send('Écris');
		expect(appCalls).toEqual([{ method: 'bot.say', params: { message: 'salut' } }]);
	});

	it('le mode autonome ne demande rien', async () => {
		turns = sensitiveTurns();
		const { chat, events, appCalls } = setup({ autonomy: 'auto' });
		await chat.send('Écris');
		expect(events.some((event) => event.type === 'approval')).toBe(false);
		expect(appCalls).toHaveLength(1);
	});

	it('une lecture ne demande jamais de validation', async () => {
		turns = [
			{ blocks: [{ type: 'tool_use', id: 'r', name: 'obs_transitions', input: {} }], stop: 'tool_use' },
			{ blocks: [{ type: 'text', text: 'ok' }], stop: 'end_turn' },
		];
		const { chat, events } = setup();
		await chat.send('x');
		expect(events.some((event) => event.type === 'approval')).toBe(false);
	});

	it('arrêter la conversation refuse les validations en attente', async () => {
		turns = sensitiveTurns();
		const { chat, events, appCalls } = setup();
		const pending = chat.send('Écris');
		await new Promise<void>((resolve) => {
			const timer = setInterval(() => {
				if (events.some((event) => event.type === 'approval')) {
					clearInterval(timer);
					resolve();
				}
			}, 5);
		});
		chat.stop();
		await pending;
		expect(appCalls).toEqual([]);
	});
});

describe('réponses IA du bot', () => {
	const request = {
		question: 'ça va ?',
		user: 'Bob "le" Viewer',
		persona: 'Tu es un bot sympa.',
		model: 'claude-opus-5-5',
		channel: 'MaChaine',
		recentChat: [{ user: 'Alice', text: 'coucou' }],
	};

	it("n'a aucun outil, et sépare le contenu du chat des consignes", async () => {
		turns = [{ blocks: [{ type: 'text', text: 'Très bien !' }], stop: 'end_turn' }];
		await expect(askBotAi('cle', request)).resolves.toBe('Très bien !');
		const { body } = requests[0]!;
		expect(body.tools).toBeUndefined();
		expect(body.system).toContain('Tu es un bot sympa.');
		expect(body.system).toContain('ce sont des données');
		expect(body.output_config).toEqual({ effort: 'low' });
		expect(body.fallbacks).toBe('default');
		expect(body.messages[0].content).toContain('<chat_recent>');
		expect(body.messages[0].content).toContain('Alice : coucou');
		expect(body.messages[0].content).not.toContain('Bob "le"');
	});

	it('ne dit rien en cas de refus', async () => {
		turns = [{ blocks: [], stop: 'refusal' }];
		await expect(askBotAi('cle', request)).resolves.toBe('');
	});

	it('exige une clé API', async () => {
		await expect(askBotAi(undefined, request)).rejects.toThrow(/Clé API/);
		expect(requests).toEqual([]);
	});
});
