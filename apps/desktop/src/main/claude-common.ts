// Réglages communs des appels à l'API Claude.
import type Anthropic from '@anthropic-ai/sdk';

/** Modèles qui acceptent le repli automatique côté serveur en cas de refus. */
const FALLBACK_MODELS = new Set(['claude-opus-5-5', 'claude-opus-5', 'claude-fable-5-1', 'claude-sonnet-5-5']);

/** Sans repli, un refus du modèle arrête simplement la réponse. */
export function fallbackParams(model: string): Pick<Anthropic.Beta.Messages.MessageCreateParams, 'betas' | 'fallbacks'> {
	if (!FALLBACK_MODELS.has(model)) return {};
	return { betas: ['server-side-fallback-2026-07-01'], fallbacks: 'default' };
}
