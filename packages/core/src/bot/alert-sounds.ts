// Musiques des alertes : laquelle jouer pour qui, et quel fichier correspond à une clé de l'overlay.
// L'overlay ne reçoit qu'une clé : il ne connaît pas les chemins des musiques, et ne peut demander que celles configurées.
import type { AlertMedia, AlertRule, AlertSoundCue, BotEventType, BotSettings } from './types.js';

/** Limite de sécurité : le passage choisi fait au plus 60 s, une musique plus longue s'arrête en fondu. */
export const DEFAULT_SOUND_MAX_SEC = 60;

function toVolume(percent: number | undefined): number {
	return Math.min(100, Math.max(0, percent ?? 100)) / 100;
}

/** Musique d'une personne : la sienne si elle en a une, sinon celle de la règle. */
export function soundCueForRule(rule: AlertRule, login: string): AlertSoundCue | undefined {
	const maxSec = rule.soundMaxSec ?? DEFAULT_SOUND_MAX_SEC;
	const normalized = login.toLowerCase();
	const personal = rule.personalSounds?.[normalized];
	if (personal?.path) return { key: `sound:${rule.id}:${normalized}`, volume: toVolume(personal.volume), maxSec };
	if (rule.soundPath) return { key: `sound:${rule.id}`, volume: toVolume(rule.soundVolume), maxSec };
	return undefined;
}

export function soundCueForEvent(type: BotEventType, media: AlertMedia | undefined): AlertSoundCue | undefined {
	return media?.soundPath ? { key: `event-sound:${type}`, volume: 1, maxSec: DEFAULT_SOUND_MAX_SEC } : undefined;
}

/** Fichier correspondant à une clé de média. Seuls les fichiers configurés sont servis. */
export function resolveAlertMedia(settings: BotSettings, key: string): string | null {
	if (key.startsWith('rule:')) {
		const id = key.slice('rule:'.length);
		return settings.alertRules.find((rule) => rule.id === id)?.mediaPath || null;
	}
	if (key.startsWith('sound:')) {
		for (const rule of settings.alertRules) {
			if (key === `sound:${rule.id}`) return rule.soundPath || null;
			if (key.startsWith(`sound:${rule.id}:`)) {
				const login = key.slice(`sound:${rule.id}:`.length);
				return Object.hasOwn(rule.personalSounds ?? {}, login) ? rule.personalSounds![login]!.path || null : null;
			}
		}
		return null;
	}
	if (key.startsWith('event-sound:')) {
		const type = key.slice('event-sound:'.length);
		return Object.hasOwn(settings.alerts, type) ? settings.alerts[type as BotEventType]?.soundPath || null : null;
	}
	return Object.hasOwn(settings.alerts, key) ? settings.alerts[key as BotEventType]?.mediaPath || null : null;
}
