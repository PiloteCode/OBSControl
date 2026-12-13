// Vérifie la persistance après redémarrage et la fermeture d'OBS en plein direct.
// À lancer pendant que la copie de test tourne ; pilote elle-même arrêt et redémarrage.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { OBSWebSocket } from 'obs-websocket-js';

const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) throw new Error('OBSCONTROL_SANDBOX_DIR manquant');
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..', '..', '..');
const script = join(root, 'scripts', 'dev', 'obs-sandbox.mjs');
const config = join(sandbox, 'obs', 'config', 'obs-studio');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
function check(label, condition, detail = '') {
	console.log(`${condition ? '  ok ' : 'ECHEC'} ${label}${detail ? ` -> ${detail}` : ''}`);
	if (!condition) failures++;
}
const sandboxCommand = (command) => spawnSync('node', [script, command], { encoding: 'utf8', env: process.env }).stdout.trim();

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
const vendorOf = (obs) => async (requestType, requestData = {}) => {
	const { responseData } = await obs.call('CallVendorRequest', { vendorName: 'obs-control', requestType, requestData });
	if (!responseData.ok) throw new Error(`${requestType}: ${responseData.error}`);
	return responseData;
};
const sink = (port, file) =>
	spawn('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-listen', '1', '-timeout', '90', '-f', 'flv', '-i', `rtmp://127.0.0.1:${port}/app/k`, '-c', 'copy', '-f', 'flv', join(sandbox, 'sinks', file)], { stdio: 'ignore' });

let obs = await connect();
let vendor = vendorOf(obs);

const defaults = await vendor('get_properties', { target: 'source', kind: 'browser_source' });
check('valeurs par défaut transmises', defaults.defaults?.width === 800, `width=${defaults.defaults?.width}`);

for (const d of (await vendor('list_destinations')).destinations) await vendor('remove_destination', { id: d.id });
await vendor('add_destination', { name: 'Persistante', platform: 'youtube', server: 'rtmp://127.0.0.1:19361/app', key: 'cle-persistante', encoderMode: 'shared' });
await obs.disconnect();

console.log('\n[1] Redémarrage d\'OBS');
console.log('   ', sandboxCommand('stop'));
await sleep(1000);
console.log('   ', sandboxCommand('start'));
obs = await connect();
vendor = vendorOf(obs);

const reloaded = await vendor('list_destinations');
const destination = reloaded.destinations.find((d) => d.name === 'Persistante');
check('destination retrouvée après redémarrage', destination?.hasKey === true && destination?.encoderMode === 'shared');

console.log('\n[2] La clé déchiffrée fonctionne et le démarrage automatique suit le stream principal');
const mainSink = sink(19350, 'restart-main.flv');
const destSink = sink(19361, 'restart-dest.flv');
await sleep(800);
await vendor('start_all');
let live = null;
for (let i = 0; i < 60 && !live; i++) {
	const { destinations, main } = await vendor('list_destinations');
	if (main.active && destinations[0]?.state === 'live') live = destinations[0];
	else await sleep(300);
}
check('start_all démarre le principal puis la destination', !!live, live?.state);

// Ferme OBS en plein direct puis vérifie qu'il n'a pas planté. Couvre les deux voies de fermeture.
async function closeWhileLiveAndVerify(label, sinks, abrupt = false) {
	console.log(`\n[3] Fermeture en plein direct : ${label}`);
	await sleep(4000);
	const crashDir = join(config, 'crashes');
	const crashesBefore = existsSync(crashDir) ? readdirSync(crashDir).length : 0;
	await obs.disconnect().catch(() => {});
	const stopMessage = sandboxCommand('stop');
	console.log('   ', stopMessage);
	await sleep(1500);
	for (const s of sinks) s.kill();

	const crashesAfter = existsSync(crashDir) ? readdirSync(crashDir).sort() : [];
	const newCrashes = crashesAfter.length - crashesBefore;
	if (abrupt) {
		// Sans le plugin, OBS plante déjà sur cette voie (voir baseline-no-plugin.mjs) : on vérifie seulement que le plugin n'y est pour rien.
		const report = newCrashes > 0 ? readFileSync(join(crashDir, crashesAfter.at(-1)), 'utf8') : '';
		const crashed = report.split('Thread ').find((block) => block.includes('(Crashed)')) ?? '';
		check("le plugin n'apparaît pas dans un éventuel plantage", !crashed.includes('obs-control'), newCrashes ? "plantage propre à OBS, sans trame du plugin" : 'aucun plantage');
	} else {
		check('aucun rapport de plantage', newCrashes === 0, `${newCrashes} nouveau(x)`);
		check('OBS se ferme sans arrêt forcé', stopMessage.includes('proprement'));
	}

	const logs = readdirSync(join(config, 'logs')).sort();
	const lastLog = readFileSync(join(config, 'logs', logs.at(-1)), 'utf8');
	check('plugin déchargé proprement', lastLog.includes('[obs-control] plugin déchargé'));
	const leaks = lastLog.match(/Number of memory leaks: (\d+)/);
	// Le total dépend des autres plugins installés : à comparer à baseline-no-plugin.mjs, qui donne le même chiffre sans ce plugin.
	if (!abrupt) check("OBS va au bout de sa fermeture", !!leaks, leaks ? `${leaks[1]} fuite(s) signalée(s)` : 'ligne absente');
	check('aucune clé dans le journal', !lastLog.includes('cle-persistante') && !lastLog.includes('cle-secrete-de-test'));
	return lastLog;
}

await closeWhileLiveAndVerify('fenêtre masquée (taskkill, fin de session)', [mainSink, destSink], true);

// Deuxième voie : fenêtre visible, qui passe par OBS_FRONTEND_EVENT_EXIT.
process.env.SANDBOX_VISIBLE = '1';
sandboxCommand('start');
obs = await connect();
vendor = vendorOf(obs);
const mainSink2 = sink(19350, 'restart-main2.flv');
const destSink2 = sink(19361, 'restart-dest2.flv');
await sleep(800);
await vendor('start_all');
live = null;
for (let i = 0; i < 60 && !live; i++) {
	const { destinations, main } = await vendor('list_destinations');
	if (main.active && destinations[0]?.state === 'live') live = destinations[0];
	else await sleep(300);
}
check('de nouveau en direct', !!live);
const visibleLog = await closeWhileLiveAndVerify('fermeture normale de la fenêtre', [mainSink2, destSink2]);
check('la fermeture normale passe bien par la voie EXIT', visibleLog.includes('Shutting down'), visibleLog.includes('Shutting down') ? '' : 'ligne « Shutting down » absente');
console.log(`\n${failures === 0 ? 'TOUT EST OK' : `${failures} ÉCHEC(S)`}`);
process.exit(failures === 0 ? 0 : 1);
