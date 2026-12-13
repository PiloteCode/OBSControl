#!/usr/bin/env node
// Copie isolée d'OBS (mode portable) pour les tests d'intégration.
// Elle a sa propre configuration et son propre port : l'installation réelle n'est jamais touchée.
// Le plugin y lit config/OBSControl/launch.json : sans ce fichier, la copie ne lance aucune application.
//
//   OBSCONTROL_SANDBOX_DIR=<dossier> node scripts/dev/obs-sandbox.mjs setup|plugin|start|stop|status
import { spawn, spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const projectRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) {
	console.error('Définis OBSCONTROL_SANDBOX_DIR : dossier de la copie de test.');
	process.exit(1);
}

const source = process.env.OBS_DIR ?? join(process.env.ProgramFiles ?? 'C:\\Program Files', 'obs-studio');
const obsRoot = join(sandbox, 'obs');
const binDir = join(obsRoot, 'bin', '64bit');
const configDir = join(obsRoot, 'config', 'obs-studio');
const pidFile = join(sandbox, 'obs.pid');

export const SANDBOX_PORT = 4466;
export const SANDBOX_PASSWORD = 'sandbox-password';
export const MAIN_SINK_PORT = 19350;

function writeSeed(relativePath, content) {
	const path = join(configDir, relativePath);
	mkdirSync(dirname(path), { recursive: true });
	writeFileSync(path, content);
}

function setup() {
	if (!existsSync(join(binDir, 'obs64.exe'))) {
		console.log(`Copie d'OBS vers ${obsRoot}...`);
		cpSync(source, obsRoot, { recursive: true });
	}

	writeSeed(
		'global.ini',
		'[General]\r\nEnableAutoUpdates=false\r\nMaxLogs=10\r\nLastVersion=520159232\r\nBrowserHWAccel=false\r\n',
	);
	writeSeed(
		'user.ini',
		[
			'[General]',
			'Pre19Defaults=false',
			'Pre21Defaults=false',
			'Pre23Defaults=false',
			'Pre24.1Defaults=false',
			'ConfirmOnExit=false',
			'FirstRun=true',
			'[Basic]',
			'Profile=Sandbox',
			'ProfileDir=Sandbox',
			'SceneCollection=Sandbox',
			'SceneCollectionFile=Sandbox',
			'',
		].join('\r\n'),
	);
	writeSeed(
		'basic/profiles/Sandbox/basic.ini',
		[
			'[General]',
			'Name=Sandbox',
			'[Output]',
			'Mode=Simple',
			'[SimpleOutput]',
			'StreamEncoder=x264',
			'VBitrate=1500',
			'ABitrate=128',
			'Preset=ultrafast',
			'[Video]',
			'BaseCX=1280',
			'BaseCY=720',
			'OutputCX=1280',
			'OutputCY=720',
			'FPSType=0',
			'FPSCommon=30',
			'',
		].join('\r\n'),
	);
	writeSeed(
		'basic/profiles/Sandbox/service.json',
		JSON.stringify({
			type: 'rtmp_custom',
			settings: { server: `rtmp://127.0.0.1:${MAIN_SINK_PORT}/live`, key: 'main', use_auth: false, bwtest: false },
		}),
	);
	writeSeed(
		'plugin_config/obs-websocket/config.json',
		JSON.stringify({
			alerts_enabled: false,
			auth_required: true,
			first_load: false,
			server_enabled: true,
			server_password: SANDBOX_PASSWORD,
			server_port: SANDBOX_PORT,
		}),
	);
	installPlugin();
	console.log('Copie de test prête.');
}

function installPlugin() {
	const dist = join(projectRoot, 'plugin', 'dist', 'obs-control');
	if (!existsSync(dist)) {
		console.log('Plugin pas encore compilé : étape ignorée.');
		return;
	}
	cpSync(join(dist, 'bin', '64bit', 'obs-control.dll'), join(obsRoot, 'obs-plugins', '64bit', 'obs-control.dll'));
	const localeDir = join(obsRoot, 'data', 'obs-plugins', 'obs-control', 'locale');
	mkdirSync(localeDir, { recursive: true });
	for (const file of readdirSync(join(dist, 'data', 'locale'))) {
		cpSync(join(dist, 'data', 'locale', file), join(localeDir, file));
	}
	console.log('Plugin copié dans la copie de test.');
}

function readPid() {
	if (!existsSync(pidFile)) return null;
	const pid = Number(readFileSync(pidFile, 'utf8').trim());
	return Number.isInteger(pid) && pid > 0 ? pid : null;
}

function isRunning(pid) {
	if (!pid) return false;
	const result = spawnSync('tasklist', ['/FI', `PID eq ${pid}`, '/FO', 'CSV', '/NH'], { encoding: 'utf8' });
	return result.stdout.includes(`"${pid}"`) && result.stdout.toLowerCase().includes('obs64.exe');
}

function start() {
	if (isRunning(readPid())) {
		console.log('Déjà lancée.');
		return;
	}
	// SANDBOX_VISIBLE=1 : fenêtre visible, pour que taskkill passe par la fermeture normale d'OBS.
	const visible = process.env.SANDBOX_VISIBLE === '1';
	const child = spawn(
		join(binDir, 'obs64.exe'),
		[
			'--portable',
			'--multi',
			...(visible ? [] : ['--minimize-to-tray']),
			'--disable-updater',
			'--disable-missing-files-check',
			'--disable-shutdown-check',
		],
		{ cwd: binDir, detached: true, stdio: 'ignore' },
	);
	child.unref();
	writeFileSync(pidFile, String(child.pid));
	console.log(`Copie de test lancée (PID ${child.pid}, port ${SANDBOX_PORT}).`);
}

async function stop() {
	const pid = readPid();
	if (!isRunning(pid)) {
		console.log('Pas de copie de test en cours.');
		rmSync(pidFile, { force: true });
		return;
	}
	// On cible uniquement ce PID : l'OBS réel de l'utilisateur peut tourner en parallèle.
	spawnSync('taskkill', ['/PID', String(pid)]);
	for (let i = 0; i < 40 && isRunning(pid); i++) await new Promise((r) => setTimeout(r, 250));
	if (isRunning(pid)) {
		console.log('Fermeture propre impossible : arrêt forcé.');
		spawnSync('taskkill', ['/PID', String(pid), '/F']);
	} else {
		console.log('Copie de test fermée proprement.');
	}
	rmSync(pidFile, { force: true });
}

const command = process.argv[2];
if (command === 'setup') setup();
else if (command === 'plugin') installPlugin();
else if (command === 'start') start();
else if (command === 'stop') await stop();
else if (command === 'status') console.log(isRunning(readPid()) ? `En cours (PID ${readPid()})` : 'Arrêtée');
else {
	console.error('Commande attendue : setup, plugin, start, stop ou status.');
	process.exit(1);
}
