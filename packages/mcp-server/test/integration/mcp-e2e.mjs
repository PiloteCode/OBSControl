// Test de bout en bout du serveur MCP : vrai client MCP sur stdio, face à la copie isolée d'OBS.
import { spawn, spawnSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { OBSWebSocket } from 'obs-websocket-js/json';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..', '..', '..', '..');
const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) throw new Error('OBSCONTROL_SANDBOX_DIR manquant');

const env = {
	...process.env,
	OBS_WS_URL: 'ws://127.0.0.1:4466',
	OBS_WS_PASSWORD: 'sandbox-password',
	OBSCONTROL_DATA_DIR: join(sandbox, 'appdata-vide'),
};

let failures = 0;
function check(label, condition, detail = '') {
	console.log(`${condition ? '  ok ' : 'ECHEC'} ${label}${detail ? ` -> ${String(detail).slice(0, 170)}` : ''}`);
	if (!condition) failures++;
}

const transport = new StdioClientTransport({
	command: 'node',
	args: [join(root, 'packages', 'mcp-server', 'dist', 'obscontrol-mcp.cjs')],
	env,
	stderr: 'ignore',
});
const client = new Client({ name: 'test', version: '1.0.0' });
await client.connect(transport);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const text = (result) => result.content.filter((c) => c.type === 'text').map((c) => c.text).join('\n');
const json = (result) => JSON.parse(text(result));
async function tool(name, args = {}) {
	return client.callTool({ name, arguments: args });
}

// OBS met plusieurs secondes à démarrer : on attend qu'il réponde.
for (let i = 0; i < 80; i++) {
	const probe = await client.callTool({ name: 'obs_scenes', arguments: {} });
	if (!probe.isError) break;
	await sleep(500);
}

console.log('[1] Découverte');
const { tools } = await client.listTools();
check('outils publiés', tools.length > 50, `${tools.length} outils`);
check('schéma JSON présent', tools.find((t) => t.name === 'obs_input_create')?.inputSchema?.properties?.kind !== undefined);
const annotation = (name) => tools.find((t) => t.name === name)?.annotations;
check('lecture signalée comme telle', annotation('obs_status')?.readOnlyHint === true);
check('lancer le direct signalé comme sensible', annotation('obs_stream_start')?.destructiveHint === true);
check('consignes du serveur transmises', client.getInstructions()?.includes('obs_screenshot'));
const { prompts } = await client.listPrompts();
check('prompts publiés', prompts.some((p) => p.name === 'go_live'), prompts.map((p) => p.name).join(', '));
const prompt = await client.getPrompt({ name: 'go_live', arguments: { title: 'Paladium ce soir' } });
check('prompt rendu avec son argument', prompt.messages[0].content.text.includes('Paladium ce soir'));

console.log('\n[2] Lecture');
const status = json(await tool('obs_status'));
check('obs_status', status.version?.obs === '31.1.0' && typeof status.currentScene === 'string', `scène « ${status.currentScene} », ${status.video?.baseWidth}x${status.video?.baseHeight}`);
check('obs_status inclut le multistream', Array.isArray(status.multistream?.destinations));

const doc = text(await tool('obs_protocol_search', { query: 'blend mode' }));
check('documentation du protocole', doc.includes('SetSceneItemBlendMode') && doc.includes('sceneItemBlendMode'));
const kinds = json(await tool('obs_capabilities', { what: 'source_kinds' }));
check('types de sources', kinds.inputs.length > 5);
const textProps = json(await tool('obs_describe_properties', { kind: 'text_gdiplus_v3' }));
check('schéma des propriétés', textProps.properties.some((p) => p.name === 'text'), `${textProps.properties.length} propriétés`);
const logs = text(await tool('obs_logs', { lines: 20, filter: 'obs-control' }));
check('journaux filtrés', logs.includes('obs-control'));

console.log('\n[3] Construire une scène');
const scene = `MCP ${Date.now()}`;
await tool('obs_scene_create', { scene });
await tool('obs_scene_switch', { scene });
await tool('obs_input_create', {
	scene,
	name: `Fond ${scene}`,
	kind: 'color_source_v3',
	settings: { color: 0xff5a2b1a, width: 1280, height: 720 },
});
await tool('obs_input_create', {
	scene,
	name: `Carré ${scene}`,
	kind: 'color_source_v3',
	settings: { color: 0xff00c8ff, width: 400, height: 400 },
});
const moved = json(await tool('obs_item_update', { scene, item: `Carré ${scene}`, place: { anchor: 'bottom_right', widthPct: 25, margin: 40 } }));
const t = moved.transform;
// 25 % de 1280 = 320 px de côté, marge de 40 : position attendue (920, 360).
check('placement simple calculé', Math.round(t.positionX) === 920 && Math.round(t.positionY) === 360 && Math.round(t.width) === 320, `x=${t.positionX} y=${t.positionY} w=${t.width}`);

