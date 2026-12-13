#!/usr/bin/env node
// Installe OBSControl sur cette machine.
//
//   node scripts/setup.mjs                     compile si besoin, installe le plugin, enregistre le serveur MCP
//   node scripts/setup.mjs --enable-websocket  active aussi le serveur WebSocket d'OBS (OBS doit être fermé)
//   node scripts/setup.mjs --claude-desktop    enregistre aussi le serveur dans Claude Desktop
//   node scripts/setup.mjs --no-mcp            n'enregistre pas le serveur MCP
//   node scripts/setup.mjs --uninstall         retire le plugin et l'enregistrement MCP
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = new Set(process.argv.slice(2));

const programData = process.env.ProgramData ?? 'C:\\ProgramData';
const roaming = process.env.APPDATA ?? join(homedir(), 'AppData', 'Roaming');
const pluginTarget = join(programData, 'obs-studio', 'plugins', 'obs-control');
const pluginSource = join(root, 'plugin', 'dist', 'obs-control');
const mcpPath = join(root, 'packages', 'mcp-server', 'dist', 'obscontrol-mcp.cjs');
const wsConfig = join(roaming, 'obs-studio', 'plugin_config', 'obs-websocket', 'config.json');
const desktopConfig = join(roaming, 'Claude', 'claude_desktop_config.json');

const say = (message) => console.log(message);
const done = (message) => console.log(`  ok   ${message}`);
const todo = (message) => console.log(`  ->   ${message}`);

function obsRunning() {
	const result = spawnSync('tasklist', ['/FI', 'IMAGENAME eq obs64.exe', '/FO', 'CSV', '/NH'], { encoding: 'utf8' });
	return result.stdout.toLowerCase().includes('obs64.exe');
}

function run(command, commandArgs) {
	const result = spawnSync(command, commandArgs, { cwd: root, stdio: 'inherit', shell: command === 'pnpm' });
	if (result.status !== 0) throw new Error(`Échec de : ${command} ${commandArgs.join(' ')}`);
}

function findClaude() {
	const result = spawnSync('where.exe', ['claude'], { encoding: 'utf8' });
	if (result.status !== 0) return null;
	return result.stdout.split(/\r?\n/).map((line) => line.trim()).find((line) => line.toLowerCase().endsWith('.exe')) ?? null;
}

function uninstall() {
	say('Désinstallation\n');
	if (existsSync(pluginTarget)) {
		if (obsRunning()) {
			todo('Ferme OBS puis relance cette commande : il verrouille le plugin.');
		} else {
			rmSync(pluginTarget, { recursive: true, force: true });
			done('Plugin retiré.');
		}
	}
	const claude = findClaude();
	if (claude) {
		spawnSync(claude, ['mcp', 'remove', 'obscontrol', '--scope', 'user'], { encoding: 'utf8' });
		done('Serveur MCP retiré de Claude Code.');
	}
	say(`\nConservé : tes destinations (%APPDATA%\\obs-studio\\plugin_config\\obs-control) et tes réglages (%APPDATA%\\OBSControl). Supprime ces dossiers pour tout effacer.`);
}

function install() {
	say('Installation d\'OBSControl\n');

	if (!existsSync(join(pluginSource, 'bin', '64bit', 'obs-control.dll'))) {
		say('Compilation du plugin natif...');
		run('node', [join(root, 'plugin', 'build.mjs')]);
	}
	if (!existsSync(mcpPath)) {
		say('Construction du serveur MCP...');
		run('pnpm', ['--filter', '@obscontrol/mcp-server', 'run', 'build']);
	}

	const running = obsRunning();

	try {
		mkdirSync(dirname(pluginTarget), { recursive: true });
		cpSync(pluginSource, pluginTarget, { recursive: true, force: true });
		done(`Plugin installé : ${pluginTarget}`);
		if (running) todo('OBS est ouvert : redémarre-le pour charger le plugin.');
	} catch (error) {
		if (running) todo('Ferme OBS puis relance cette commande : il verrouille le plugin déjà installé.');
		else throw error;
	}

	if (!args.has('--no-mcp')) {
		const claude = findClaude();
		if (claude) {
			spawnSync(claude, ['mcp', 'remove', 'obscontrol', '--scope', 'user'], { encoding: 'utf8' });
			execFileSync(claude, ['mcp', 'add-json', 'obscontrol', JSON.stringify({ type: 'stdio', command: process.execPath, args: [mcpPath] }), '--scope', 'user'], { encoding: 'utf8', stdio: 'pipe' });
			done('Serveur MCP enregistré dans Claude Code (tous tes projets).');
		} else {
			todo('Claude Code introuvable : serveur MCP non enregistré.');
		}
	}

	if (args.has('--claude-desktop')) {
		let config = {};
		if (existsSync(desktopConfig)) {
			config = JSON.parse(readFileSync(desktopConfig, 'utf8'));
			copyFileSync(desktopConfig, `${desktopConfig}.obscontrol-backup`);
		} else {
			mkdirSync(dirname(desktopConfig), { recursive: true });
		}
		config.mcpServers = { ...config.mcpServers, obscontrol: { command: process.execPath, args: [mcpPath] } };
		writeFileSync(desktopConfig, JSON.stringify(config, null, 2));
		done('Serveur MCP enregistré dans Claude Desktop : redémarre-le.');
	}

	const ws = existsSync(wsConfig) ? JSON.parse(readFileSync(wsConfig, 'utf8')) : null;
	if (ws?.server_enabled) {
		done(`Serveur WebSocket actif (port ${ws.server_port}).`);
	} else if (args.has('--enable-websocket') && ws && !running) {
		copyFileSync(wsConfig, `${wsConfig}.obscontrol-backup`);
		writeFileSync(wsConfig, JSON.stringify({ ...ws, server_enabled: true }, null, 4));
		done('Serveur WebSocket activé.');
	} else {
		todo('Dans OBS : Outils > Paramètres du serveur WebSocket > coche « Activer le serveur WebSocket » > OK.');
	}

	say('\nEnsuite :');
	say('  pnpm build:js   puis   pnpm start     pour ouvrir l\'application');
	say('  claude                                 puis demande par exemple « fais un point sur mon OBS »');
}

try {
	if (args.has('--uninstall')) uninstall();
	else install();
} catch (error) {
	console.error(`\nÉchec : ${error.message}`);
	process.exit(1);
}
