// Test de bout en bout du plugin sur la copie isolée d'OBS (voir scripts/dev/obs-sandbox.mjs).
// OBS diffuse réellement vers des serveurs RTMP locaux (ffmpeg en écoute) ; on vérifie ensuite les flux reçus.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { OBSWebSocket } from 'obs-websocket-js';

const URL = 'ws://127.0.0.1:4466';
const PASSWORD = 'sandbox-password';
const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) throw new Error('OBSCONTROL_SANDBOX_DIR manquant');
const sinksDir = join(sandbox, 'sinks');
const SECRET_KEY = 'cle-secrete-de-test-1234';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
function check(label, condition, detail = '') {
	console.log(`${condition ? '  ok ' : 'ECHEC'} ${label}${detail ? ` -> ${detail}` : ''}`);
	if (!condition) failures++;
}

const obs = new OBSWebSocket();
async function connectWithRetry() {
	for (let i = 0; i < 60; i++) {
		try {
			const hello = await obs.connect(URL, PASSWORD);
			// OBS accepte la connexion avant d'avoir fini de charger (code 207 « not ready »).
			for (let j = 0; j < 120; j++) {
				try {
					await obs.call('GetSceneList');
					return hello;
				} catch (error) {
					if (error.code !== 207) throw error;
					await sleep(500);
				}
			}
			throw new Error('OBS reste indisponible');
		} catch (error) {
			if (error.message === 'OBS reste indisponible') throw error;
			await sleep(500);
		}
	}
	throw new Error('Connexion impossible à la copie de test');
}

async function vendor(requestType, requestData = {}) {
	const { responseData } = await obs.call('CallVendorRequest', { vendorName: 'obs-control', requestType, requestData });
	if (!responseData.ok) throw new Error(`${requestType}: ${responseData.error}`);
	return responseData;
}

function startSink(port, name) {
	const file = join(sinksDir, `${name}.flv`);
	rmSync(file, { force: true });
	const child = spawn(
		'ffmpeg',
		['-y', '-hide_banner', '-loglevel', 'error', '-listen', '1', '-timeout', '120', '-f', 'flv', '-i', `rtmp://127.0.0.1:${port}/app/k`, '-c', 'copy', '-f', 'flv', file],
		{ stdio: ['ignore', 'ignore', 'pipe'] },
	);
	let stderr = '';
	child.stderr.on('data', (d) => (stderr += d));
	return { child, file, name, stderr: () => stderr };
}

function probe(file) {
	if (!existsSync(file) || statSync(file).size === 0) return null;
	const result = spawnSync(
		'ffprobe',
		['-v', 'error', '-show_entries', 'stream=codec_name,codec_type,width,height:format=duration', '-of', 'json', file],
		{ encoding: 'utf8' },
	);
	return result.status === 0 ? JSON.parse(result.stdout) : null;
}

async function waitFor(label, predicate, timeoutMs = 20000) {
	const start = Date.now();
	let last;
	while (Date.now() - start < timeoutMs) {
		last = await predicate();
		if (last) return last;
		await sleep(300);
	}
	console.log(`  (expiration en attendant : ${label})`);
	return null;
}

mkdirSync(sinksDir, { recursive: true });
const hello = await connectWithRetry();
console.log(`Connecté à obs-websocket ${hello.obsWebSocketVersion}, RPC ${hello.negotiatedRpcVersion}`);

// --- Plugin chargé et API vendor -------------------------------------------
console.log('\n[1] Plugin et introspection');
const version = await vendor('get_version');
check('le plugin répond', version.pluginVersion === '1.0.0', `plugin ${version.pluginVersion}, OBS ${version.obsVersion}`);

const kinds = await vendor('list_source_kinds');
check('types de sources listés', kinds.inputs.some((k) => k.kind === 'color_source_v3'), `${kinds.inputs.length} entrées, ${kinds.filters.length} filtres, ${kinds.transitions.length} transitions`);

const browserProps = await vendor('get_properties', { target: 'source', kind: 'browser_source' });
check('schéma des propriétés (browser_source)', browserProps.properties.some((p) => p.name === 'url' && p.type === 'text'), `${browserProps.properties.length} propriétés`);
check('valeurs par défaut incluses', browserProps.defaults?.width === 800, `width=${browserProps.defaults?.width}`);

const encoders = await vendor('list_encoders');
check('encodeurs listés', encoders.video.some((e) => e.id === 'obs_x264'), encoders.video.map((e) => e.id).join(', '));