await tool('obs_input_create', { scene, name: `Titre ${scene}`, kind: 'text_gdiplus_v3', settings: { text: 'Bonjour', font: { face: 'Arial', size: 72, style: 'Regular', flags: 0 } } });
await tool('obs_text_set', { name: `Titre ${scene}`, text: 'OBSControl' });
const textSettings = json(await tool('obs_input_get', { name: `Titre ${scene}` }));
check('texte modifié', textSettings.inputSettings.text === 'OBSControl');

const added = await tool('obs_filter_add', { source: `Carré ${scene}`, name: 'Teinte', kind: 'color_filter_v2', settings: { saturation: -1 } });
check('filtre ajouté', !added.isError, text(added));
const filters = json(await tool('obs_filters', { source: `Carré ${scene}` }));
check('filtre listé', filters.filters.some((f) => f.filterName === 'Teinte'));
await tool('obs_filter_update', { source: `Carré ${scene}`, name: 'Teinte', enabled: false });

const group = json(await tool('obs_group', { action: 'create', scene, name: `Groupe ${scene}`, items: [`Titre ${scene}`] }));
check('groupe créé avec un élément', group.sceneItemId > 0);
const advanced = json(await tool('obs_item_advanced', { scene, item: `Carré ${scene}`, scaleFilter: 'lanczos', showTransition: { kind: 'fade_transition', durationMs: 300 } }));
check('réglages avancés', advanced.scaleFilter === 'lanczos' && advanced.showTransitionDurationMs === 300);

const shot = await tool('obs_screenshot', { width: 640 });
const image = shot.content.find((c) => c.type === 'image');
check('capture renvoyée en image', image?.mimeType === 'image/jpeg' && image.data.length > 1000, `${Math.round((image?.data.length ?? 0) / 1024)} Ko en base64`);
if (image) writeFileSync(join(sandbox, 'mcp-screenshot.jpg'), Buffer.from(image.data, 'base64'));
const scenes = json(await tool('obs_scenes', { includeItems: true }));
check('liste avec contenu', scenes.scenes.find((s) => s.name === scene)?.items.length >= 2);

console.log('\n[4] Audio');
const inputName = `Média ${scene}`;
await tool('obs_input_create', { scene, name: inputName, kind: 'ffmpeg_source', settings: {} });
await tool('obs_audio_set', { input: inputName, volumeDb: -12, muted: true, tracks: { 1: true, 2: false } });
const mixer = json(await tool('obs_audio_mixer'));
const entry = mixer.find((m) => m.name === inputName);
check('volume et sourdine appliqués', Math.round(entry?.volumeDb) === -12 && entry?.muted === true, JSON.stringify(entry));
const levels = json(await tool('obs_audio_levels', { durationMs: 500 }));
check('mesure des niveaux', Array.isArray(levels), `${levels.length} sources mesurées`);

console.log('\n[5] Secrets');
const direct = new OBSWebSocket();
await direct.connect(env.OBS_WS_URL, env.OBS_WS_PASSWORD);
const realKey = 'cle-de-test-principale-98765';
await direct.call('SetStreamServiceSettings', {
	streamServiceType: 'rtmp_custom',
	streamServiceSettings: { server: 'rtmp://127.0.0.1:19350/live', key: realKey, use_auth: false, bwtest: false },
});

const serviceText = text(await tool('obs_stream_service'));
check('clé masquée dans obs_stream_service', !serviceText.includes(realKey) && serviceText.includes('••••'));
const rawText = text(await tool('obs_request', { requestType: 'GetStreamServiceSettings' }));
check('clé masquée dans obs_request', !rawText.includes(realKey));
const statusText = text(await tool('obs_status'));
check('clé absente de obs_status', !statusText.includes(realKey));

const service = JSON.parse(rawText);
service.streamServiceSettings.server = 'rtmp://127.0.0.1:19350/autre';
const writeBack = await tool('obs_request', { requestType: 'SetStreamServiceSettings', requestData: service });
check('réécriture avec valeur masquée acceptée', !writeBack.isError, text(writeBack));
const after = await direct.call('GetStreamServiceSettings');
check('la vraie clé survit à la réécriture masquée', after.streamServiceSettings.key === realKey);
check('le reste de la modification est appliqué', after.streamServiceSettings.server === 'rtmp://127.0.0.1:19350/autre');

const badMask = await tool('obs_request', { requestType: 'SetInputSettings', requestData: { inputName: `Titre ${scene}`, inputSettings: { text: '••••••••' } } });
check('valeur masquée refusée ailleurs', badMask.isError === true, text(badMask));
await direct.disconnect();

