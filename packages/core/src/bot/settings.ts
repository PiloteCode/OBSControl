// Fusion et validation des réglages du bot.
import { z } from 'zod';
import { randomUUID } from 'node:crypto';
import { normalizeLogin } from './presence.js';
import { defaultBotSettings, type AlertRule, type BotSettings, type CustomWidget } from './types.js';

const permission = z.enum(['everyone', 'subscriber', 'vip', 'moderator', 'broadcaster']);
const moderationAction = z.enum(['delete', 'timeout']);
const seconds = z.number().min(0);

const botAction = z.discriminatedUnion('type', [
	z.object({ type: z.literal('switch_scene'), scene: z.string() }),
	z.object({ type: z.literal('toggle_source'), scene: z.string(), source: z.string(), visible: z.boolean().optional(), durationSec: seconds.optional() }),
	z.object({ type: z.literal('set_text'), source: z.string(), text: z.string() }),
	z.object({ type: z.literal('restart_media'), source: z.string() }),
	z.object({ type: z.literal('hotkey'), name: z.string() }),
	z.object({ type: z.literal('mute_input'), input: z.string(), muted: z.boolean().optional() }),
]);

/** Règle d'alerte personnalisée, à l'entrée comme sur le disque. */
export const alertRuleSchema = z.object({
	id: z.string().min(1).max(64),
	name: z.string().min(1).max(80),
	enabled: z.boolean(),
	trigger: z.discriminatedUnion('type', [
		z.object({
			type: z.literal('viewer_joined'),
			logins: z.array(z.string().min(1).max(64)).max(500),
			onlyWhenLive: z.boolean(),
			cooldownMin: z.number().min(0).max(100_000),
		}),
		z.object({
			type: z.literal('chat_keyword'),
			keywords: z.array(z.string().min(1).max(100)).max(100),
			permission,
			cooldownSec: z.number().min(0).max(1_000_000),
		}),
	]),
	label: z.string().max(60),
	message: z.string().max(200),
	chatMessage: z.string().max(500),
	mediaPath: z.string().max(1024),
	durationSec: z.number().positive().max(120),
	soundPath: z.string().max(1024).optional(),
	soundVolume: z.number().min(0).max(100).optional(),
	personalSounds: z.record(z.string().min(1).max(64), z.object({ path: z.string().min(1).max(1024), volume: z.number().min(0).max(100).optional() })).optional(),
	soundMaxSec: z.number().positive().max(600).optional(),
});

/** Widget personnalisé. La taille est limitée : ce code est envoyé tel quel à OBS. */
export const customWidgetSchema = z.object({
	id: z.string().min(1).max(64),
	name: z.string().min(1).max(80),
	html: z.string().max(200_000),
	css: z.string().max(200_000),
	js: z.string().max(200_000),
	width: z.number().int().min(16).max(7680),
	height: z.number().int().min(16).max(4320),
});

const eventTemplate = z.object({ enabled: z.boolean(), message: z.string().max(500) });
const alertMedia = z.object({ mediaPath: z.string(), durationSec: z.number().positive().max(120), soundPath: z.string().max(1024).optional() });

const botSettingsSchema = z.object({
	enabled: z.boolean(),
	prefix: z.string().min(1).max(3),
	commands: z.array(z.object({}).passthrough()),
	timers: z.array(z.object({}).passthrough()),
	disabledBuiltins: z.array(z.string()),
	moderation: z.object({
		enabled: z.boolean(),
		exemptVip: z.boolean(),
		exemptSubscribers: z.boolean(),
		escalate: z.boolean(),
		timeoutSec: z.number().int().min(1).max(1_209_600),
		warnInChat: z.boolean(),
		links: z.object({ enabled: z.boolean(), action: moderationAction, allowDomains: z.array(z.string()), permitSec: seconds }),
		caps: z.object({ enabled: z.boolean(), action: moderationAction, minLength: z.number().int().min(1), percent: z.number().min(1).max(100) }),
		bannedWords: z.object({ enabled: z.boolean(), action: moderationAction, words: z.array(z.string()) }),
		symbols: z.object({ enabled: z.boolean(), action: moderationAction, minLength: z.number().int().min(1), percent: z.number().min(1).max(100) }),
		repetition: z.object({ enabled: z.boolean(), action: moderationAction, maxRepeats: z.number().int().min(2), windowSec: z.number().positive() }),
	}),
	ai: z.object({
		enabled: z.boolean(),
		model: z.string().min(1),
		persona: z.string().max(4000),
		respondToMentions: z.boolean(),
		permission,
		cooldownUserSec: seconds,
		cooldownGlobalSec: seconds,
		maxPerHour: z.number().int().min(1),
		contextMessages: z.number().int().min(0).max(100),
	}),
	events: z.object({ follow: eventTemplate, subscribe: eventTemplate, resub: eventTemplate, gift: eventTemplate, cheer: eventTemplate, raid: eventTemplate }),
	autoShoutoutOnRaid: z.boolean(),
	rewards: z.array(z.object({ reward: z.string().min(1), message: z.string().max(500), actions: z.array(botAction), enabled: z.boolean() })),
	alerts: z.record(z.enum(['follow', 'subscribe', 'resub', 'gift', 'cheer', 'raid']), alertMedia.optional()),
	alertRules: z.array(alertRuleSchema),
	widgets: z.array(customWidgetSchema),
});

