// Fausse API Anthropic pour les tests pilotés : rejoue des réponses écrites à l'avance, en flux.
// Elle permet d'exercer la page Claude sans clé réelle ni appel facturé.
import { createServer } from 'node:http';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function writeEvent(res, type, data) {
	res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
}

async function streamTurn(res, turn) {
	res.writeHead(200, { 'content-type': 'text/event-stream' });
	writeEvent(res, 'message_start', {
		message: { id: 'msg_test', type: 'message', role: 'assistant', model: 'claude-opus-5-5', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 1, output_tokens: 1 } },
	});
	for (const [index, block] of turn.blocks.entries()) {
		if (block.type === 'text') {
			writeEvent(res, 'content_block_start', { index, content_block: { type: 'text', text: '' } });
			// Découpé en morceaux pour exercer le flux, comme la vraie API.
			for (const part of block.text.match(/[\s\S]{1,12}/g) ?? []) {
				if (res.destroyed) return;
				writeEvent(res, 'content_block_delta', { index, delta: { type: 'text_delta', text: part } });
				await sleep(turn.chunkDelayMs ?? 5);
			}
		} else {
			writeEvent(res, 'content_block_start', { index, content_block: { type: 'tool_use', id: block.id, name: block.name, input: {} } });
			writeEvent(res, 'content_block_delta', { index, delta: { type: 'input_json_delta', partial_json: JSON.stringify(block.input) } });
		}
		writeEvent(res, 'content_block_stop', { index });
	}
	writeEvent(res, 'message_delta', { delta: { stop_reason: turn.stop, stop_sequence: null }, usage: { output_tokens: 5 } });
	writeEvent(res, 'message_stop', {});
	res.end();
}

export async function startFakeAnthropic() {
	const fake = {
		/** Réponses à donner, dans l'ordre. */
		script: [],
		requests: [],
		text(text, options = {}) {
			fake.script.push({ blocks: [{ type: 'text', text }], stop: 'end_turn', ...options });
		},
		tool(name, input = {}) {
			fake.script.push({ blocks: [{ type: 'tool_use', id: `toolu_${fake.requests.length}_${fake.script.length}`, name, input }], stop: 'tool_use' });
		},
		fail(status, message) {
			fake.script.push({ status, message });
		},
		close() {
			server.closeAllConnections();
			server.close();
		},
	};

	const server = createServer((req, res) => {
		let raw = '';
		req.on('data', (chunk) => (raw += chunk));
		req.on('end', () => {
			const body = JSON.parse(raw);
			fake.requests.push({ headers: req.headers, body });
			const turn = fake.script.shift();
			if (!turn || turn.status) {
				res.writeHead(turn?.status ?? 500, { 'content-type': 'application/json' });
				res.end(JSON.stringify({ type: 'error', error: { type: 'authentication_error', message: turn?.message ?? 'plus de réponse prévue' } }));
				return;
			}
			void streamTurn(res, turn);
		});
	});
	await new Promise((done) => server.listen(0, '127.0.0.1', done));
	fake.url = `http://127.0.0.1:${server.address().port}`;
	return fake;
}
