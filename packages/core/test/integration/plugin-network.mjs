// Pannes réseau réelles sur la copie isolée d'OBS : coupure en plein direct, reprise, serveur injoignable.
import { spawn, spawnSync } from 'node:child_process';
import { rmSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { OBSWebSocket } from 'obs-websocket-js/json';

const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) throw new Error('OBSCONTROL_SANDBOX_DIR manquant');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
function check(label, condition, detail = '') {
	console.log(`${condition ? '  ok ' : 'ECHEC'} ${label}${detail ? ` -> ${detail}` : ''}`);
	if (!condition) failures++;
}

const obs = new OBSWebSocket();
for (let i = 0; ; i++) {
	try {
		await obs.connect('ws://127.0.0.1:4466', 'sandbox-password');
		await obs.call('GetSceneList');
		break;
	} catch (error) {
		if (i > 80) throw error;
		await sleep(500);
	}
}
const vendor = async (requestType, requestData = {}) => {
	const { responseData } = await obs.call('CallVendorRequest', { vendorName: 'obs-control', requestType, requestData });
	if (!responseData.ok) throw new Error(responseData.error);
	return responseData;
};
const sink = (port, file) =>
	spawn('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-listen', '1', '-timeout', '90', '-f', 'flv', '-i', `rtmp://127.0.0.1:${port}/app/k`, '-c', 'copy', '-f', 'flv', join(sandbox, 'sinks', file)], { stdio: 'ignore' });
// ffmpeg peut passer par un raccourci (Chocolatey) : il faut tuer tout l'arbre pour couper vraiment la connexion.
const killTree = (child) => spawnSync('taskkill', ['/PID', String(child.pid), '/T', '/F']);
async function waitState(id, wanted, timeoutMs = 30_000) {
	const start = Date.now();
	while (Date.now() - start < timeoutMs) {
		const { destinations } = await vendor('list_destinations');
		const d = destinations.find((entry) => entry.id === id);
		if (wanted.includes(d?.state)) return { d, elapsedMs: Date.now() - start };
		await sleep(150);
	}
	return null;
}

for (const d of (await vendor('list_destinations')).destinations) await vendor('remove_destination', { id: d.id });
for (const file of ['net-main.flv', 'net-dest-1.flv', 'net-dest-2.flv', 'net-main2.flv']) rmSync(join(sandbox, 'sinks', file), { force: true });

console.log('[1] Coupure du serveur en plein direct, puis retour');
const mainSink = sink(19350, 'net-main.flv');
let destSink = sink(19351, 'net-dest-1.flv');
await sleep(700);
const flaky = (await vendor('add_destination', { name: 'Instable', platform: 'youtube', server: 'rtmp://127.0.0.1:19351/app', key: 'k', encoderMode: 'shared' })).destination;
await vendor('start_all');
check('en direct', !!(await waitState(flaky.id, ['live'])));
await sleep(3000);

killTree(destSink);
const lost = await waitState(flaky.id, ['reconnecting', 'error'], 20_000);
check('coupure détectée, reconnexion en cours', lost?.d.state === 'reconnecting', lost ? `état ${lost.d.state} après ${lost.elapsedMs} ms` : 'aucun changement');

const status = await obs.call('GetStreamStatus');
check('le stream principal continue pendant ce temps', status.outputActive && !status.outputReconnecting);

destSink = sink(19351, 'net-dest-2.flv');
const back = await waitState(flaky.id, ['live'], 40_000);
check('la destination reprend toute seule', !!back, back ? `de nouveau en direct après ${Math.round(back.elapsedMs / 1000)} s` : 'pas de reprise');
// Après une reconnexion, l'envoi repart sur une image clé : jusqu'à 8,3 s ici (intervalle automatique
// de la copie de test), 2 s avec les réglages exigés par Twitch et YouTube.
const flowStart = Date.now();
let kbpsAfter = 0;
while (kbpsAfter === 0 && Date.now() - flowStart < 15_000) {
	await sleep(1100);
	kbpsAfter = (await vendor('list_destinations')).destinations[0].kbps;
}
check('le flux circule de nouveau', kbpsAfter > 0, `${Math.round(kbpsAfter)} kb/s, ${Math.round((Date.now() - flowStart) / 1000)} s après la reprise`);
await sleep(1500);

await vendor('stop_all');
await waitState(flaky.id, ['offline']);
await sleep(800);
killTree(mainSink);
killTree(destSink);
await sleep(300);
const secondFile = join(sandbox, 'sinks', 'net-dest-2.flv');
const received = statSync(secondFile).size;
check('le serveur a réellement reçu des données après la reprise', received > 100_000, `${Math.round(received / 1024)} Ko`);
const probe = spawnSync('ffprobe', ['-v', 'error', '-show_entries', 'stream=codec_name', '-of', 'csv=p=0', secondFile], { encoding: 'utf8' });
check('le flux repris est lisible', probe.stdout.includes('h264'), probe.stdout.replace(/\s+/g, ' ').trim());
await vendor('remove_destination', { id: flaky.id });

console.log('\n[2] Arrêt alors qu\'une destination cherche encore à joindre un serveur injoignable');
await sleep(1000);
const mainSink2 = sink(19350, 'net-main2.flv');
await sleep(700);
// Adresse non routable : la connexion reste en attente au lieu d'échouer vite.
const blackhole = (await vendor('add_destination', { name: 'Trou noir', platform: 'custom', server: 'rtmp://10.255.255.1/app', key: 'k', encoderMode: 'shared' })).destination;
await obs.call('StartStream');
check('tentative de connexion en cours', !!(await waitState(blackhole.id, ['starting'], 15_000)));
await sleep(500);

const stopAt = Date.now();
await obs.call('StopStream');

// Une requête traitée par le thread de l'interface d'OBS : elle traîne si l'interface est gelée.
const latencies = [];
while (Date.now() - stopAt < 4000) {
	const before = Date.now();
	await obs.call('GetStudioModeEnabled');
	await obs.call('GetCurrentProgramScene');
	latencies.push(Date.now() - before);
	await sleep(100);
}
const worst = Math.max(...latencies);
check("l'interface d'OBS ne gèle pas pendant l'arrêt", worst < 1000, `pire latence ${worst} ms sur ${latencies.length} mesures`);

const mainStopped = !(await obs.call('GetStreamStatus')).outputActive;
check('le stream principal est bien arrêté', mainStopped);
killTree(mainSink2);

const ended = await waitState(blackhole.id, ['offline', 'error'], 60_000);
check('la destination finit par se terminer', !!ended, ended ? `${ended.d.state}, encore ${Math.round(ended.elapsedMs / 1000)} s après` : 'toujours en attente');
await vendor('remove_destination', { id: blackhole.id });

await obs.disconnect();
console.log(`\n${failures === 0 ? 'TOUT EST OK' : `${failures} ÉCHEC(S)`}`);
process.exit(failures === 0 ? 0 : 1);
