// Musiques des alertes : laquelle joue pour qui, et ce que le serveur accepte de servir.
import { describe, expect, it } from 'vitest';
import { DEFAULT_SOUND_MAX_SEC, resolveAlertMedia, soundCueForEvent, soundCueForRule } from '../../src/bot/alert-sounds.js';
import { BotEngine, type BotServices } from '../../src/bot/engine.js';
import { upsertAlertRule } from '../../src/bot/settings.js';
import { defaultBotSettings, type AlertRule, type BotAlert, type BotSettings } from '../../src/bot/types.js';

function rule(overrides: Partial<AlertRule> = {}): AlertRule {
	return {
		id: 'stars',
		name: 'Stars',
		enabled: true,
		trigger: { type: 'viewer_joined', logins: ['zerator', 'squeezie', 'gotaga'], onlyWhenLive: true, cooldownMin: 180 },
		label: '',
		message: '',
		chatMessage: '',
		mediaPath: '',
		durationSec: 6,
		...overrides,
	};
}

const withSounds = (): AlertRule =>
	rule({
		soundPath: 'C:/musiques/liste.mp3',
		soundVolume: 50,
		personalSounds: { zerator: { path: 'C:/musiques/zerator.mp3', volume: 25 }, squeezie: { path: 'C:/musiques/squeezie.ogg' } },
	});

describe('quelle musique pour qui', () => {
	it('une personne avec sa musique entend la sienne, à son volume', () => {
		expect(soundCueForRule(withSounds(), 'zerator')).toEqual({ key: 'sound:stars:zerator', volume: 0.25, maxSec: DEFAULT_SOUND_MAX_SEC });
	});

	it('sans volume précisé, elle joue à fond', () => {
		expect(soundCueForRule(withSounds(), 'squeezie')?.volume).toBe(1);
	});

	it('les autres ont la musique de la liste, au volume de la liste', () => {
		expect(soundCueForRule(withSounds(), 'gotaga')).toEqual({ key: 'sound:stars', volume: 0.5, maxSec: DEFAULT_SOUND_MAX_SEC });
	});

	it('le pseudo ne dépend pas de la casse', () => {
		expect(soundCueForRule(withSounds(), 'ZeratoR')?.key).toBe('sound:stars:zerator');
	});

	it('sans aucune musique, pas de son', () => {
		expect(soundCueForRule(rule(), 'zerator')).toBeUndefined();
		expect(soundCueForRule(rule({ soundPath: '' }), 'zerator')).toBeUndefined();
	});

	it('la limite de durée suit la règle, et un volume hors limites est ramené', () => {
		expect(soundCueForRule(rule({ soundPath: 'a.mp3', soundMaxSec: 12, soundVolume: 500 }), 'x')).toEqual({ key: 'sound:stars', volume: 1, maxSec: 12 });
	});

	it("une règle enregistrée avant l'ajout des musiques continue de fonctionner", () => {
		const old = rule() as AlertRule;
		delete old.soundPath;
		delete old.personalSounds;
		expect(soundCueForRule(old, 'zerator')).toBeUndefined();
	});

	it('un événement joue sa musique, s\'il en a une', () => {
		expect(soundCueForEvent('follow', { mediaPath: '', durationSec: 6, soundPath: 'f.mp3' })).toEqual({ key: 'event-sound:follow', volume: 1, maxSec: DEFAULT_SOUND_MAX_SEC });
		expect(soundCueForEvent('follow', { mediaPath: 'v.webm', durationSec: 6 })).toBeUndefined();
		expect(soundCueForEvent('follow', undefined)).toBeUndefined();
	});
});

describe('fichiers servis à l\'overlay', () => {
	function settings(): BotSettings {
		const value = defaultBotSettings();
		value.alertRules = [withSounds(), rule({ id: 'video', mediaPath: 'C:/videos/alerte.webm', trigger: { type: 'chat_keyword', keywords: ['a'], permission: 'everyone', cooldownSec: 1 } })];
		value.alerts = { follow: { mediaPath: 'C:/videos/follow.webm', durationSec: 6, soundPath: 'C:/musiques/follow.mp3' }, raid: { mediaPath: '', durationSec: 6, soundPath: 'C:/musiques/raid.mp3' } };
		return value;
	}

	it.each([
		['sound:stars:zerator', 'C:/musiques/zerator.mp3'],
		['sound:stars:squeezie', 'C:/musiques/squeezie.ogg'],
		['sound:stars', 'C:/musiques/liste.mp3'],
		['rule:video', 'C:/videos/alerte.webm'],
		['follow', 'C:/videos/follow.webm'],
		['event-sound:follow', 'C:/musiques/follow.mp3'],
		['event-sound:raid', 'C:/musiques/raid.mp3'],
	])('%s donne le bon fichier', (key, file) => {
		expect(resolveAlertMedia(settings(), key)).toBe(file);
	});

	it.each([
		'sound:stars:inconnu',
		'sound:inconnue',
		'sound:inconnue:zerator',
		'rule:inconnue',
		'subscribe',
		'raid', // ce raid n'a qu'une musique
		'event-sound:subscribe',
		'../../secrets.bin',
		'preview:1234',
		'',
		// Noms hérités de tout objet JavaScript : ils ne doivent rien renvoyer.
		'constructor',
		'__proto__',
		'event-sound:constructor',
		'sound:stars:constructor',
		'sound:stars:__proto__',
	])('%s ne sert rien', (key) => {
		expect(resolveAlertMedia(settings(), key)).toBeNull();
	});
});

