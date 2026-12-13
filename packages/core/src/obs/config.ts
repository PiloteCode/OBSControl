// Découverte automatique de la connexion à OBS : rien à copier-coller pour l'utilisateur.
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

export interface ObsEndpoint {
	url: string;
	password?: string;
	/** null quand la configuration d'obs-websocket n'a pas pu être lue. */
	serverEnabled: boolean | null;
	source: 'env' | 'obs-config' | 'default';
}

export function roamingDir(): string {
	return process.env.APPDATA ?? join(homedir(), 'AppData', 'Roaming');
}

/** Dossier de configuration d'OBS (%APPDATA%\obs-studio). */
export function obsConfigDir(): string {
	return process.env.OBSCONTROL_OBS_CONFIG_DIR ?? join(roamingDir(), 'obs-studio');
}

/** Dossier de données d'OBSControl (%APPDATA%\OBSControl). */
export function appDataDir(): string {
	return process.env.OBSCONTROL_DATA_DIR ?? join(roamingDir(), 'OBSControl');
}

export function obsWebSocketConfigPath(): string {
	return join(obsConfigDir(), 'plugin_config', 'obs-websocket', 'config.json');
}

interface RawWebSocketConfig {
	server_enabled?: boolean;
	server_port?: number;
	auth_required?: boolean;
	server_password?: string;
}

export function discoverEndpoint(): ObsEndpoint {
	const envUrl = process.env.OBS_WS_URL;
	if (envUrl) {
		return { url: envUrl, password: process.env.OBS_WS_PASSWORD, serverEnabled: null, source: 'env' };
	}

	const path = obsWebSocketConfigPath();
	if (existsSync(path)) {
		try {
			const raw = JSON.parse(readFileSync(path, 'utf8')) as RawWebSocketConfig;
			return {
				url: `ws://127.0.0.1:${raw.server_port ?? 4455}`,
				password: raw.auth_required === false ? undefined : raw.server_password,
				serverEnabled: raw.server_enabled ?? null,
				source: 'obs-config',
			};
		} catch {
			// Fichier en cours d'écriture ou illisible : on retombe sur les valeurs par défaut.
		}
	}
	return { url: 'ws://127.0.0.1:4455', serverEnabled: null, source: 'default' };
}
