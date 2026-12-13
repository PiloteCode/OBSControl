// Pont HTTP vers l'application : c'est ainsi que le serveur MCP atteint Twitch et le bot.
// L'application publie son port et un jeton dans %APPDATA%\OBSControl\local-api.json.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { appDataDir } from './obs/config.js';
import type { AppBridge } from './tools/define.js';

export interface LocalApiInfo {
	port: number;
	token: string;
}

export function localApiInfoPath(): string {
	return join(appDataDir(), 'local-api.json');
}

const APP_NOT_RUNNING =
	"L'application OBSControl n'est pas lancée. Les fonctions Twitch, bot et YouTube passent par elle : demande à l'utilisateur de l'ouvrir.";

export function createHttpBridge(): AppBridge {
	return {
		async call<T>(method: string, params?: unknown): Promise<T> {
			const path = localApiInfoPath();
			if (!existsSync(path)) throw new Error(APP_NOT_RUNNING);
			const info = JSON.parse(readFileSync(path, 'utf8')) as LocalApiInfo;

			let response: Response;
			try {
				response = await fetch(`http://127.0.0.1:${info.port}/rpc`, {
					method: 'POST',
					headers: { 'content-type': 'application/json', authorization: `Bearer ${info.token}` },
					body: JSON.stringify({ method, params }),
				});
			} catch {
				throw new Error(APP_NOT_RUNNING);
			}

			const body = (await response.json()) as { result?: T; error?: string };
			if (!response.ok || body.error) throw new Error(body.error ?? `Erreur ${response.status} de l'application OBSControl.`);
			return body.result as T;
		},
	};
}
