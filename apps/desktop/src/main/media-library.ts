// Bibliothèque des musiques : l'application garde sa propre copie de chaque musique utilisée.
// Supprimer ou déplacer le fichier d'origine ne casse donc aucune alerte.
import { randomUUID } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { basename, extname, join, resolve, sep } from 'node:path';
import type { AlertRule, BotSettings } from '@obscontrol/core';

const MAX_FILE_BYTES = 100 * 1024 * 1024;
const AUDIO_EXTENSIONS = new Set(['.mp3', '.wav', '.ogg', '.opus', '.m4a', '.aac', '.flac']);

/** Nom de fichier lisible et sans risque, tiré du nom d'origine. */
function slug(name: string): string {
	const cleaned = name
		.normalize('NFD')
		.replace(/\p{M}/gu, '')
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, '-')
		.replace(/^-+|-+$/g, '')
		.slice(0, 40);
	return cleaned || 'musique';
}

export class MediaLibrary {
	constructor(readonly dir: string) {}

	/** Vrai si le fichier est une copie gardée par l'application. */
	contains(path: string): boolean {
		return resolve(path).toLowerCase().startsWith(resolve(this.dir).toLowerCase() + sep);
	}

	/** Contenu d'une musique, pour choisir le passage à garder. */
	readAudio(path: string): Buffer {
		if (!AUDIO_EXTENSIONS.has(extname(path).toLowerCase())) throw new Error('Format de fichier non pris en charge.');
		if (!existsSync(path)) throw new Error(`Fichier introuvable : ${path}`);
		if (statSync(path).size > MAX_FILE_BYTES) throw new Error('Fichier trop lourd : 100 Mo au plus.');
		return readFileSync(path);
	}

	/** Enregistre un passage coupé, au format WAV. Rend le chemin de la copie. */
	saveClip(bytes: Uint8Array, sourceName: string): string {
		const head = Buffer.from(bytes.buffer, bytes.byteOffset, Math.min(12, bytes.byteLength)).toString('latin1');
		if (bytes.byteLength < 44 || !head.startsWith('RIFF') || head.slice(8, 12) !== 'WAVE') throw new Error('Passage invalide.');
		if (bytes.byteLength > MAX_FILE_BYTES) throw new Error('Passage trop lourd.');
		mkdirSync(this.dir, { recursive: true });
		const path = join(this.dir, `${slug(sourceName)}-${randomUUID().slice(0, 8)}.wav`);
		writeFileSync(path, bytes);
		return path;
	}

	/** Une musique choisie hors de l'application (par Claude, ou avant cette fonction) est copiée ici. */
	adopt(path: string): string {
		if (!path || this.contains(path)) return path;
		const extension = extname(path).toLowerCase();
		if (!AUDIO_EXTENSIONS.has(extension)) throw new Error(`Format de musique non pris en charge : ${basename(path)}`);
		if (!existsSync(path)) throw new Error(`Musique introuvable : ${path}`);
		if (statSync(path).size > MAX_FILE_BYTES) throw new Error(`Musique trop lourde, 100 Mo au plus : ${basename(path)}`);
		mkdirSync(this.dir, { recursive: true });
		const copy = join(this.dir, `${slug(basename(path, extension))}-${randomUUID().slice(0, 8)}${extension}`);
		copyFileSync(path, copy);
		return copy;
	}

	adoptRule(rule: Partial<AlertRule>): Partial<AlertRule> {
		const adopted = { ...rule };
		if (rule.soundPath) adopted.soundPath = this.adopt(rule.soundPath);
		if (rule.personalSounds) {
			adopted.personalSounds = Object.fromEntries(Object.entries(rule.personalSounds).map(([login, sound]) => [login, sound?.path ? { ...sound, path: this.adopt(sound.path) } : sound]));
		}
		return adopted;
	}

	/** Supprime les copies que plus rien n'utilise. Ne touche jamais à un fichier hors de la bibliothèque. */
	prune(used: Iterable<string>): string[] {
		if (!existsSync(this.dir)) return [];
		const keep = new Set([...used].filter(Boolean).map((path) => resolve(path).toLowerCase()));
		const removed: string[] = [];
		for (const entry of readdirSync(this.dir, { withFileTypes: true })) {
			if (!entry.isFile()) continue;
			const path = join(this.dir, entry.name);
			if (keep.has(resolve(path).toLowerCase())) continue;
			rmSync(path, { force: true });
			removed.push(entry.name);
		}
		return removed;
	}
}

/** Toutes les musiques utilisées par les réglages du bot. */
export function soundsInUse(settings: BotSettings): string[] {
	const paths: string[] = [];
	for (const rule of settings.alertRules) {
		if (rule.soundPath) paths.push(rule.soundPath);
		for (const sound of Object.values(rule.personalSounds ?? {})) if (sound?.path) paths.push(sound.path);
	}
	for (const media of Object.values(settings.alerts)) if (media?.soundPath) paths.push(media.soundPath);
	return paths;
}