const x264 = await vendor('get_properties', { target: 'encoder', kind: 'obs_x264' });
check('schéma d\'un encodeur', x264.properties.some((p) => p.name === 'preset' && p.type === 'list'));

const modules = await vendor('list_modules');
check('modules listés', modules.modules.some((m) => m.file?.startsWith('obs-control')), `${modules.modules.length} modules`);

const log = await vendor('tail_log', { lines: 5 });
check('lecture du journal', log.text.length > 0 && log.file.endsWith('.txt'));

// --- Scène de test et groupes ----------------------------------------------
console.log('\n[2] Scène, groupe, propriétés avancées');
const sceneName = `Test ${Date.now()}`;
await obs.call('CreateScene', { sceneName });
await obs.call('SetCurrentProgramScene', { sceneName });
const { sceneItemId: colorItem } = await obs.call('CreateInput', {
	sceneName,
	inputName: `Couleur ${Date.now()}`,
	inputKind: 'color_source_v3',
	inputSettings: { color: 4278238719, width: 1280, height: 720 },
	sceneItemEnabled: true,
});
const group = await vendor('create_group', { scene: sceneName, name: `Groupe ${Date.now()}`, sceneItemIds: [{ id: colorItem }] });
check('création d\'un groupe', group.sceneItemId > 0, `élément ${group.sceneItemId}`);

const advanced = await vendor('set_item_advanced', {
	scene: sceneName,
	sceneItemId: group.sceneItemId,
	scaleFilter: 'bicubic',
	showTransition: { kind: 'fade_transition', durationMs: 450 },
});
check('filtre de mise à l\'échelle et transition d\'apparition', advanced.scaleFilter === 'bicubic' && advanced.showTransitionDurationMs === 450);

// --- Multistream -----------------------------------------------------------
console.log('\n[3] Multistream');
for (const d of (await vendor('list_destinations')).destinations) await vendor('remove_destination', { id: d.id });

const sinks = { main: startSink(19350, 'main'), shared: startSink(19351, 'shared'), dedicated: startSink(19352, 'dedicated') };
await sleep(800);

const shared = (await vendor('add_destination', { name: 'Twitch (test)', platform: 'twitch', server: 'rtmp://127.0.0.1:19351/app', key: SECRET_KEY, encoderMode: 'shared' })).destination;
check('destination partagée ajoutée, clé non renvoyée', shared.hasKey === true && !JSON.stringify(shared).includes(SECRET_KEY));

const dedicated = (await vendor('add_destination', {
	name: 'YouTube (test)',
	platform: 'youtube',
	server: 'rtmp://127.0.0.1:19352/app',
	key: 'autre-cle',
	encoderMode: 'dedicated',
	videoEncoder: 'obs_x264',
	videoBitrate: 700,
	preset: 'ultrafast',
	audioBitrate: 96,
	width: 640,
	height: 360,
})).destination;
check('destination dédiée ajoutée', dedicated.encoderMode === 'dedicated' && dedicated.width === 640);

const configFile = join(sandbox, 'obs', 'config', 'obs-studio', 'plugin_config', 'obs-control', 'destinations.json');
const configText = readFileSync(configFile, 'utf8');
check('clé chiffrée sur le disque', !configText.includes(SECRET_KEY) && configText.includes('keyProtected'));

await assertRejects('refus d\'un serveur invalide', () => vendor('add_destination', { name: 'Mauvais', server: 'http://x' }));
await assertRejects('refus d\'un nom déjà pris', () => vendor('add_destination', { name: 'Twitch (test)', server: 'rtmp://a/b' }));

async function assertRejects(label, fn) {
	try {
		await fn();
		check(label, false, 'aucune erreur');
	} catch (error) {
		check(label, true, error.message);
	}
}

const events = [];
obs.on('VendorEvent', (e) => {
	if (e.vendorName === 'obs-control') events.push(e);
});

await obs.call('StartStream');
const allLive = await waitFor('les 2 destinations en direct', async () => {
	const { destinations, main } = await vendor('list_destinations');
	return main.active && destinations.every((d) => d.state === 'live') ? { destinations, main } : null;
});
check('stream principal + 2 destinations en direct', !!allLive, allLive ? allLive.destinations.map((d) => `${d.name}=${d.state}`).join(', ') : '');