console.log('\n[6] Multistream');
for (const d of json(await tool('multistream_status')).destinations) await tool('multistream_destination_remove', { destination: d.id });
const addResult = json(await tool('multistream_destination_add', { name: 'YouTube', platform: 'youtube' }));
check('destination ajoutée avec le bon serveur', addResult.destination.server.startsWith('rtmps://a.rtmps.youtube.com'), addResult.destination.server);
check('sans clé tant que non saisie', addResult.destination.hasKey === false);
const noKeyParam = tools.find((t) => t.name === 'multistream_destination_add').inputSchema.properties.key;
check("l'outil n'accepte pas de clé de stream", noKeyParam === undefined);
const updated = json(await tool('multistream_destination_update', { destination: 'youtube', encoderMode: 'dedicated', videoBitrate: 9000 }));
check('modification par le nom, sans tenir compte de la casse', updated.destination.videoBitrate === 9000);
const missing = await tool('multistream_toggle', { destination: 'Inconnue', action: 'start' });
check('erreur lisible sur destination inconnue', missing.isError === true && text(missing).includes('YouTube'), text(missing));
const noKey = await tool('multistream_toggle', { destination: 'YouTube', action: 'start' });
check('démarrage sans clé : message utile', noKey.isError === true && text(noKey).includes('application OBSControl'), text(noKey));
await tool('multistream_destination_remove', { destination: 'YouTube' });

console.log('\n[7] Direct réel lancé par les outils MCP');
const sinks = [19350, 19351].map((port, index) =>
	spawn('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-listen', '1', '-timeout', '60', '-f', 'flv', '-i', `rtmp://127.0.0.1:${port}/app/k`, '-c', 'copy', '-f', 'flv', join(sandbox, 'sinks', `mcp-${index}.flv`)], { stdio: 'ignore' }),
);
await sleep(800);

// La clé passe par l'application, jamais par Claude : ici, on simule ce chemin par un appel direct.
const direct2 = new OBSWebSocket();
await direct2.connect(env.OBS_WS_URL, env.OBS_WS_PASSWORD);
const added2 = await direct2.call('CallVendorRequest', {
	vendorName: 'obs-control',
	requestType: 'add_destination',
	requestData: { name: 'YouTube MCP', platform: 'youtube', server: 'rtmp://127.0.0.1:19351/app', key: 'cle-mcp', encoderMode: 'shared' },
});
await direct2.disconnect();
check('destination avec clé prête', added2.responseData.ok === true);

const started = await tool('obs_stream_start');
check('obs_stream_start', !started.isError, text(started));
let liveStatus = null;
for (let i = 0; i < 60 && !liveStatus; i++) {
	const current = json(await tool('multistream_status'));
	if (current.main.active && current.destinations[0]?.state === 'live') liveStatus = current;
	else await sleep(300);
}
check('principal et destination en direct', !!liveStatus);

await sleep(3000);
const statusLive = json(await tool('multistream_status'));
check('débit visible', statusLive.destinations[0].kbps > 0, `${Math.round(statusLive.destinations[0].kbps)} kb/s`);

const cut = await tool('multistream_toggle', { destination: 'YouTube MCP', action: 'stop' });
check('coupure individuelle', !cut.isError);
let cutDone = false;
for (let i = 0; i < 40 && !cutDone; i++) {
	const current = json(await tool('multistream_status'));
	cutDone = current.main.active && current.destinations[0].state === 'offline';
	if (!cutDone) await sleep(300);
}
check('la destination est coupée, le principal continue', cutDone);

const stopped = await tool('obs_stream_stop');
check('obs_stream_stop', !stopped.isError, text(stopped));
let allStopped = false;
for (let i = 0; i < 60 && !allStopped; i++) {
	allStopped = !json(await tool('multistream_status')).main.active;
	if (!allStopped) await sleep(300);
}
check('direct arrêté', allStopped);
for (const sink of sinks) sink.kill();
await tool('multistream_destination_remove', { destination: 'YouTube MCP' });

const invalidArgs = await tool('obs_scene_switch', {});
check('arguments invalides : erreur exploitable', invalidArgs.isError === true, text(invalidArgs));
const unknownScene = await tool('obs_scene_switch', { scene: 'Scène inexistante' });
check('scène inconnue : erreur exploitable', unknownScene.isError === true, text(unknownScene));

console.log('\n[8] Fonctions de l\'application, application fermée');
const appDown = await tool('twitch_channel_get');
check("message clair si l'application est fermée", appDown.isError === true && text(appDown).includes('OBSControl'), text(appDown));

console.log('\n[9] Fin de la session');
await tool('obs_scene_remove', { scene });
await client.close();

const stillRunning = spawnSync('node', [join(root, 'scripts', 'dev', 'obs-sandbox.mjs'), 'status'], { encoding: 'utf8', env: process.env }).stdout.trim();
console.log(`    copie de test : ${stillRunning}`);

console.log(`\n${failures === 0 ? 'TOUT EST OK' : `${failures} ÉCHEC(S)`}`);
process.exit(failures === 0 ? 0 : 1);
