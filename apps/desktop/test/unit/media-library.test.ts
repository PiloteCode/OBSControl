// Bibliothèque des musiques et découpe d'un passage.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { defaultBotSettings } from '@obscontrol/core';
import { afterEach, describe, expect, it } from 'vitest';
import { MediaLibrary, soundsInUse } from '../../src/main/media-library.js';
import { encodeWav, fadeOutSeconds, peaks, type Samples } from '../../src/renderer/src/lib/audio-clip.js';

const temp: string[] = [];
afterEach(() => {
	for (const dir of temp.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function setup() {
	const root = mkdtempSync(join(tmpdir(), 'obscontrol-media-'));
	temp.push(root);
	const outside = join(root, 'ailleurs');
	mkdirSync(outside);
	return { library: new MediaLibrary(join(root, 'media')), outside };
}

/** Son de test : une sinusoïde, en mono ou en stéréo. */
function sine(seconds: number, frequency: number, channels = 2, rate = 48_000): Samples {
	const length = Math.round(seconds * rate);
	const data = Float32Array.from({ length }, (_, index) => 0.5 * Math.sin((2 * Math.PI * frequency * index) / rate));
	return { numberOfChannels: channels, sampleRate: rate, length, getChannelData: () => data };
}

describe('passage coupé en WAV', () => {
	it('écrit un WAV valable, de la bonne durée', () => {
		const wav = Buffer.from(encodeWav(sine(10, 440), 6, 8));
		expect(wav.toString('latin1', 0, 4)).toBe('RIFF');
		expect(wav.toString('latin1', 8, 12)).toBe('WAVE');
		expect(wav.readUInt16LE(22)).toBe(2);
		expect(wav.readUInt32LE(24)).toBe(48_000);
		expect((wav.length - 44) / 4 / 48_000).toBeCloseTo(2, 3);
	});

	it('commence et finit en fondu, sans claquement', () => {
		const wav = Buffer.from(encodeWav(sine(4, 440, 1), 1, 3));
		const frames = (wav.length - 44) / 2;
		expect(wav.readInt16LE(44)).toBe(0);
		expect(Math.abs(wav.readInt16LE(44 + (frames - 1) * 2))).toBeLessThan(5);
		let loudest = 0;
		for (let frame = frames / 2; frame < frames / 2 + 200; frame++) loudest = Math.max(loudest, Math.abs(wav.readInt16LE(44 + frame * 2)));
		expect(loudest).toBeGreaterThan(15_000);
	});

	it('un passage hors du fichier est ramené dedans', () => {
		const wav = Buffer.from(encodeWav(sine(2, 440, 1), 1.5, 9));
		expect((wav.length - 44) / 2 / 48_000).toBeCloseTo(0.5, 3);
	});

	it('le fondu de fin reste court pour un passage court', () => {
		expect(fadeOutSeconds(30)).toBe(0.5);
		expect(fadeOutSeconds(0.6)).toBeCloseTo(0.2, 5);
	});

	it('forme d\'onde : une valeur par tranche, entre 0 et 1', () => {
		const values = peaks(sine(1, 440), 50);
		expect(values).toHaveLength(50);
		expect(Math.max(...values)).toBeLessThanOrEqual(1);
		expect(Math.min(...values)).toBeGreaterThan(0.4);
	});
});

describe('bibliothèque des musiques', () => {
	it("garde un passage, qui survit à la suppression de l'original", () => {
		const { library, outside } = setup();
		const original = join(outside, 'Ma Chanson Préférée.mp3');
		writeFileSync(original, 'original');
		const clip = library.saveClip(encodeWav(sine(1, 440), 0, 1), 'Ma Chanson Préférée');
		rmSync(original);
		expect(existsSync(clip)).toBe(true);
		expect(library.contains(clip)).toBe(true);
		expect(clip).toMatch(/ma-chanson-preferee-[0-9a-f]{8}\.wav$/);
	});

	it('refuse ce qui n\'est pas un WAV', () => {
		const { library } = setup();
		expect(() => library.saveClip(new TextEncoder().encode('pas un fichier audio, juste du texte assez long pour passer la taille'), 'x')).toThrow('Passage invalide');
	});

	it('copie une musique choisie ailleurs, et rend telle quelle une copie déjà gardée', () => {
		const { library, outside } = setup();
		const original = join(outside, 'theme.ogg');
		writeFileSync(original, 'musique');
		const copy = library.adopt(original);
		expect(library.contains(copy)).toBe(true);
		expect(readFileSync(copy, 'utf8')).toBe('musique');
		expect(library.adopt(copy)).toBe(copy);
		expect(library.adopt('')).toBe('');
	});

	it('refuse une musique absente ou un fichier qui n\'est pas de la musique', () => {
		const { library, outside } = setup();
		expect(() => library.adopt(join(outside, 'absente.mp3'))).toThrow('Musique introuvable');
		writeFileSync(join(outside, 'secret.txt'), 'x');
		expect(() => library.adopt(join(outside, 'secret.txt'))).toThrow('non pris en charge');
		expect(() => library.readAudio(join(outside, 'secret.txt'))).toThrow('non pris en charge');
	});

	it('copie les musiques d\'une règle venue de Claude', () => {
		const { library, outside } = setup();
		writeFileSync(join(outside, 'a.mp3'), 'a');
		writeFileSync(join(outside, 'b.mp3'), 'b');
		const rule = library.adoptRule({ soundPath: join(outside, 'a.mp3'), personalSounds: { zerator: { path: join(outside, 'b.mp3'), volume: 40 } } });
		expect(library.contains(rule.soundPath!)).toBe(true);
		expect(library.contains(rule.personalSounds!.zerator!.path)).toBe(true);
		expect(rule.personalSounds!.zerator!.volume).toBe(40);
	});

	it("au démarrage, supprime les copies inutilisées, et rien d'autre", () => {
		const { library, outside } = setup();
		const used = library.saveClip(encodeWav(sine(1, 440), 0, 1), 'gardee');
		const unused = library.saveClip(encodeWav(sine(1, 440), 0, 1), 'abandonnee');
		const elsewhere = join(outside, 'perso.mp3');
		writeFileSync(elsewhere, 'x');

		const settings = defaultBotSettings();
		settings.alertRules = [
			{ id: 'r', name: 'Stars', enabled: true, trigger: { type: 'viewer_joined', logins: ['a'], onlyWhenLive: true, cooldownMin: 60 }, label: '', message: '', chatMessage: '', mediaPath: '', durationSec: 6, personalSounds: { a: { path: used } }, soundPath: elsewhere },
		];
		expect(soundsInUse(settings)).toEqual([elsewhere, used]);

		expect(library.prune(soundsInUse(settings))).toHaveLength(1);
		expect(existsSync(used)).toBe(true);
		expect(existsSync(unused)).toBe(false);
		expect(existsSync(elsewhere)).toBe(true);
	});

	it('sans bibliothèque, il n\'y a rien à nettoyer', () => {
		const { library } = setup();
		expect(library.prune([])).toEqual([]);
	});
});
