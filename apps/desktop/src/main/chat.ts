// Chat avec Claude dans l'application, par l'API Anthropic avec la clé de l'utilisateur.
// Une action « sensible » attend sa validation avant de s'exécuter.
import { randomUUID } from 'node:crypto';
import Anthropic from '@anthropic-ai/sdk';
import { allTools, findTool, runTool, SERVER_INSTRUCTIONS, type AppBridge, type ObsConnection, type ToolOutput } from '@obscontrol/core';
import { z } from 'zod';
import type { ChatEvent } from '../shared/types.js';
import { fallbackParams } from './claude-common.js';
import type { Store } from './store.js';

export interface ChatDeps {
	store: Store;
	obs: ObsConnection;
	app: AppBridge;
	emit: (event: ChatEvent) => void;
}

const MAX_TOOL_ROUNDS = 40;
const JSON_RETRIES = 2;

const CHAT_INSTRUCTIONS = `${SERVER_INSTRUCTIONS}

Tu discutes avec le streamer dans l'application OBSControl, en français. Réponses courtes et concrètes : il est souvent en train de préparer ou de faire son direct.`;

function buildApiTools(): Anthropic.Beta.Messages.BetaTool[] {
	return allTools.map((tool) => {
		const { $schema: _schema, ...schema } = z.toJSONSchema(tool.schema) as Record<string, unknown>;
		return {
			name: tool.name,
			description: tool.description,
			input_schema: schema as Anthropic.Beta.Messages.BetaTool.InputSchema,
			// Les entrées arrivent au fil de l'eau ; runTool les valide ensuite avec le schéma zod.
			eager_input_streaming: true,
		};
	});
}

function outputText(output: ToolOutput): string {
	return output.content
		.filter((block): block is { type: 'text'; text: string } => block.type === 'text')
		.map((block) => block.text)
		.join('\n');
}

function toToolResult(id: string, output: ToolOutput & { isError?: boolean }): Anthropic.Beta.Messages.BetaToolResultBlockParam {
	return {
		type: 'tool_result',
		tool_use_id: id,
		is_error: output.isError,
		content: output.content.map((block) =>
			block.type === 'text'
				? { type: 'text' as const, text: block.text }
				: { type: 'image' as const, source: { type: 'base64' as const, media_type: 'image/jpeg' as const, data: block.data } },
		),
	};
}

export class ChatService {
	private history: Anthropic.Beta.Messages.BetaMessageParam[] = [];
	private busy = false;
	private abort: AbortController | null = null;
	private readonly approvals = new Map<string, (approved: boolean) => void>();
	private readonly apiTools = buildApiTools();

	constructor(private readonly deps: ChatDeps) {}

	hasKey(): boolean {
		return !!this.deps.store.secrets().anthropicKey;
	}

	isBusy(): boolean {
		return this.busy;
	}

	reset(): void {
		this.stop();
		this.history = [];
	}

	stop(): void {
		this.abort?.abort();
		for (const resolve of this.approvals.values()) resolve(false);
		this.approvals.clear();
	}

	respondApproval(id: string, approved: boolean): void {
		const resolve = this.approvals.get(id);
		if (!resolve) return;
		this.approvals.delete(id);
		resolve(approved);
		this.deps.emit({ type: 'approval_done', id, approved });
	}

	/** Demande à l'utilisateur de valider une action. Le mode autonome valide tout seul. */
	private requestApproval(name: string, input: unknown): Promise<boolean> {
		if (this.deps.store.settings.chat.autonomy === 'auto') return Promise.resolve(true);
		const id = randomUUID();
		const title = findTool(name)?.title ?? name;
		return new Promise((resolve) => {
			this.approvals.set(id, resolve);
			this.deps.emit({ type: 'approval', id, name, title, input });
		});
	}

	async send(text: string): Promise<void> {
		if (this.busy) throw new Error('Claude est déjà en train de répondre.');
		if (!this.hasKey()) {
			this.deps.emit({ type: 'error', message: 'Ajoute une clé API Anthropic dans les réglages pour utiliser ce chat.' });
			this.deps.emit({ type: 'turn_end' });
			return;
		}

		this.busy = true;
		this.deps.emit({ type: 'status', busy: true });
		try {
			await this.sendWithApi(text);
		} catch (error) {
			if (!(error instanceof Anthropic.APIUserAbortError)) {
				this.deps.emit({ type: 'error', message: describeError(error) });
			}
		} finally {
			this.busy = false;
			this.abort = null;
			this.deps.emit({ type: 'status', busy: false });
			this.deps.emit({ type: 'turn_end' });
		}
	}

