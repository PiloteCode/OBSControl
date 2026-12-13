// Réglages (JSON lisible) et secrets (chiffrés par Windows via safeStorage, jamais envoyés à l'interface).
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { appDataDir, DEFAULT_AI_MODEL, mergeBotSettings, type BotSettings, type TwitchAccount, type TwitchAccountStore, type TwitchRole } from '@obscontrol/core';
import { safeStorage } from 'electron';
import type { AppSettings } from '../shared/types.js';

export interface YouTubeTokens {
	accessToken: string;
	refreshToken: string;
	expiresAt: number;
}

interface Secrets {
	anthropicKey?: string;
	youtubeSecret?: string;
	youtubeTokens?: YouTubeTokens;
	twitch?: Partial<Record<TwitchRole, TwitchAccount>>;
}

function defaultSettings(): AppSettings {
	return {
		twitchClientId: '',
		youtubeClientId: '',
		launchWithObs: false,
		chat: { model: DEFAULT_AI_MODEL, autonomy: 'ask' },
	};
}

/** Écriture atomique : une coupure pendant l'enregistrement ne doit pas corrompre le fichier. */
function writeAtomic(path: string, content: string | Buffer): void {
	mkdirSync(dirname(path), { recursive: true });
	const temporary = `${path}.tmp`;
	writeFileSync(temporary, content);
	renameSync(temporary, path);
}

function readJson<T>(path: string): T | null {
	if (!existsSync(path)) return null;
	try {
		return JSON.parse(readFileSync(path, 'utf8')) as T;
	} catch {
		return null;
	}
}

export class Store implements TwitchAccountStore {
	private readonly dir = appDataDir();
	private readonly settingsPath = join(this.dir, 'config.json');
	private readonly botPath = join(this.dir, 'bot.json');
	private readonly secretsPath = join(this.dir, 'secrets.bin');
	private secretsCache: Secrets | null = null;

	settings: AppSettings;

	constructor() {
		const saved = readJson<Partial<AppSettings>>(this.settingsPath);
		const defaults = defaultSettings();
		this.settings = { ...defaults, ...saved, chat: { ...defaults.chat, ...saved?.chat } };
	}

	saveSettings(): void {
		writeAtomic(this.settingsPath, JSON.stringify(this.settings, null, 2));
	}

	loadBotSettings(): BotSettings {
		return mergeBotSettings(readJson<Partial<BotSettings>>(this.botPath));
	}

	saveBotSettings(settings: BotSettings): void {
		writeAtomic(this.botPath, JSON.stringify(settings, null, 2));
	}

	secrets(): Secrets {
		if (this.secretsCache) return this.secretsCache;
		let loaded: Secrets = {};
		if (existsSync(this.secretsPath) && safeStorage.isEncryptionAvailable()) {
			try {
				loaded = JSON.parse(safeStorage.decryptString(readFileSync(this.secretsPath))) as Secrets;
			} catch {
				// Fichier chiffré par une autre session Windows : les comptes devront être reconnectés.
			}
		}
		this.secretsCache = loaded;
		return loaded;
	}

	updateSecrets(change: Partial<Secrets>): void {
		const next = { ...this.secrets(), ...change };
		this.secretsCache = next;
		if (!safeStorage.isEncryptionAvailable()) {
			throw new Error('Le chiffrement du système est indisponible : le secret reste en mémoire et sera perdu à la fermeture.');
		}
		writeAtomic(this.secretsPath, safeStorage.encryptString(JSON.stringify(next)));
	}

	// TwitchAccountStore
	get(role: TwitchRole): TwitchAccount | null {
		return this.secrets().twitch?.[role] ?? null;
	}

	set(role: TwitchRole, account: TwitchAccount | null): void {
		const twitch = { ...this.secrets().twitch };
		if (account) twitch[role] = account;
		else delete twitch[role];
		this.updateSecrets({ twitch });
	}
}
