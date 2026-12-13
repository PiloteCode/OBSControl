// Règles de modération automatique. Fonctions pures, sans accès réseau.
import type { ChatMessage, ModerationAction, ModerationSettings } from './types.js';

export interface Violation {
	rule: 'links' | 'caps' | 'bannedWords' | 'symbols' | 'repetition';
	action: ModerationAction;
	reason: string;
}

export interface ModerationState {
	/** Spectateurs autorisés à poster un lien : login -> horodatage d'expiration. */
	permits: Map<string, number>;
	/** Derniers messages par spectateur, pour détecter les répétitions. */
	history: Map<string, { text: string; at: number }[]>;
}

export function newModerationState(): ModerationState {
	return { permits: new Map(), history: new Map() };
}

const LINK = /(?:https?:\/\/)?(?:www\.)?((?:[\p{L}\p{N}-]+\.)+(?:com|net|org|fr|tv|gg|io|co|me|ly|be|xyz|info|app|dev|link|club|online|site|store|shop|live|stream|ru|de|uk|eu|us|ca))(?:[/?#:][^\s]*)?(?=$|[\s.,;!?)])/giu;

/** Compare sans tenir compte de la casse, des accents ni des ponctuations autour des mots. */
export function normalizeForMatch(text: string): string {
	return text
		.normalize('NFD')
		.replace(/\p{M}/gu, '')
		.toLowerCase();
}

function escapeRegExp(text: string): string {
	return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function extractLinkDomains(text: string): string[] {
	const domains: string[] = [];
	for (const match of text.matchAll(LINK)) {
		if (match[1]) domains.push(match[1].toLowerCase());
	}
	return domains;
}

/** Retire les liens d'un texte généré : un spectateur ne doit pas pouvoir faire publier un lien par le bot. */
export function stripLinks(text: string): string {
	return text.replace(LINK, '[lien retiré]');
}

/** Vrai si le texte contient un mot de la liste (mêmes règles que la modération). */
export function containsBannedWord(text: string, words: string[]): boolean {
	const normalized = normalizeForMatch(text);
	return words.some((word) => {
		const needle = normalizeForMatch(word.trim());
		if (!needle) return false;
		// Limites de mot adaptées à l'Unicode : « con » ne doit pas toucher « contenu ».
		return new RegExp(`(?<![\\p{L}\\p{N}])${escapeRegExp(needle)}(?![\\p{L}\\p{N}])`, 'u').test(normalized);
	});
}

function domainAllowed(domain: string, allowed: string[]): boolean {
	return allowed.some((entry) => {
		const value = entry.trim().toLowerCase().replace(/^www\./, '');
		return value !== '' && (domain === value || domain.endsWith(`.${value}`));
	});
}

export function checkModeration(message: ChatMessage, settings: ModerationSettings, state: ModerationState, now: number): Violation | null {
	if (!settings.enabled) return null;
	if (message.isBroadcaster || message.isModerator) return null;
	if (settings.exemptVip && message.isVip) return null;
	if (settings.exemptSubscribers && message.isSubscriber) return null;

	const text = message.text;

	if (settings.bannedWords.enabled && containsBannedWord(text, settings.bannedWords.words)) {
		return { rule: 'bannedWords', action: settings.bannedWords.action, reason: 'Langage interdit sur cette chaîne.' };
	}

	if (settings.links.enabled) {
		const domains = extractLinkDomains(text);
		const blocked = domains.some((domain) => !domainAllowed(domain, settings.links.allowDomains));
		if (blocked) {
			const permit = state.permits.get(message.login);
			if (permit && permit > now) {
				state.permits.delete(message.login); // une autorisation vaut pour un seul lien
			} else {
				return { rule: 'links', action: settings.links.action, reason: 'Les liens ne sont pas autorisés sans permission.' };
			}
		}
	}

	if (settings.caps.enabled && text.length >= settings.caps.minLength) {
		const letters = text.match(/\p{L}/gu)?.length ?? 0;
		const upper = text.match(/\p{Lu}/gu)?.length ?? 0;
		if (letters >= settings.caps.minLength && (upper / letters) * 100 >= settings.caps.percent) {
			return { rule: 'caps', action: settings.caps.action, reason: 'Trop de majuscules.' };
		}
	}

	if (settings.symbols.enabled && text.length >= settings.symbols.minLength) {
		const visible = text.replace(/\s/g, '');
		const symbols = visible.match(/[^\p{L}\p{N}]/gu)?.length ?? 0;
		if (visible.length > 0 && (symbols / visible.length) * 100 >= settings.symbols.percent) {
			return { rule: 'symbols', action: settings.symbols.action, reason: 'Trop de symboles.' };
		}
	}

	if (settings.repetition.enabled) {
		const normalized = normalizeForMatch(text).replace(/\s+/g, ' ').trim();
		const windowMs = settings.repetition.windowSec * 1000;
		const previous = (state.history.get(message.login) ?? []).filter((entry) => now - entry.at < windowMs);
		previous.push({ text: normalized, at: now });
		state.history.set(message.login, previous);
		const repeats = previous.filter((entry) => entry.text === normalized).length;
		if (repeats >= settings.repetition.maxRepeats) {
			return { rule: 'repetition', action: settings.repetition.action, reason: 'Merci de ne pas répéter le même message.' };
		}
	}

	return null;
}