await sleep(10000);
const stats = await vendor('list_destinations');
await sleep(1500);
const stats2 = await vendor('list_destinations');
for (const d of stats2.destinations) {
	check(`débit mesuré sur ${d.name}`, d.kbps > 0 && d.totalBytes > 0, `${Math.round(d.kbps)} kb/s, ${d.totalBytes} octets, ${d.framesTotal} images, ${d.framesDropped} perdues, ${d.uptimeSec}s`);
}
check('débit du stream principal', stats2.main.kbps > 0, `${Math.round(stats2.main.kbps)} kb/s, serveur ${stats2.main.server}, type ${stats2.main.serviceType}, clé présente=${stats2.main.hasKey}`);
check('la liste ne contient aucune clé', !JSON.stringify(stats).includes(SECRET_KEY) && !JSON.stringify(stats2).includes(SECRET_KEY));

await obs.call('StopStream');
const allOff = await waitFor('arrêt complet', async () => {
	const { destinations, main } = await vendor('list_destinations');
	return !main.active && destinations.every((d) => d.state === 'offline') ? true : null;
}, 25000);
check('tout s\'arrête avec le stream principal', !!allOff);
check('événements vendor reçus', events.some((e) => e.eventType === 'destination_state_changed' && e.eventData.state === 'live'), `${events.length} événements`);

await sleep(1500);
for (const sink of Object.values(sinks)) sink.child.kill();
await sleep(800);

console.log('\n[4] Vérification des flux reçus par les faux serveurs');
for (const [name, sink] of Object.entries(sinks)) {
	const info = probe(sink.file);
	const video = info?.streams.find((s) => s.codec_type === 'video');
	const audio = info?.streams.find((s) => s.codec_type === 'audio');
	check(`${name} : vidéo H.264 + audio AAC`, video?.codec_name === 'h264' && audio?.codec_name === 'aac', info ? `${video?.width}x${video?.height}, ${Number(info.format.duration).toFixed(1)} s` : `aucun fichier ; ffmpeg: ${sink.stderr().slice(0, 200)}`);
	if (name === 'dedicated') check('dédiée : résolution réduite appliquée', video?.width === 640 && video?.height === 360);
	if (name === 'shared') check('partagée : même image que le principal', video?.width === 1280 && video?.height === 720);
}

// --- Échec isolé -----------------------------------------------------------
console.log('\n[5] Une destination en panne ne doit pas toucher les autres');
const sinkMain2 = startSink(19350, 'main2');
const sinkShared2 = startSink(19351, 'shared2');
await sleep(800);
await vendor('remove_destination', { id: dedicated.id });
const broken = (await vendor('add_destination', { name: 'Serveur mort', platform: 'custom', server: 'rtmp://127.0.0.1:19399/app', key: 'x', encoderMode: 'shared' })).destination;

await obs.call('StartStream');
const brokenState = await waitFor('destination en panne détectée', async () => {
	const { destinations } = await vendor('list_destinations');
	const b = destinations.find((d) => d.id === broken.id);
	const s = destinations.find((d) => d.id === shared.id);
	return b?.state === 'error' && s?.state === 'live' ? { b, s } : null;
}, 30000);
check('erreur remontée sur la destination morte, l\'autre reste en direct', !!brokenState, brokenState?.b.lastError);

// Arrêt manuel d'une seule destination, stream principal maintenu.
await vendor('stop_destination', { id: shared.id });
const stoppedOne = await waitFor('arrêt d\'une seule destination', async () => {
	const { destinations, main } = await vendor('list_destinations');
	return main.active && destinations.find((d) => d.id === shared.id)?.state === 'offline' ? true : null;
});
check('arrêt individuel sans couper le principal', !!stoppedOne);

await vendor('stop_all');
await waitFor('stop_all', async () => !(await vendor('list_destinations')).main.active);
sinkMain2.child.kill();
sinkShared2.child.kill();

await vendor('remove_destination', { id: broken.id });

// --- Clé manquante ---------------------------------------------------------
console.log('\n[6] Clé manquante');
const noKey = (await vendor('add_destination', { name: 'Sans clé', platform: 'youtube', server: 'rtmp://127.0.0.1:19353/app', encoderMode: 'dedicated', videoEncoder: 'obs_x264', videoBitrate: 500 })).destination;
await assertRejects('démarrage refusé sans clé', () => vendor('start_destination', { id: noKey.id }));
await vendor('remove_destination', { id: noKey.id });

await obs.disconnect();
console.log(`\n${failures === 0 ? 'TOUT EST OK' : `${failures} ÉCHEC(S)`}`);
process.exit(failures === 0 ? 0 : 1);
