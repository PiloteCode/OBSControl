// Définition commune d'un outil : le même code sert au serveur MCP et au chat de l'application.
import { z } from 'zod';
import type { ObsConnection } from '../obs/connection.js';

/** Accès aux fonctions portées par l'application (Twitch, bot, YouTube). */
export interface AppBridge {
	call<T = unknown>(method: string, params?: unknown): Promise<T>;
}

export interface ToolContext {
	obs: ObsConnection;
	app: AppBridge;
}

export type ToolContent = { type: 'text'; text: string } | { type: 'image'; data: string; mimeType: string };

export interface ToolOutput {
	content: ToolContent[];
}

/**
 * read : lecture seule.
 * write : modifie OBS ou la configuration, visible mais réversible.
 * sensitive : public ou difficile à annuler (lancer le direct, écrire dans le chat, supprimer).
 */
export type ToolRisk = 'read' | 'write' | 'sensitive';

export interface Tool {
	name: string;
	title: string;
	description: string;
	risk: ToolRisk;
	schema: z.ZodObject<z.ZodRawShape>;
	run(args: Record<string, unknown>, ctx: ToolContext): Promise<ToolOutput>;
}

export function textOutput(value: unknown): ToolOutput {
	const text = typeof value === 'string' ? value : JSON.stringify(value, null, 1);
	return { content: [{ type: 'text', text }] };
}

function isToolOutput(value: unknown): value is ToolOutput {
	return !!value && typeof value === 'object' && Array.isArray((value as ToolOutput).content);
}

/** Déclare un outil. Le résultat de `run` est converti en texte, sauf s'il s'agit déjà d'un ToolOutput. */
export function defineTool<S extends z.ZodRawShape>(definition: {
	name: string;
	title: string;
	description: string;
	risk: ToolRisk;
	input: S;
	run(args: z.infer<z.ZodObject<S>>, ctx: ToolContext): Promise<unknown>;
}): Tool {
	return {
		name: definition.name,
		title: definition.title,
		description: definition.description,
		risk: definition.risk,
		schema: z.object(definition.input) as unknown as z.ZodObject<z.ZodRawShape>,
		async run(args, ctx) {
			const result = await definition.run(args as z.infer<z.ZodObject<S>>, ctx);
			return isToolOutput(result) ? result : textOutput(result ?? { ok: true });
		},
	};
}