	private async sendWithApi(text: string): Promise<void> {
		const apiKey = this.deps.store.secrets().anthropicKey;
		if (!apiKey) throw new Error('Clé API manquante.');
		const client = new Anthropic({ apiKey });
		const model = this.deps.store.settings.chat.model || 'claude-opus-5-5';
		this.abort = new AbortController();

		// Historique en ajout seul : les blocs de réflexion doivent être renvoyés tels quels.
		this.history.push({ role: 'user', content: text });
		let jsonRetries = 0;

		for (let round = 0; round < MAX_TOOL_ROUNDS; round++) {
			const stream = client.beta.messages.stream(
				{
					model,
					max_tokens: 64000,
					system: CHAT_INSTRUCTIONS,
					tools: this.apiTools,
					messages: this.history,
					cache_control: { type: 'ephemeral' },
					output_config: { effort: 'high' },
					...fallbackParams(model),
				},
				{ signal: this.abort.signal },
			);
			stream.on('text', (delta) => this.deps.emit({ type: 'text', text: delta }));

			let message: Anthropic.Beta.Messages.BetaMessage;
			try {
				message = await stream.finalMessage();
				jsonRetries = 0;
			} catch (error) {
				// Seule une entrée d'outil illisible se rejoue ; les erreurs de l'API remontent.
				if (error instanceof Anthropic.APIError || error instanceof Anthropic.APIUserAbortError || jsonRetries++ >= JSON_RETRIES) throw error;
				continue;
			}

			if (message.stop_reason === 'refusal') {
				this.deps.emit({ type: 'error', message: 'Claude a refusé de traiter cette demande.' });
				this.history.pop();
				return;
			}
			if (message.stop_reason === 'pause_turn') {
				this.history.push({ role: 'assistant', content: message.content });
				continue;
			}

			const toolUses = message.content.filter((block): block is Anthropic.Beta.Messages.BetaToolUseBlock => block.type === 'tool_use');
			if (toolUses.length === 0) {
				this.history.push({ role: 'assistant', content: message.content });
				return;
			}
			if (message.stop_reason === 'max_tokens') {
				throw new Error('Réponse coupée : la demande était trop longue. Reformule en plus petites étapes.');
			}

			this.history.push({ role: 'assistant', content: message.content });
			const results = await Promise.all(toolUses.map((use) => this.runApiTool(use)));
			this.history.push({ role: 'user', content: results });
		}
		throw new Error(`Arrêt après ${MAX_TOOL_ROUNDS} tours d'outils : relance si besoin.`);
	}

	private async runApiTool(use: Anthropic.Beta.Messages.BetaToolUseBlock): Promise<Anthropic.Beta.Messages.BetaToolResultBlockParam> {
		const tool = findTool(use.name);
		if (!tool) return toToolResult(use.id, { isError: true, content: [{ type: 'text', text: `Outil inconnu : ${use.name}` }] });

		this.deps.emit({ type: 'tool_start', id: use.id, name: use.name, title: tool.title, input: use.input, risk: tool.risk });

		if (tool.risk === 'sensitive' && !(await this.requestApproval(use.name, use.input))) {
			const refused = { isError: true, content: [{ type: 'text' as const, text: "L'utilisateur a refusé cette action." }] };
			this.emitToolResult(use.id, refused);
			return toToolResult(use.id, refused);
		}

		const output = await runTool(tool, use.input, { obs: this.deps.obs, app: this.deps.app });
		this.emitToolResult(use.id, output);
		return toToolResult(use.id, output);
	}

	private emitToolResult(id: string, output: ToolOutput & { isError?: boolean }): void {
		const image = output.content.find((block) => block.type === 'image');
		this.deps.emit({
			type: 'tool_result',
			id,
			isError: !!output.isError,
			text: outputText(output).slice(0, 4000),
			image: image?.type === 'image' ? `data:${image.mimeType};base64,${image.data}` : undefined,
		});
	}
}

function describeError(error: unknown): string {
	if (error instanceof Anthropic.AuthenticationError) return 'Clé API Anthropic refusée : vérifie-la dans les réglages.';
	if (error instanceof Anthropic.RateLimitError) return "Limite de débit de l'API atteinte : réessaie dans un instant.";
	if (error instanceof Anthropic.APIConnectionError) return "Connexion à l'API Anthropic impossible : vérifie ta connexion internet.";
	if (error instanceof Anthropic.APIError) return `Erreur de l'API Anthropic (${error.status ?? '?'}) : ${error.message}`;
	return error instanceof Error ? error.message : String(error);
}
