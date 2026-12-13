// Installation : détection d'OBS, plugin natif, serveur WebSocket et enregistrement du serveur MCP.
import { execFile, execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { appDataDir, discoverEndpoint, obsWebSocketConfigPath, roamingDir } from '@obscontrol/core';
import { app } from 'electron';
import type { SetupStatus } from '../shared/types.js';

export interface McpLaunch {
	command: string;
	args: string[];
	env: Record<string, string>;
}

const PROGRAM_DATA = process.env.ProgramData ?? 'C:\\ProgramData';
export const PLUGIN_TARGET = join(PROGRAM_DATA, 'obs-studio', 'plugins', 'obs-control');

/** Les tests pilotés ne doivent jamais toucher à la configuration réelle de l'utilisateur. */
function refuseDuringTests(): void {
	if (process.env.OBSCONTROL_E2E === '1') throw new Error('Action désactivée pendant les tests automatisés.');
}

/** Racine du monorepo en développement. */
function devRoot(): string {
	return join(app.getAppPath(), '..', '..');
}

export function pluginSource(): string {
	return app.isPackaged ? join(process.resourcesPath, 'plugin', 'obs-control') : join(devRoot(), 'plugin', 'dist', 'obs-control');
}

export function mcpServerPath(): string {
	return app.isPackaged ? join(process.resourcesPath, 'mcp', 'obscontrol-mcp.cjs') : join(devRoot(), 'packages', 'mcp-server', 'dist', 'obscontrol-mcp.cjs');
}

/** L'exécutable d'Electron sert aussi d'interpréteur Node : aucune installation de Node n'est requise. */
export function mcpLaunch(): McpLaunch {
	return { command: process.execPath, args: [mcpServerPath()], env: { ELECTRON_RUN_AS_NODE: '1' } };
}

let cachedCli: string | null | undefined;

export function findClaudeCli(): string | null {
	if (cachedCli !== undefined) return cachedCli;
	const result = spawnSync('where.exe', ['claude'], { encoding: 'utf8', windowsHide: true });
	const candidates = result.status === 0 ? result.stdout.split(/\r?\n/).map((line) => line.trim()).filter(Boolean) : [];
	const local = join(homedir(), '.local', 'bin', 'claude.exe');
	if (existsSync(local)) candidates.push(local);
	// Il faut un véritable .exe : spawn sans shell ne sait pas lancer les scripts .cmd.
	cachedCli = candidates.find((candidate) => candidate.toLowerCase().endsWith('.exe')) ?? null;
	return cachedCli;
}

function findObsDir(): string | null {
	const candidates = [process.env.OBS_DIR, join(process.env.ProgramFiles ?? 'C:\\Program Files', 'obs-studio')];
	return candidates.find((dir): dir is string => !!dir && existsSync(join(dir, 'bin', '64bit', 'obs64.exe'))) ?? null;
}

export function isObsRunning(): boolean {
	const result = spawnSync('tasklist', ['/FI', 'IMAGENAME eq obs64.exe', '/FO', 'CSV', '/NH'], { encoding: 'utf8', windowsHide: true });
	return result.stdout.toLowerCase().includes('obs64.exe');
}

function obsVersion(dir: string): Promise<string | null> {
	const exe = join(dir, 'bin', '64bit', 'obs64.exe').replace(/'/g, "''");
	return new Promise((resolve) => {
		execFile(
			'powershell.exe',
			['-NoProfile', '-Command', `(Get-Item -LiteralPath '${exe}').VersionInfo.ProductVersion`],
			{ encoding: 'utf8', windowsHide: true },
			(error, stdout) => resolve(error ? null : stdout.trim() || null),
		);
	});
}

function claudeDesktopConfigPath(): string {
	return join(roamingDir(), 'Claude', 'claude_desktop_config.json');
}

function isRegisteredInClaudeCode(): boolean {
	const path = join(homedir(), '.claude.json');
	if (!existsSync(path)) return false;
	try {
		const config = JSON.parse(readFileSync(path, 'utf8')) as { mcpServers?: Record<string, unknown> };
		return !!config.mcpServers?.obscontrol;
	} catch {
		return false;
	}
}

function isRegisteredInClaudeDesktop(): boolean {
	const path = claudeDesktopConfigPath();
	if (!existsSync(path)) return false;
	try {
		const config = JSON.parse(readFileSync(path, 'utf8')) as { mcpServers?: Record<string, unknown> };
		return !!config.mcpServers?.obscontrol;
	} catch {
		return false;
	}
}

export async function setupStatus(pluginLoaded: boolean | null, connected: boolean): Promise<SetupStatus> {
	const dir = findObsDir();
	const endpoint = discoverEndpoint();
	const port = /:(\d+)$/.exec(endpoint.url)?.[1];
	return {
		obs: { installed: !!dir, path: dir, version: dir ? await obsVersion(dir) : null, running: isObsRunning() },
		plugin: {
			installed: existsSync(join(PLUGIN_TARGET, 'bin', '64bit', 'obs-control.dll')),
			path: PLUGIN_TARGET,
			available: existsSync(join(pluginSource(), 'bin', '64bit', 'obs-control.dll')),
			loaded: pluginLoaded,
		},
		// Si l'application y est connectée, le serveur est forcément actif, quoi que dise le fichier.
		webSocket: { enabled: connected || endpoint.serverEnabled, port: port ? Number(port) : null, hasPassword: !!endpoint.password },
		mcp: { claudeCode: isRegisteredInClaudeCode(), claudeDesktop: isRegisteredInClaudeDesktop(), claudeCliFound: !!findClaudeCli() },
	};
}

/** Copie le plugin dans le dossier des plugins d'OBS. OBS doit être fermé : il verrouille la DLL. */
export function installPlugin(): void {
	refuseDuringTests();
	const source = pluginSource();
	if (!existsSync(join(source, 'bin', '64bit', 'obs-control.dll'))) {
		throw new Error(`Plugin introuvable (${source}). Compile-le avec « pnpm build:plugin ».`);
	}
	if (isObsRunning()) throw new Error("Ferme OBS avant d'installer le plugin : il verrouille son fichier.");
	try {
		cpSync(source, PLUGIN_TARGET, { recursive: true, force: true });
	} catch (error) {
		throw new Error(`Copie impossible vers ${PLUGIN_TARGET} : ${error instanceof Error ? error.message : String(error)}`);
	}
}

/**
 * Active le serveur WebSocket dans la configuration d'OBS. OBS réécrit ce fichier en se fermant :
 * le modifier pendant qu'il tourne serait sans effet.
 */
export function enableWebSocket(): void {
	refuseDuringTests();
	if (isObsRunning()) {
		throw new Error('OBS est ouvert : active le serveur toi-même dans Outils > Paramètres du serveur WebSocket > « Activer le serveur WebSocket ».');
	}
	const path = obsWebSocketConfigPath();
	if (!existsSync(path)) {
		throw new Error("Configuration d'obs-websocket introuvable : lance OBS une première fois, ou active le serveur dans Outils > Paramètres du serveur WebSocket.");
	}
	const config = JSON.parse(readFileSync(path, 'utf8')) as Record<string, unknown>;
	copyFileSync(path, `${path}.obscontrol-backup`);
	config.server_enabled = true;
	writeFileSync(path, JSON.stringify(config, null, 4));
}

/** Enregistre le serveur MCP dans Claude Code, pour tous les projets de l'utilisateur. */
export function registerInClaudeCode(): void {
	refuseDuringTests();
	const cli = findClaudeCli();
	if (!cli) throw new Error('Claude Code introuvable.');
	const launch = mcpLaunch();
	const definition = JSON.stringify({ type: 'stdio', command: launch.command, args: launch.args, env: launch.env });
	spawnSync(cli, ['mcp', 'remove', 'obscontrol', '--scope', 'user'], { encoding: 'utf8', windowsHide: true });
	try {
		execFileSync(cli, ['mcp', 'add-json', 'obscontrol', definition, '--scope', 'user'], { encoding: 'utf8', windowsHide: true, stdio: 'pipe' });
	} catch (error) {
		throw new Error(`Claude Code a refusé l'enregistrement : ${error instanceof Error ? error.message : String(error)}`);
	}
}

/** Ajoute le serveur MCP à Claude Desktop, sans toucher aux autres serveurs (avec sauvegarde). */
export function registerInClaudeDesktop(): void {
	refuseDuringTests();
	const path = claudeDesktopConfigPath();
	let config: { mcpServers?: Record<string, unknown> } = {};
	if (existsSync(path)) {
		try {
			config = JSON.parse(readFileSync(path, 'utf8'));
		} catch {
			throw new Error(`Le fichier ${path} est illisible : corrige-le avant de relancer l'enregistrement.`);
		}
		copyFileSync(path, `${path}.obscontrol-backup`);
	} else {
		mkdirSync(dirname(path), { recursive: true });
	}
	const launch = mcpLaunch();
	config.mcpServers = { ...config.mcpServers, obscontrol: { command: launch.command, args: launch.args, env: launch.env } };
	writeFileSync(path, JSON.stringify(config, null, 2));
}

/**
 * Indique à OBS comment lancer l'application (menu Outils et démarrage avec OBS). Les arguments
 * sont des objets : obs_data ne sait pas représenter un tableau de chaînes.
 */
export function writeLaunchConfig(launchWithObs: boolean): void {
	const args = app.isPackaged ? [] : [app.getAppPath()];
	const path = join(appDataDir(), 'launch.json');
	mkdirSync(dirname(path), { recursive: true });
	writeFileSync(
		path,
		JSON.stringify({
			command: process.execPath,
			args: args.map((value) => ({ value })),
			cwd: app.isPackaged ? dirname(process.execPath) : app.getAppPath(),
			launchWithObs,
		}),
	);
}
