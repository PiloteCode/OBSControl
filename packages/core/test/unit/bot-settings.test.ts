import { describe, expect, it } from 'vitest';
import { applyBotSettingsPatch, deepMerge, mergeBotSettings } from '../../src/bot/settings.js';
import { defaultBotSettings } from '../../src/bot/types.js';

describe('fusion des réglages', () => {
	it('une modification partielle garde le reste de la section', () => {
		const current = defaultBotSettings();
		current.moderation.bannedWords.words = ['mot'];
		current.moderation.timeoutSec = 300;

		const next = applyBotSettingsPatch(current, { moderation: { enabled: true } } as never);

		expect(next.moderation.enabled).toBe(true);
		expect(next.moderation.timeoutSec).toBe(300);
		expect(next.moderation.bannedWords.words).toEqual(['mot']);
	});

	it('fusionne aussi les sous-sections', () => {
		const next = applyBotSettingsPatch(defaultBotSettings(), { moderation: { links: { allowDomains: ['exemple.com'] } } } as never);
		expect(next.moderation.links.allowDomains).toEqual(['exemple.com']);
		expect(next.moderation.links.enabled).toBe(true);
		expect(next.moderation.links.permitSec).toBe(60);
	});

	it('les listes se remplacent', () => {
		expect(deepMerge({ a: [1, 2] }, { a: [3] })).toEqual({ a: [3] });
	});

	it('ne touche ni aux commandes ni aux messages automatiques', () => {
		const current = defaultBotSettings();
		current.commands = [{ name: 'a' } as never];
		const next = applyBotSettingsPatch(current, { commands: [], timers: [{ id: 'x' }], prefix: '?' } as never);
		expect(next.commands).toHaveLength(1);
		expect(next.timers).toEqual([]);
		expect(next.prefix).toBe('?');
	});

	it("une alerte retirée disparaît", () => {
		const current = defaultBotSettings();
		current.alerts = { follow: { mediaPath: 'a.webm', durationSec: 5 }, raid: { mediaPath: 'b.webm', durationSec: 5 } };
		const next = applyBotSettingsPatch(current, { alerts: { raid: { mediaPath: 'b.webm', durationSec: 5 } } });
		expect(Object.keys(next.alerts)).toEqual(['raid']);
	});

	it('refuse une valeur invalide avec un message lisible, sans modifier les réglages', () => {
		const current = defaultBotSettings();
		expect(() => applyBotSettingsPatch(current, { moderation: { bannedWords: { words: 'pas une liste' } } } as never)).toThrow(/invalides/);
		expect(current.moderation.bannedWords.words).toEqual([]);
		expect(() => applyBotSettingsPatch(current, { ai: { permission: 'admin' } } as never)).toThrow(/invalides/);
		expect(() => applyBotSettingsPatch(current, { moderation: { timeoutSec: -5 } } as never)).toThrow(/invalides/);
	});

	it("refuse une action de récompense hors de la liste fermée", () => {
		const rewards = [{ reward: 'x', message: '', enabled: true, actions: [{ type: 'obs_request', requestType: 'StopStream' }] }];
		expect(() => applyBotSettingsPatch(defaultBotSettings(), { rewards } as never)).toThrow(/invalides/);
	});

	it('ignore une tentative de pollution de prototype', () => {
		const merged = deepMerge({ a: 1 }, JSON.parse('{"__proto__": {"pirate": true}, "b": 2}'));
		expect(merged).toEqual({ a: 1, b: 2 });
		expect(({} as Record<string, unknown>).pirate).toBeUndefined();
	});
});

describe('lecture depuis le disque', () => {
	it('sans fichier : valeurs par défaut', () => {
		expect(mergeBotSettings(null)).toEqual(defaultBotSettings());
	});

	it("complète un ancien fichier auquel il manque des réglages", () => {
		const merged = mergeBotSettings({ prefix: '?', moderation: { enabled: true } } as never);
		expect(merged.prefix).toBe('?');
		expect(merged.moderation.enabled).toBe(true);
		expect(merged.moderation.links.permitSec).toBe(60);
		expect(merged.ai.model).toBe('claude-opus-5-5');
	});
});