describe('enregistrement', () => {
	const trigger = (logins: string[]) => ({ type: 'viewer_joined' as const, logins, onlyWhenLive: true, cooldownMin: 60 });

	it('nettoie les pseudos des musiques, et une personne retirée emporte sa musique', () => {
		const value = defaultBotSettings();
		const saved = upsertAlertRule(value, {
			name: 'Stars',
			trigger: trigger(['@ZeratoR', 'squeezie']),
			personalSounds: { '@ZeratoR': { path: 'z.mp3', volume: 40 }, squeezie: { path: 's.mp3' }, parti: { path: 'p.mp3' } },
		});
		expect(saved.personalSounds).toEqual({ zerator: { path: 'z.mp3', volume: 40 }, squeezie: { path: 's.mp3' } });

		const changed = upsertAlertRule(value, { id: saved.id, trigger: trigger(['squeezie']) });
		expect(changed.personalSounds).toEqual({ squeezie: { path: 's.mp3' } });
	});

	it('un volume ou une limite invalide est refusé', () => {
		const value = defaultBotSettings();
		expect(() => upsertAlertRule(value, { name: 'x', trigger: trigger(['a']), personalSounds: { a: { path: 'a.mp3', volume: 200 } } })).toThrow(/Règle invalide/);
		expect(() => upsertAlertRule(value, { name: 'x', trigger: trigger(['a']), soundMaxSec: 0 })).toThrow(/Règle invalide/);
	});

	it('une règle par mot-clé n\'a pas de musique par personne', () => {
		const value = defaultBotSettings();
		const saved = upsertAlertRule(value, { name: 'x', trigger: { type: 'chat_keyword', keywords: ['a'], permission: 'everyone', cooldownSec: 1 }, soundPath: 'a.mp3', personalSounds: { a: { path: 'b.mp3' } } });
		expect(saved.personalSounds).toBeUndefined();
		expect(saved.soundPath).toBe('a.mp3');
	});
});

describe('alertes produites par le moteur', () => {
	function engine(rules: AlertRule[], alerts: BotSettings['alerts'] = {}) {
		const fired: BotAlert[] = [];
		const value = defaultBotSettings();
		value.alertRules = rules;
		value.alerts = alerts;
		const services = {
			say: async () => {},
			alert: (alert: BotAlert) => fired.push(alert),
			channelName: () => 'Pilote_Production',
			botLogin: () => null,
			botUserId: () => null,
			log: () => {},
			persist: () => {},
		} as unknown as BotServices;
		return { bot: new BotEngine(value, services), fired };
	}

	it('une arrivée emporte la musique de cette personne', async () => {
		const { bot, fired } = engine([withSounds()]);
		await bot.fireAlertRule(withSounds(), { login: 'zerator', displayName: 'ZeratoR' });
		await bot.fireAlertRule(withSounds(), { login: 'gotaga', displayName: 'Gotaga' });
		expect(fired.map((alert) => alert.sound?.key)).toEqual(['sound:stars:zerator', 'sound:stars']);
	});

	it("le chemin du fichier n'est jamais envoyé à l'overlay", async () => {
		const { bot, fired } = engine([withSounds()]);
		await bot.fireAlertRule(withSounds(), { login: 'zerator', displayName: 'ZeratoR' });
		expect(JSON.stringify(fired[0])).not.toContain('C:/musiques');
	});

	it('un événement avec une musique seule la joue, sans média à afficher', () => {
		const { bot } = engine([], { raid: { mediaPath: '', durationSec: 6, soundPath: 'r.mp3' } });
		const alert = bot.eventAlert('raid', { user: 'Quelqu\'un', amount: 12 });
		expect(alert).toMatchObject({ type: 'raid', user: "Quelqu'un", amount: 12, sound: { key: 'event-sound:raid' } });
		expect(alert.mediaKey).toBeUndefined();
	});

	it('un événement avec un média garde sa clé', () => {
		const { bot } = engine([], { follow: { mediaPath: 'f.webm', durationSec: 6 } });
		const alert = bot.eventAlert('follow', { user: 'A' });
		expect(alert.mediaKey).toBe('follow');
		expect(alert.sound).toBeUndefined();
	});
});