function isPlainObject(value: unknown): value is Record<string, unknown> {
	return !!value && typeof value === 'object' && !Array.isArray(value);
}

/** Fusion récursive : les objets se combinent, les listes et les valeurs simples se remplacent. */
export function deepMerge<T>(base: T, patch: unknown): T {
	if (!isPlainObject(base) || !isPlainObject(patch)) return (patch === undefined ? base : patch) as T;
	const result: Record<string, unknown> = { ...base };
	for (const [key, value] of Object.entries(patch)) {
		if (key === '__proto__' || key === 'constructor' || key === 'prototype') continue;
		result[key] = key in base ? deepMerge((base as Record<string, unknown>)[key], value) : value;
	}
	return result as T;
}

/** Complète des réglages lus sur le disque : un réglage ajouté dans une version récente reçoit sa valeur par défaut. */
export function mergeBotSettings(saved: Partial<BotSettings> | null): BotSettings {
	return saved ? deepMerge(defaultBotSettings(), saved) : defaultBotSettings();
}

/**
 * Applique une modification partielle. Commandes, messages automatiques, règles d'alerte et widgets
 * ont leurs propres outils : ils ne changent pas ici. Lève une erreur lisible si le résultat n'est pas valide.
 */
export function applyBotSettingsPatch(current: BotSettings, patch: Partial<BotSettings>): BotSettings {
	const { commands: _commands, timers: _timers, alertRules: _rules, widgets: _widgets, ...editable } = patch;
	// Une alerte retirée doit disparaître : la section se remplace au lieu de se fusionner.
	const merged = deepMerge(current, editable);
	if (editable.alerts) merged.alerts = editable.alerts;

	const parsed = botSettingsSchema.safeParse(merged);
	if (!parsed.success) throw new Error(`Réglages du bot invalides : ${z.prettifyError(parsed.error)}`);
	return merged;
}

/** Crée ou modifie une règle d'alerte. Les champs non précisés gardent leur valeur. Rend la règle enregistrée. */
export function upsertAlertRule(settings: BotSettings, input: Partial<AlertRule>): AlertRule {
	const id = input.id ?? randomUUID().slice(0, 8);
	const existing = settings.alertRules.find((rule) => rule.id === id);
	const candidate = {
		enabled: true,
		label: '',
		message: '',
		chatMessage: '',
		mediaPath: '',
		durationSec: 6,
		...existing,
		...input,
		id,
	} as AlertRule;

	if (candidate.trigger?.type === 'viewer_joined') {
		const logins = [...new Set(candidate.trigger.logins.map(normalizeLogin).filter(Boolean))];
		candidate.trigger = { ...candidate.trigger, logins };
		// Une personne retirée de la liste emporte sa musique.
		if (candidate.personalSounds) {
			candidate.personalSounds = Object.fromEntries(
				Object.entries(candidate.personalSounds)
					.map(([login, sound]) => [normalizeLogin(login), sound] as const)
					.filter(([login, sound]) => logins.includes(login) && !!sound?.path),
			);
		}
	} else {
		delete candidate.personalSounds;
	}

	const parsed = alertRuleSchema.safeParse(candidate);
	if (!parsed.success) throw new Error(`Règle invalide : ${z.prettifyError(parsed.error)}`);
	settings.alertRules = existing ? settings.alertRules.map((rule) => (rule.id === id ? candidate : rule)) : [...settings.alertRules, candidate];
	return candidate;
}

/** Crée ou modifie un widget. Rend le widget enregistré. */
export function upsertWidget(settings: BotSettings, input: Partial<CustomWidget>): CustomWidget {
	const id = input.id ?? randomUUID().slice(0, 8);
	const existing = settings.widgets.find((widget) => widget.id === id);
	const candidate = { html: '', css: '', js: '', width: 600, height: 200, ...existing, ...input, id } as CustomWidget;

	const parsed = customWidgetSchema.safeParse(candidate);
	if (!parsed.success) throw new Error(`Widget invalide : ${z.prettifyError(parsed.error)}`);
	settings.widgets = existing ? settings.widgets.map((widget) => (widget.id === id ? candidate : widget)) : [...settings.widgets, candidate];
	return candidate;
}
