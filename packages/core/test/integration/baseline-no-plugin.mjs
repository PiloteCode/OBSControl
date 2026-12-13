// Mesure de référence : même scénario de fermeture, mais SANS le plugin dans la copie de test.
// Sert à distinguer un défaut du plugin d'un comportement propre à OBS.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, renameSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { OBSWebSocket } from 'obs-websocket-js';

const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) throw new Error('OBSCONTROL_SANDBOX_DIR manquant');
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..', '..', '..');
const script = join(root, 'scripts', 'dev', 'obs-sandbox.mjs');
const config = join(sandbox, 'obs', 'config', 'obs-studio');
const dll = join(sandbox, 'obs', 'obs-plugins', '64bit', 'obs-control.dll');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const sandboxCommand = (command, env = {}) =>
	spawnSync('node', [script, command], { encoding: 'utf8', env: { ...process.env, ...env } }).stdout.trim();

async function connect() {
	const obs = new OBSWebSocket();
	for (let i = 0; i < 80; i++) {
		try {
			await obs.connect('ws://127.0.0.1:4466', 'sandbox-password');
			for (let j = 0; j < 120; j++) {
				try {
					await obs.call('GetSceneList');
					return obs;
				} catch (error) {
					if (error.code !== 207) throw error;
					await sleep(500);
				}
			}
		} catch {
			await sleep(500);
		}
	}
	throw new Error('connexion impossible');
}

async function scenario(label, visible, live) {
	console.log(`\n--- ${label}`);
	const crashDir = join(config, 'crashes');
	const before = existsSync(crashDir) ? readdirSync(crashDir).length : 0;
	sandboxCommand('start', visible ? { SANDBOX_VISIBLE: '1' } : {});
	const obs = await connect();
	let sinkProcess = null;
	if (live) {
		sinkProcess = spawn('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-listen', '1', '-timeout', '60', '-f', 'flv', '-i', 'rtmp://127.0.0.1:19350/app/k', '-c', 'copy', '-f', 'null', '-'], { stdio: 'ignore' });
		await sleep(800);
		await obs.call('StartStream');
		await sleep(5000);
		const { outputActive } = await obs.call('GetStreamStatus');
		console.log(`en direct : ${outputActive}`);
	}
	await obs.disconnect().catch(() => {});
	const stop = sandboxCommand('stop');
	console.log(stop);
	await sleep(1000);
	sinkProcess?.kill();

	const after = existsSync(crashDir) ? readdirSync(crashDir).length : 0;
	const logs = readdirSync(join(config, 'logs')).sort();
	const log = readFileSync(join(config, 'logs', logs.at(-1)), 'utf8');
	const leaks = log.match(/Number of memory leaks: (\d+)/);
	console.log(`plantages : ${after - before} ; fuites : ${leaks ? leaks[1] : 'ligne absente'}`);
}

const disabled = `${dll}.disabled`;
renameSync(dll, disabled);
try {
	await scenario('SANS plugin, fenêtre masquée + taskkill, en plein direct', false, true);
	await scenario('SANS plugin, fermeture normale, en plein direct', true, true);
	await scenario('SANS plugin, fermeture normale, hors direct', true, false);
} finally {
	renameSync(disabled, dll);
}
await scenario('AVEC plugin, fermeture normale, hors direct', true, false);
process.exit(0);
