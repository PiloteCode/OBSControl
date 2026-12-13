#!/usr/bin/env node
// Pilote l'application construite et photographie chaque page, face à la copie isolée d'OBS.
// Toutes les données de l'application vont dans le dossier de test : la vraie configuration n'est jamais touchée.
//
//   OBSCONTROL_SANDBOX_DIR=<dossier> node scripts/dev/drive-app.mjs [tour|splash|reduced-motion|no-obs|stars|reopen|sound|trim|chat|overlay|repair|packaged]
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { _electron as electron } from 'playwright-core';
import { startFakeAnthropic } from './fake-anthropic.mjs';
import { startFakeTwitch } from './fake-twitch.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const desktop = join(root, 'apps', 'desktop');
const sandbox = process.env.OBSCONTROL_SANDBOX_DIR;
if (!sandbox) throw new Error('OBSCONTROL_SANDBOX_DIR manquant');

const shots = join(sandbox, 'shots');
mkdirSync(shots, { recursive: true });
mkdirSync(join(sandbox, 'sinks'), { recursive: true });
const dataDir = join(sandbox, 'app-data');
const scenario = process.argv[2] ?? 'tour';
// « reopen » reprend les données du scénario précédent, pour vérifier ce qui survit à un redémarrage.
if (process.env.KEEP_APP_DATA !== '1' && scenario !== 'reopen') rmSync(dataDir, { recursive: true, force: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
function check(label, condition, detail = '') {
	console.log(`${condition ? '  ok ' : 'ECHEC'} ${label}${detail ? ` -> ${String(detail).slice(0, 200)}` : ''}`);
	if (!condition) failures++;
}

if (scenario === 'repair') {
	const obs = await obsDirect();
	await cleanOverlays(obs);
	const { currentProgramSceneName } = await obs.call('GetCurrentProgramScene');
	await obs.call('CreateInput', { sceneName: currentProgramSceneName, inputName: 'OBSControl - Alertes', inputKind: 'browser_source', inputSettings: { url: 'http://127.0.0.1:1/overlay/alerts', width: 1280, height: 720 } });
	await obs.call('CreateInput', { sceneName: currentProgramSceneName, inputName: 'Source de quelqu\'un d\'autre', inputKind: 'browser_source', inputSettings: { url: 'http://127.0.0.1:1/overlay/alerts', width: 300, height: 300 } });
	await obs.disconnect();
}

const fake = ['stars', 'reopen', 'sound'].includes(scenario) ? await startFakeTwitch() : null;
const fakeClaude = scenario === 'chat' ? await startFakeAnthropic() : null;
const launchedAt = Date.now();

// OBSCONTROL_APP_EXE : teste l'application empaquetée plutôt que la version de développement.
const packagedExe = process.env.OBSCONTROL_APP_EXE;
const app = await electron.launch({
	executablePath: packagedExe ?? join(desktop, 'node_modules', 'electron', 'dist', 'electron.exe'),
	args: packagedExe ? [] : [desktop],
	cwd: packagedExe ? dirname(packagedExe) : desktop,
	env: {
		...process.env,
		OBSCONTROL_E2E: '1',
		OBSCONTROL_DATA_DIR: dataDir,
		OBSCONTROL_OBS_CONFIG_DIR: join(sandbox, 'obs', 'config', 'obs-studio'),
		OBS_WS_URL: ['no-obs', 'trim'].includes(scenario) ? 'ws://127.0.0.1:4499' : 'ws://127.0.0.1:4466',
		OBS_WS_PASSWORD: 'sandbox-password',
		...(fake ? { OBSCONTROL_E2E_TWITCH: fake.httpUrl, OBSCONTROL_E2E_EVENTSUB: fake.wsUrl, OBSCONTROL_E2E_PRESENCE_MS: '500' } : {}),
		...(fakeClaude ? { ANTHROPIC_BASE_URL: fakeClaude.url } : {}),
	},
	timeout: 60_000,
});

const consoleErrors = [];
const page = await app.firstWindow();
// Les tests ne doivent jamais faire de bruit sur la vraie machine.
await app.evaluate(({ BrowserWindow }) => {
	for (const window of BrowserWindow.getAllWindows()) window.webContents.setAudioMuted(true);
});
page.on('console', (message) => {
	if (message.type() === 'error' || message.text().includes('GSAP')) consoleErrors.push(message.text());
});
page.on('pageerror', (error) => consoleErrors.push(`pageerror: ${error.message}`));

// Les avatars de test sont dessinés ici : l'application ne demande rien au vrai Twitch.
await page.route('https://static-cdn.jtvnw.net/**', (route) => {
	const login = new URL(route.request().url()).pathname.replace(/\W/g, '').replace(/png$/, '');
	const hue = [...login].reduce((sum, letter) => sum + letter.charCodeAt(0) * 7, 0) % 360;
	return route.fulfill({
		contentType: 'image/svg+xml',
		body: `<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120"><rect width="120" height="120" fill="hsl(${hue},55%,42%)"/><text x="60" y="80" font-family="sans-serif" font-size="58" font-weight="700" fill="#fff" text-anchor="middle">${login.slice(0, 1).toUpperCase()}</text></svg>`,
	});
});

async function shot(name) {
	await page.screenshot({ path: join(shots, `${name}.png`) });
}

const splashGone = () => page.waitForSelector('[data-splash-mark]', { state: 'detached', timeout: 25_000 });
const sidebar = () => page.getByRole('navigation', { name: 'Navigation principale' });
const nav = (label) => sidebar().getByRole('button', { name: label, exact: true }).click();
const rpc = (method, params) => page.evaluate(([m, p]) => window.obscontrol.call(m, p), [method, params]);

function startSink(port, file) {
	return spawn('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-listen', '1', '-timeout', '120', '-f', 'flv', '-i', `rtmp://127.0.0.1:${port}/app/k`, '-c', 'copy', '-f', 'flv', join(sandbox, 'sinks', file)], { stdio: 'ignore' });
}

async function waitObs() {
	await sidebar().getByText('OBS connecté').waitFor({ timeout: 60_000 });
}

async function waitUntil(label, predicate, timeout = 10_000) {
	const start = Date.now();
	while (Date.now() - start < timeout) {
		if (await predicate()) return true;
		await sleep(80);
	}
	check(label, false, 'délai dépassé');
	return false;
}

async function clickTab(name) {
	await page.getByRole('tab', { name, exact: true }).click();
	await sleep(250);
}

function toggle(scope, label) {
	return scope.locator('label', { hasText: label }).getByRole('switch');
}

/** Choisit une option d'une liste déroulante : le menu s'affiche hors de son conteneur. */
async function choose(trigger, option) {
	await trigger.click();
	await page.getByRole('option', { name: option, exact: true }).click();
}

/** Écoute le flux d'événements des overlays, comme le ferait une source navigateur. */
function listenOverlay(base) {
	const events = [];
	const controller = new AbortController();
	void (async () => {
		const response = await fetch(`${base}/overlay/events`, { signal: controller.signal });
		const decoder = new TextDecoder();
		let buffer = '';
		for await (const chunk of response.body) {
			buffer += decoder.decode(chunk, { stream: true });
			let split;
			while ((split = buffer.indexOf('\n\n')) >= 0) {
				const block = buffer.slice(0, split);
				buffer = buffer.slice(split + 2);
				const type = /^event: (.*)$/m.exec(block)?.[1];
				const data = /^data: (.*)$/m.exec(block)?.[1];
				if (type && data) events.push({ type, data: JSON.parse(data) });
			}
		}
	})().catch(() => {});
	return { alerts: () => events.filter((event) => event.type === 'alert').map((event) => event.data), events, stop: () => controller.abort() };
}

async function mcpClient(env = {}) {
	const { Client } = await import(pathToFileURL(join(root, 'packages', 'mcp-server', 'node_modules', '@modelcontextprotocol', 'sdk', 'dist', 'esm', 'client', 'index.js')).href);
	const { StdioClientTransport } = await import(pathToFileURL(join(root, 'packages', 'mcp-server', 'node_modules', '@modelcontextprotocol', 'sdk', 'dist', 'esm', 'client', 'stdio.js')).href);
	const client = new Client({ name: 'test', version: '1.0.0' });
	await client.connect(
		new StdioClientTransport({
			command: 'node',
			args: [join(root, 'packages', 'mcp-server', 'dist', 'obscontrol-mcp.cjs')],
			env: { ...process.env, OBS_WS_URL: 'ws://127.0.0.1:4466', OBS_WS_PASSWORD: 'sandbox-password', OBSCONTROL_DATA_DIR: dataDir, ...env },
			stderr: 'ignore',
		}),
	);
	return client;
}

/** Connexion directe à la copie d'OBS, pour photographier ce qu'elle produit réellement. */
async function obsDirect() {
	const { OBSWebSocket } = await import(pathToFileURL(join(root, 'packages', 'core', 'node_modules', 'obs-websocket-js', 'dist', 'json.js')).href);
	const obs = new OBSWebSocket();
	await obs.connect('ws://127.0.0.1:4466', 'sandbox-password');
	return obs;
}

/** Retire les sources de l'application de toutes les scènes, y compris celles qui ne sont pas affichées. */
async function cleanOverlays(obs) {
	const { scenes } = await obs.call('GetSceneList');
	for (const { sceneName } of scenes) {
		const { sceneItems } = await obs.call('GetSceneItemList', { sceneName });
		for (const item of sceneItems) {
			if (item.sourceName.startsWith('OBSControl - ') || item.sourceName === "Source de quelqu'un d'autre") await obs.call('RemoveSceneItem', { sceneName, sceneItemId: item.sceneItemId });
		}
	}
	const { inputs } = await obs.call('GetInputList', { inputKind: 'browser_source' });
	for (const { inputName } of inputs) {
		if (inputName.startsWith('OBSControl - ') || inputName === "Source de quelqu'un d'autre") await obs.call('RemoveInput', { inputName }).catch(() => {});
	}
	await sleep(200);
}

async function captureObs(obs, scene, name) {
	const { imageData } = await obs.call('GetSourceScreenshot', { sourceName: scene, imageFormat: 'jpg', imageWidth: 1280, imageCompressionQuality: 85 });
	writeFileSync(join(shots, `${name}.jpg`), Buffer.from(imageData.split(',')[1], 'base64'));
	return imageData.length;
}

try {
	if (scenario === 'splash') {
		// Photographie l'écran de chargement au fil de l'animation : un test vert ne dit rien du rendu.
		await page.waitForSelector('[data-splash-mark]', { timeout: 20_000 });
		// Relève à chaque image la position de la forme et celle du logo, pour vérifier qu'ils coïncident à l'arrivée.
		await page.evaluate(() => {
			window.__landing = [];
			const record = () => {
				const shape = document.querySelector('[data-splash-shape]');
				const logo = document.querySelector('[data-brand-mark]');
				if (!shape) return;
				const a = shape.getBoundingClientRect();
				const b = logo.getBoundingClientRect();
				window.__landing = [a.left - b.left, a.top - b.top, a.width - b.width, a.height - b.height];
				requestAnimationFrame(record);
			};
			record();
		});
		const start = Date.now();
		let frame = 0;
		while ((await page.locator('[data-splash-mark]').count()) > 0 && Date.now() - start < 15_000) {
			await shot(`splash-${String(frame).padStart(2, '0')}`).catch(() => {});
			frame++;
			await sleep(60);
		}
		await splashGone();
		const duration = Date.now() - start;
		check("l'écran de chargement se termine", duration < 9000, `${duration} ms, ${frame} images`);
		await sleep(200);
		await shot('splash-fin');
		const clip = await page.locator('[data-brand-mark]').evaluate((element) => element.closest('.grid')?.style.clipPath ?? '');
		check("l'interface est entièrement dégagée", clip === '', clip);
		check('le logo de la barre latérale est visible', await page.locator('[data-brand-mark]').isVisible());
		const landing = await page.evaluate(() => window.__landing);
		check('la forme se pose exactement sur le logo', landing.every((gap) => Math.abs(gap) < 0.6), landing.map((gap) => gap.toFixed(2)).join(' '));
	}

	if (scenario === 'repair') {
		await splashGone();
		await waitObs();
		const info = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'));
		const obs = await obsDirect();
		await waitUntil('source rebranchée', async () => (await obs.call('GetInputSettings', { inputName: 'OBSControl - Alertes' })).inputSettings.url === `http://127.0.0.1:${info.port}/overlay/alerts`);
		check("une source de l'application est rebranchée sur le nouveau port", true, `port ${info.port}`);
		const other = (await obs.call('GetInputSettings', { inputName: "Source de quelqu'un d'autre" })).inputSettings.url;
		check("les autres sources n'ont pas bougé", other === 'http://127.0.0.1:1/overlay/alerts', other);
		await waitUntil('son réglé', async () => (await obs.call('GetInputSettings', { inputName: 'OBSControl - Alertes' })).inputSettings.reroute_audio === true);
		check("la source d'alertes d'une ancienne version passe par OBS", (await obs.call('GetInputAudioMonitorType', { inputName: 'OBSControl - Alertes' })).monitorType === 'OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT');
		check('les autres sources gardent leur son', (await obs.call('GetInputSettings', { inputName: "Source de quelqu'un d'autre" })).inputSettings.reroute_audio !== true);
		await waitUntil('réglage mémorisé', () => JSON.parse(readFileSync(join(dataDir, 'config.json'), 'utf8')).overlayAudioReady === true);
		check('ce réglage ne sera fait qu\'une fois', true);
		await cleanOverlays(obs);
		await obs.disconnect();
	}

	if (scenario === 'reduced-motion') {
		// « Effets d'animation » désactivés dans Windows : pas de morphing, mais surtout pas de blocage.
		await page.emulateMedia({ reducedMotion: 'reduce' });
		await page.reload();
		check('le système demande moins de mouvement', await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches));
		const start = Date.now();
		await page.waitForSelector('[data-splash-mark]', { timeout: 5000 });
		const morphing = await page.locator('[data-splash-shape]').getAttribute('d');
		await sleep(700);
		check('la forme ne se transforme pas', (await page.locator('[data-splash-shape]').getAttribute('d')) === morphing);
		await splashGone();
		check("l'écran de chargement se ferme", Date.now() - start < 6000, `${Date.now() - start} ms`);
		await sleep(100);
		check("l'interface est visible, sans découpe", await page.getByRole('heading', { name: 'Direct' }).isVisible());
		const clip = await page.locator('[data-brand-mark]').evaluate((element) => element.closest('.grid')?.style.clipPath ?? '');
		check('aucune découpe restante', clip === '', clip);
		await shot('mouvement-reduit');
	}

	if (scenario === 'reopen') {
		await splashGone();
		await waitObs();
		await nav('Alertes et widgets');
		await page.getByRole('region', { name: 'Règle Stars' }).waitFor({ timeout: 6000 });
		await page.getByRole('region', { name: 'Règle Hype' }).waitFor({ timeout: 6000 });
		check('les règles sont revenues après redémarrage', true);
		await clickTab('Widgets');
		await page.getByRole('region', { name: 'Widget Stars présentes' }).waitFor({ timeout: 6000 });
		const css = await page.getByRole('navigation', { name: 'Widgets' }).getByRole('button').allTextContents();
		check('les widgets aussi', css.includes('Stars présentes') && css.includes('Compteur de follows'), css.join(', '));
		const widgets = await rpc('bot.widgets', { action: 'list' });
		const page2 = await (await fetch(widgets[0].url)).text();
		check("leur page est de nouveau servie, à l'adresse du nouveau lancement", page2.includes('window.OBSControl='));
		const accounts = await rpc('twitch.accounts');
		check('la chaîne reste connectée', accounts.broadcaster === 'Pilote_Production');
	}

	if (scenario === 'no-obs') {
		await splashGone();
		const duration = Date.now() - launchedAt;
		check('OBS fermé : l\'application s\'ouvre sans rester bloquée', duration < 15_000, `${duration} ms depuis le lancement`);
		await sidebar().getByText('OBS absent').waitFor({ timeout: 5000 });
		check('la barre latérale le signale', true);
		await page.getByText("OBS n'est pas connecté").waitFor({ timeout: 5000 });
		await shot('sans-obs');
		await nav('Multistream');
		await sleep(300);
		check('les autres pages restent accessibles', await page.getByRole('heading', { name: 'Multistream' }).isVisible());
		await nav('Alertes et widgets');
		await sleep(400);
		check('la page Alertes aussi', await page.getByRole('heading', { name: 'Alertes et widgets' }).isVisible());
	}

	if (scenario === 'tour') {
		await splashGone();
		await waitObs();
		// Repart d'un état propre, au cas où un test précédent se serait arrêté en cours de route.
		await rpc('stream.stop').catch(() => {});
		for (const destination of (await rpc('multistream.list')).destinations) await rpc('multistream.remove', { id: destination.id });
		await sleep(2500);
		console.log('[1] Connexion à OBS');
		check("l'application se connecte à OBS", true);

		console.log('\n[2] Direct');
		const scenesRegion = page.getByRole('region', { name: 'Scènes' });
		await scenesRegion.getByRole('button').first().waitFor({ timeout: 20_000 });
		await sleep(1000);
		await shot('1-direct');
		check("plus aucun aperçu ni capture de la sortie sur le tableau de bord", (await page.locator('main img[alt*="Aperçu"]').count()) === 0);

		const scenes = await scenesRegion.getByRole('button').allTextContents();
		check('scènes listées', scenes.length > 0, scenes.slice(0, 4).join(', '));
		if (scenes.length > 1) {
			const current = await scenesRegion.locator('[aria-pressed="true"]').textContent();
			const target = scenes.find((name) => name !== current);
			await scenesRegion.getByRole('button', { name: target, exact: true }).first().click();
			await scenesRegion.locator('[aria-pressed="true"]', { hasText: target }).waitFor({ timeout: 5000 });
			check('changement de scène au clic', true, `${current} -> ${target}`);
		}

		console.log('\n[3] Palette de commandes');
		await sidebar().getByRole('button', { name: /Recherche/ }).click();
		await page.getByPlaceholder(/Aller à une page/).waitFor();
		check('le bouton Recherche ouvre la palette', true);
		await page.keyboard.press('Escape');
		await page.getByPlaceholder(/Aller à une page/).waitFor({ state: 'detached' });
		await page.keyboard.press('Control+k');
		await page.getByPlaceholder(/Aller à une page/).waitFor();
		check('Ctrl+K aussi', true);
		await sleep(250);
		await shot('1b-palette');
		await page.keyboard.type('multi');
		await sleep(150);
		await page.keyboard.press('Enter');
		await page.getByRole('heading', { name: 'Multistream' }).waitFor();
		check('la palette ouvre une page', true);

		console.log('\n[4] Multistream');
		await sleep(600);
		await shot('2-multistream');
		await page.getByRole('button', { name: 'Ajouter une destination' }).click();
		const dialog = page.getByRole('dialog');
		await dialog.waitFor();
		await sleep(300);
		await shot('3-multistream-ajout');
		await dialog.getByLabel('Nom').fill(`YouTube E2E ${Date.now() % 10000}`);
		await dialog.getByLabel('Serveur').fill('rtmp://127.0.0.1:19351/app');
		await dialog.getByLabel('Clé de stream').fill('cle-e2e-secrete');
		await dialog.getByRole('button', { name: 'Ajouter' }).click();
		await dialog.waitFor({ state: 'detached' });
		await page.getByRole('region', { name: /^Destination YouTube E2E/ }).waitFor();
		check("destination ajoutée depuis l'interface", true);
		await sleep(500);
		await shot('4-multistream-liste');
		check("la clé n'apparaît jamais à l'écran", !(await page.locator('body').innerText()).includes('cle-e2e-secrete'));

		console.log("\n[5] Direct complet depuis l'interface");
		const sinks = [startSink(19350, 'ui-main.flv'), startSink(19351, 'ui-dest.flv')];
		await sleep(700);
		await nav('Direct');
		const goLive = page.getByRole('button', { name: /Lancer le direct/ });
		await goLive.waitFor();
		await goLive.click();
		const confirmGoLive = page.getByRole('button', { name: /Confirmer : passer en direct/ });
		check('double validation avant de passer en direct', await confirmGoLive.isVisible());
		await confirmGoLive.click();
		await page.getByRole('button', { name: /Arrêter le direct/ }).waitFor({ timeout: 25_000 });
		check('passage en direct', true);
		await page.getByText('Tu es en direct').waitFor();
		await sleep(5000);
		await shot('5-en-direct');
		const liveCount = await page.locator('[data-testid="outputs"] [data-state="live"]').count();
		check('principal et destination en direct', liveCount >= 2, `${liveCount} sorties en direct`);
		await nav('Multistream');
		await sleep(1800);
		await shot('6-multistream-en-direct');
		await nav('Direct');
		await page.getByRole('button', { name: /Arrêter le direct/ }).click();
		await page.getByRole('button', { name: /Confirmer : tout arrêter/ }).click();
		await page.getByRole('button', { name: /Lancer le direct/ }).waitFor({ timeout: 30_000 });
		check('arrêt complet', true);
		for (const sink of sinks) sink.kill();

		console.log('\n[6] Audio');
		const audio = page.getByRole('region', { name: 'Audio' });
		const sliders = audio.getByRole('slider');
		await sliders.first().waitFor({ timeout: 8000 }).catch(() => {});
		const sliderCount = await sliders.count();
		console.log(`    sources audio affichées : ${sliderCount}`);
		if (sliderCount > 0) {
			const name = (await sliders.first().getAttribute('aria-label')).replace('Volume de ', '');
			const before = (await rpc('obs.audio')).find((input) => input.name === name);
			await sliders.first().focus();
			await page.keyboard.press('ArrowLeft');
			await page.keyboard.press('ArrowLeft');
			await sleep(400);
			const after = (await rpc('obs.audio')).find((input) => input.name === name);
			check('le curseur de volume agit sur OBS', after.volumeDb !== before.volumeDb, `${before.volumeDb.toFixed(1)} -> ${after.volumeDb.toFixed(1)} dB`);
			await rpc('obs.setVolume', { input: name, volumeDb: before.volumeDb });
		}

		console.log('\n[7] Claude');
		await nav('Claude');
		await sleep(700);
		await shot('7-claude');
		check('sans clé, le chat renvoie vers les réglages', await page.getByRole('button', { name: 'Ajouter une clé' }).isVisible());
		check('plus aucune mention du moteur par abonnement', !(await page.locator('main').innerText()).includes('Abonnement Claude Code'));

		console.log('\n[8] Bot');
		await nav('Bot Twitch');
		await sleep(500);
		await shot('8-bot-sans-client-id');
		await page.getByLabel('ID client Twitch').fill('client-de-test');
		await page.getByRole('region', { name: 'Application Twitch' }).getByRole('button', { name: 'Enregistrer' }).click();
		await page.getByRole('button', { name: 'Connecter' }).first().waitFor();
		check('ID client enregistré, connexion proposée', true);
		await sleep(300);
		await shot('9-bot-comptes');

		for (const [tab, name] of [['Commandes', 'a-bot-commandes'], ['Messages auto', 'b-bot-messages'], ['Modération', 'c-bot-moderation'], ['IA', 'd-bot-ia']]) {
			await clickTab(tab);
			if (tab === 'Modération') {
				await toggle(page.getByRole('region', { name: 'Modération' }), 'Modération automatique').click();
				await sleep(300);
			}
			if (tab === 'IA') {
				await toggle(page.getByRole('region', { name: 'Réponses IA' }), 'Réponses IA dans le chat').click();
				await sleep(300);
			}
			await shot(name);
		}

		console.log("\n    Commande créée depuis l'interface");
		await clickTab('Commandes');
		await page.getByRole('button', { name: 'Nouvelle', exact: true }).click();
		await dialog.getByLabel('Nom', { exact: true }).fill('discord');
		await dialog.getByLabel('Réponse').fill('Rejoins le Discord, $(user) !');
		await dialog.getByRole('button', { name: 'Enregistrer' }).click();
		await dialog.waitFor({ state: 'detached' });
		await page.getByText('Rejoins le Discord, $(user) !').waitFor();
		check('commande créée et listée', true);
		const saved = JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8'));
		check('commande enregistrée sur le disque', saved.commands.some((command) => command.name === 'discord'));
		check('réglages de modération enregistrés', saved.moderation.enabled === true);
		await shot('f-bot-commande-creee');

		console.log('\n    Un champ numérique invalide ne casse rien');
		await clickTab('Modération');
		const timeoutField = page.getByRole('region', { name: 'Modération' }).getByLabel("Durée d'exclusion (s)");
		await timeoutField.fill('');
		await timeoutField.blur();
		await sleep(250);
		check('une saisie vide revient à la dernière valeur', (await timeoutField.inputValue()) === '60');
		await timeoutField.fill('120');
		await timeoutField.press('Enter');
		await waitUntil('durée enregistrée', async () => JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8')).moderation.timeoutSec === 120);
		check('une saisie valide est enregistrée', true);

		console.log('\n[9] Alertes et widgets');
		await nav('Alertes et widgets');
		await sleep(600);
		await shot('h-alertes-vide');
		await clickTab('Événements');
		await sleep(400);
		await shot('h2-alertes-evenements');
		const followGroup = page.getByRole('group', { name: 'Follow', exact: true });
		await followGroup.getByLabel('Message : Follow').fill('Bienvenue $(user) !');
		await followGroup.getByLabel('Message : Follow').blur();
		await waitUntil('message de follow enregistré', async () => JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8')).events.follow.message === 'Bienvenue $(user) !');
		check("message d'événement enregistré", true);

		console.log('\n[10] Réglages');
		await nav('Réglages');
		await page.getByRole('heading', { name: 'Réglages' }).waitFor();
		await sleep(1500);
		await shot('g-reglages');
		const settingsText = await page.locator('main').innerText();
		check("la page indique l'état d'installation", settingsText.includes('Plugin natif OBSControl') && settingsText.includes('Chargé dans OBS'));
		check('WebSocket détecté', settingsText.includes('Actif sur le port'), settingsText.match(/Actif sur le port \d+/)?.[0]);
		check('le choix de moteur a disparu', !settingsText.includes('Moteur du chat'));

		console.log('\n[11] Secrets');
		const claudeSection = page.getByRole('region', { name: 'Claude' });
		await claudeSection.getByLabel('Clé API Anthropic').fill('sk-ant-test-1234567890abcdef');
		await claudeSection.getByRole('button', { name: 'Enregistrer' }).click();
		await claudeSection.getByPlaceholder(/Enregistrée/).waitFor({ timeout: 8000 });
		check('clé API enregistrée, champ vidé', (await claudeSection.getByLabel('Clé API Anthropic').inputValue()) === '');
		const encrypted = readFileSync(join(dataDir, 'secrets.bin'));
		check('clé API chiffrée sur le disque', !encrypted.toString('latin1').includes('sk-ant-test'));
		const config = readFileSync(join(dataDir, 'config.json'), 'utf8');
		check('aucun secret dans le fichier de réglages', !config.includes('sk-ant-test'));
		await nav('Claude');
		await sleep(3200);
		check('avec une clé, le chat propose de commencer', await page.getByRole('textbox', { name: 'Message pour Claude' }).isEnabled());
		await shot('7b-claude-avec-cle');
		await nav('Réglages');
		await claudeSection.getByRole('button', { name: 'Effacer' }).click();
		await sleep(600);

		// Verrou de sécurité : en test, rien ne doit modifier la configuration réelle.
		await page.getByRole('region', { name: 'Installation' }).getByRole('button', { name: /^(Enregistrer|Réenregistrer)$/ }).first().click();
		await page.getByText('Action désactivée pendant les tests').waitFor({ timeout: 5000 });
		check('les actions sur la configuration réelle sont bloquées en test', true);

		console.log('\n[12] API locale et overlays');
		const info = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'));
		const base = `http://127.0.0.1:${info.port}`;
		const post = (body, token = info.token, headers = {}) => fetch(`${base}/rpc`, { method: 'POST', headers: { 'content-type': 'application/json', authorization: `Bearer ${token}`, ...headers }, body: JSON.stringify(body) });
		check('RPC refusé sans le bon jeton', (await post({ method: 'bot.status' }, 'mauvais')).status === 401);
		check('RPC accepté avec le jeton', (await post({ method: 'bot.status' })).status === 200);
		const forbidden = await post({ method: 'settings.setAnthropicKey', params: { key: 'x' } });
		check('réglages et secrets inaccessibles au serveur MCP', forbidden.status === 403);
		check("l'écoute d'un fichier est inaccessible au serveur MCP", (await post({ method: 'media.preview', params: { path: 'C:/x.mp3' } })).status === 403);
		const overlay = await fetch(`${base}/overlay/alerts`);
		check("overlay d'alertes servi", overlay.status === 200 && (await overlay.text()).includes('EventSource'));
		const media = await fetch(`${base}/overlay/media/follow`);
		check('aucun média servi hors configuration', media.status === 404);
		const traversal = await fetch(`${base}/overlay/media/..%2F..%2Fsecrets.bin`);
		check('pas de lecture de fichier arbitraire', traversal.status === 404);
		const ruleMedia = await fetch(`${base}/overlay/media/rule%3Ainconnue`);
		check("média d'une règle inconnue refusé", ruleMedia.status === 404);
		check('widget inconnu refusé', (await fetch(`${base}/overlay/widget/inconnu`)).status === 404);

		// Un en-tête Host modifié ne passe pas par fetch : on utilise le module http.
		const { request } = await import('node:http');
		const hostStatus = await new Promise((resolveStatus) => {
			const req = request({ host: '127.0.0.1', port: info.port, path: '/overlay/alerts', headers: { host: 'evil.example' } }, (res) => {
				res.resume();
				resolveStatus(res.statusCode);
			});
			req.end();
		});
		check('protection contre le DNS rebinding', hostStatus === 403);

		console.log('\n[13] Nettoyage');
		for (const destination of (await rpc('multistream.list')).destinations) await rpc('multistream.remove', { id: destination.id });
	}

	if (scenario === 'stars') {
		fake.addProfile('zerator', 'ZeratoR');
		fake.addProfile('squeezie', 'Squeezie');
		fake.addProfile('gotaga', 'Gotaga');
		fake.grantedScopes = ['user:read:chat', 'user:write:chat', 'moderator:read:followers'];

		await splashGone();
		await waitObs();
		const dialog = page.getByRole('dialog');
		const info = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'));
		const base = `http://127.0.0.1:${info.port}`;
		const overlay = listenOverlay(base);
		await sleep(200);

		console.log('[1] Connexion de la chaîne (connexion « ancienne », sans la nouvelle autorisation)');
		await nav('Bot Twitch');
		await page.getByLabel('ID client Twitch').fill('client-de-test');
		await page.getByRole('region', { name: 'Application Twitch' }).getByRole('button', { name: 'Enregistrer' }).click();
		const accounts = page.getByRole('region', { name: 'Comptes Twitch' });
		await accounts.getByRole('button', { name: 'Connecter' }).first().click();
		await dialog.getByTestId('device-code').waitFor();
		check("le code d'appareil s'affiche", (await dialog.getByTestId('device-code').textContent()) === 'ABCD-1234');
		await shot('s1-code-appareil');
		await accounts.getByText('Pilote_Production').waitFor({ timeout: 8000 });
		await dialog.waitFor({ state: 'detached', timeout: 3000 });
		check('compte connecté, la boîte de dialogue se ferme seule', true);
		await accounts.getByRole('button', { name: 'Démarrer le bot' }).click();
		await waitUntil('bot connecté', async () => (await rpc('bot.status')).chatConnected);
		await sidebar().getByText('Bot actif').waitFor();
		check('la barre latérale indique le bot actif', true);
		await sleep(400);
		await shot('s2-bot-connecte');

		console.log("\n[2] Création d'une liste depuis l'interface");
		await nav('Alertes et widgets');
		await page.getByRole('button', { name: 'Créer ma liste de stars' }).click();
		await dialog.waitFor();
		const people = dialog.getByLabel('Ajouter des personnes');
		await people.fill('@ZeratoR, https://www.twitch.tv/squeezie gotaga pseudo_inconnu');
		await people.press('Enter');
		await dialog.getByTestId('people').getByText('Squeezie').waitFor({ timeout: 5000 });
		const chips = await dialog.getByTestId('people').locator('[data-star-name]').allTextContents();
		check('pseudos et liens reconnus, profils trouvés', chips.join() === 'ZeratoR,Squeezie,Gotaga,pseudo_inconnu', chips.join());
		check('un pseudo inconnu est signalé', (await dialog.getByTestId('people').locator('[data-login="pseudo_inconnu"]').getAttribute('title')).includes('Introuvable'));
		await dialog.getByRole('button', { name: 'Retirer pseudo_inconnu' }).click();
		await sleep(250);
		await shot('s3-regle-edition');
		await dialog.getByRole('button', { name: 'Enregistrer' }).click();
		await dialog.waitFor({ state: 'detached' });
		const card = page.getByRole('region', { name: 'Règle Stars' });
		await card.waitFor();
		const onDisk = JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8')).alertRules;
		check('règle enregistrée sur le disque', onDisk.length === 1 && onDisk[0].trigger.logins.join() === 'zerator,squeezie,gotaga', onDisk[0]?.trigger.logins.join());
		await sleep(500);

		console.log("\n[3] Sans l'autorisation : on le dit, et le chat reste détecté");
		await page.getByText(/reconnecte ta chaîne/).waitFor();
		check('la page demande de reconnecter la chaîne', true);
		await shot('s4-autorisation-manquante');
		fake.chatters = [['squeezie', 'Squeezie']];
		await sleep(1500);
		check('liste des spectateurs jamais demandée à Twitch', fake.chatterRequests === 0, `${fake.chatterRequests} requêtes`);
		check('aucune alerte sans preuve de présence', overlay.alerts().length === 0);
		fake.chat('gotaga', 'Gotaga');
		await waitUntil('alerte déclenchée par le chat', () => overlay.alerts().length === 1);
		check('un message dans le chat déclenche quand même', overlay.alerts()[0]?.user === 'Gotaga', JSON.stringify(overlay.alerts()[0]));
		const preview = page.frameLocator('iframe[title="Aperçu des alertes"]');
		await preview.locator('.alert .name').waitFor({ timeout: 4000 });
		await sleep(600);
		await shot('s5-alerte-depuis-le-chat');
		await page.getByRole('region', { name: 'Présents' }).getByText('Gotaga').waitFor();
		check('la personne apparaît parmi les présents', true);
		fake.chatters = [];

		console.log('\n[4] Reconnexion avec la nouvelle autorisation');
		fake.grantedScopes = null;
		await nav('Bot Twitch');
		await accounts.getByRole('button', { name: 'Déconnecter' }).first().click();
		await accounts.getByRole('button', { name: 'Connecter' }).first().click();
		await accounts.getByText('Pilote_Production').waitFor({ timeout: 8000 });
		await rpc('bot.start').catch(() => {});
		await waitUntil('bot reconnecté', async () => (await rpc('bot.status')).chatConnected);
		await nav('Alertes et widgets');
		await page.getByText(/Surveillance active/).waitFor({ timeout: 6000 });
		check('la surveillance est active', true);

		console.log('\n[5] Une star arrive sur le stream');
		fake.chatters = [['squeezie', 'Squeezie']];
		await waitUntil('Squeezie détecté', () => overlay.alerts().some((alert) => alert.user === 'Squeezie'));
		const star = overlay.alerts().find((alert) => alert.user === 'Squeezie');
		check("l'alerte part toute seule, sans message dans le chat", star?.label === 'Une star est là' && star?.message === 'Squeezie regarde le stream !', JSON.stringify(star));
		check("l'avatar suit", star?.avatarUrl === 'https://static-cdn.jtvnw.net/squeezie.png');
		await preview.locator('.alert .name', { hasText: 'Squeezie' }).waitFor({ timeout: 12_000 });
		await sleep(700);
		await shot('s6-alerte-star');
		await page.getByRole('region', { name: 'Présents' }).getByText('Squeezie').waitFor();
		check('Squeezie est listé comme présent', true);

		const count = overlay.alerts().length;
		await sleep(2500);
		check('une présence continue ne redéclenche pas', overlay.alerts().length === count, `${overlay.alerts().length} alertes`);
		fake.chat('squeezie', 'Squeezie');
		await sleep(500);
		check("écrire dans le chat non plus (délai de l'alerte)", overlay.alerts().length === count);

		fake.chatters = [['squeezie', 'Squeezie'], ['inconnu', 'Inconnu']];
		await sleep(1200);
		check('une personne hors liste ne déclenche rien', overlay.alerts().length === count);

		console.log('\n[6] Un pseudo malveillant reste du texte');
		const payload = '<img src=x onerror="document.title=1">';
		await page.evaluate(() => window.obscontrol.call('bot.alertRules', { action: 'set', rule: { id: 'piege', name: 'Piège', trigger: { type: 'viewer_joined', logins: ['piege'], onlyWhenLive: true, cooldownMin: 1 }, label: 'Piège', message: '$(user)', chatMessage: '', mediaPath: '', durationSec: 2 } }));
		fake.chatters = [['squeezie', 'Squeezie'], ['piege', payload]];
		await preview.locator('.alert .name', { hasText: 'onerror' }).waitFor({ timeout: 20_000 });
		check('affiché tel quel, sans interprétation HTML', (await preview.locator('.alert .name').textContent()) === payload && (await preview.locator('.alert img').count()) === 0);
		await rpc('bot.alertRules', { action: 'remove', id: 'piege' });
		fake.chatters = [['squeezie', 'Squeezie']];

		console.log('\n[7] Bouton Tester, message dans le chat');
		const posts = fake.chatPosts.length;
		await card.getByRole('button', { name: 'Modifier' }).click();
		await dialog.waitFor();
		await dialog.getByLabel('Message dans le chat').fill('Bienvenue $(user) !');
		await dialog.getByLabel('Titre de l\'alerte').fill('Une légende en approche');
		await dialog.getByRole('button', { name: 'Enregistrer' }).click();
		await dialog.waitFor({ state: 'detached' });
		await sleep(300);
		const beforeTest = overlay.alerts().length;
		await card.getByRole('button', { name: 'Tester', exact: true }).click();
		await waitUntil('alerte de test', () => overlay.alerts().length === beforeTest + 1);
		const tested = overlay.alerts().at(-1);
		check("l'essai utilise le premier profil de la liste", tested.user === 'ZeratoR' && tested.label === 'Une légende en approche', JSON.stringify(tested));
		check("l'essai n'écrit rien dans le chat", fake.chatPosts.length === posts);

		fake.chatters = [['squeezie', 'Squeezie'], ['zerator', 'ZeratoR']];
		await waitUntil('message dans le chat à son arrivée', () => fake.chatPosts.some((post) => post.message === 'Bienvenue ZeratoR !'));
		check('une vraie arrivée écrit dans le chat', true);
		await sleep(700);
		await shot('s7-deux-presents');

		console.log('\n[8] Désactiver une règle');
		const beforeOff = overlay.alerts().length;
		await card.getByRole('switch').click();
		await sleep(900);
		fake.chatters = [['squeezie', 'Squeezie'], ['zerator', 'ZeratoR'], ['gotaga', 'Gotaga']];
		await sleep(1200);
		check('règle désactivée : plus aucune alerte', overlay.alerts().length === beforeOff);
		check('et plus personne de présent', (await rpc('bot.status')).presence.present.length === 0);
		await card.getByRole('switch').click();
		await waitUntil('règle réactivée', async () => (await rpc('bot.status')).presence.present.length > 0);

		console.log('\n[9] Hors direct, puis nouveau direct');
		fake.live = false;
		fake.notify('stream.offline', { broadcaster_user_id: '100' });
		await waitUntil('plus de présents hors direct', async () => (await rpc('bot.status')).presence.present.length === 0);
		check('hors direct, personne n\'est surveillé', true);
		const beforeOnline = overlay.alerts().length;
		await sleep(1000);
		check('aucune alerte hors direct', overlay.alerts().length === beforeOnline);
		fake.live = true;
		fake.notify('stream.online', { broadcaster_user_id: '100' });
		await waitUntil('nouveau direct : nouvelles alertes', () => overlay.alerts().length > beforeOnline);
		check('un nouveau direct remet les délais à zéro', true);

		console.log('\n[10] Alerte par mot-clé');
		await page.getByRole('button', { name: 'Mot-clé' }).click();
		await dialog.waitFor();
		await dialog.getByLabel('Nom de la règle').fill('Hype');
		await dialog.getByLabel('Mots-clés').fill('Défi réussi');
		await dialog.getByLabel('Délai entre deux alertes (s)').fill('1');
		await dialog.getByRole('button', { name: 'Enregistrer' }).click();
		await dialog.waitFor({ state: 'detached' });
		await page.getByRole('region', { name: 'Règle Hype' }).waitFor();
		const beforeKeyword = overlay.alerts().length;
		fake.chat('quidam', 'Quidam', 'bravo pour ce DEFI REUSSI !');
		await waitUntil('alerte par mot-clé', () => overlay.alerts().some((alert, index) => index >= beforeKeyword && alert.user === 'Quidam'));
		check('un mot-clé déclenche, sans tenir compte de la casse ni des accents', true);
		await sleep(500);
		await shot('s8-regles');

		console.log('\n[11] Widgets');
		await clickTab('Widgets');
		await sleep(400);
		await shot('s9-widgets-modeles');
		await page.getByRole('button', { name: /^Stars présentes/ }).click();
		const editor = page.getByRole('region', { name: 'Widget Stars présentes' });
		await editor.waitFor();
		const widgetFrame = page.frameLocator('iframe[title^="Aperçu de"]');
		await widgetFrame.locator('.star').first().waitFor({ timeout: 8000 });
		const inWidget = await widgetFrame.locator('.star').allTextContents();
		check('le widget affiche les présents dès son ouverture', inWidget.length >= 1, inWidget.join(', '));
		await sleep(400);
		await shot('s10-widget-editeur');

		await clickTab('CSS');
		const css = editor.getByLabel('Code CSS');
		await css.fill(`${await css.inputValue()}\n.star{outline:3px solid rgb(255, 0, 0)}`);
		await editor.getByRole('button', { name: 'Enregistrer' }).click();
		await page.getByText('Widget enregistré.').first().waitFor();
		await sleep(900);
		const outline = await widgetFrame.locator('.star').first().evaluate((element) => getComputedStyle(element).outlineColor);
		check("après enregistrement, l'aperçu recharge le code", outline === 'rgb(255, 0, 0)', outline);

		const widgets = await rpc('bot.widgets', { action: 'list' });
		check('widget enregistré, avec son adresse', widgets.length === 1 && widgets[0].url.includes('/overlay/widget/'), widgets[0]?.url);
		const servedWidget = await (await fetch(widgets[0].url)).text();
		check('la page du widget est servie avec le SDK', servedWidget.includes('window.OBSControl=') && servedWidget.includes('rgb(255, 0, 0)'));

		console.log('\n    Le widget réagit en direct');
		fake.chatters = [['squeezie', 'Squeezie'], ['zerator', 'ZeratoR'], ['gotaga', 'Gotaga']];
		await waitUntil('widget mis à jour', async () => (await widgetFrame.locator('.star').count()) === 3);
		check('un widget reçoit les arrivées sans recharger', true);

		console.log('\n    Chaque modèle fonctionne');
		const widgetNav = page.getByRole('navigation', { name: 'Widgets' });
		await widgetNav.getByRole('button', { name: 'Nouveau widget' }).click();
		await dialog.getByRole('button', { name: /^Compteur de follows/ }).click();
		await dialog.waitFor({ state: 'detached' });
		await page.getByRole('region', { name: 'Widget Compteur de follows' }).waitFor();
		await widgetFrame.locator('#n').waitFor({ timeout: 6000 });
		await sleep(400);
		await page.getByRole('button', { name: "Follow d'essai" }).click();
		await page.getByRole('button', { name: "Follow d'essai" }).click();
		await waitUntil('compteur à 2', async () => (await widgetFrame.locator('#n').textContent()) === '2');
		check('le compteur de follows compte', true);
		await sleep(250);
		await shot('s10b-widget-compteur');

		await widgetNav.getByRole('button', { name: 'Nouveau widget' }).click();
		await dialog.getByRole('button', { name: /^Dernier événement/ }).click();
		await dialog.waitFor({ state: 'detached' });
		await page.getByRole('region', { name: 'Widget Dernier événement' }).waitFor();
		await widgetFrame.locator('#who').waitFor({ timeout: 6000 });
		await sleep(400);
		await rpc('bot.testAlert', { type: 'raid', user: '<b>Raideur</b>', amount: 12 });
		await waitUntil('dernier événement affiché', async () => (await widgetFrame.locator('#who').textContent()) === '<b>Raideur</b>');
		check('le dernier événement suit, et le texte reste du texte', (await widgetFrame.locator('#kind').textContent()) === 'Dernier raid');

		await widgetNav.getByRole('button', { name: 'Nouveau widget' }).click();
		await dialog.getByRole('button', { name: /^Widget vide/ }).click();
		await dialog.waitFor({ state: 'detached' });
		const blank = page.getByRole('region', { name: 'Widget Widget vide' });
		await blank.waitFor();
		await widgetFrame.locator('#box').waitFor({ timeout: 6000 });
		await sleep(400);
		await rpc('bot.testAlert', { type: 'follow', user: 'Quelqu\'un' });
		await waitUntil('widget vide réactif', async () => (await widgetFrame.locator('#box').textContent()) === "Quelqu'un");
		check('le modèle vide réagit aussi', true);
		await blank.getByRole('button', { name: 'Supprimer' }).click();
		await blank.getByRole('button', { name: 'Supprimer ?' }).click();
		await blank.waitFor({ state: 'detached' });
		check("suppression d'un widget", (await rpc('bot.widgets', { action: 'list' })).every((widget) => widget.name !== 'Widget vide'));
		await widgetNav.getByRole('button', { name: 'Stars présentes' }).click();
		await page.getByRole('region', { name: 'Widget Stars présentes' }).waitFor();

		console.log('\n    Retirer un média');
		await rpc('bot.settings', { settings: { alerts: { follow: { mediaPath: join(sandbox, 'media-absent.webm'), durationSec: 6 } } } });
		await clickTab('Événements');
		const followGroup = page.getByRole('group', { name: 'Follow', exact: true });
		await page.reload().catch(() => {});
		await splashGone();
		await nav('Alertes et widgets');
		await clickTab('Événements');
		await followGroup.getByText('media-absent.webm').waitFor({ timeout: 5000 });
		await followGroup.getByRole('button', { name: 'Retirer le média : Follow' }).click();
		await followGroup.getByText('media-absent.webm').waitFor({ state: 'detached', timeout: 3000 });
		await sleep(200);
		check('le média retiré disparaît vraiment', Object.keys((await rpc('bot.settings')).alerts).length === 0);

		console.log('\n[12] Dans la vraie sortie d\'OBS');
		await clickTab('Widgets');
		await page.getByRole('region', { name: /^Widget / }).first().waitFor();
		await page.getByRole('navigation', { name: 'Widgets' }).getByRole('button', { name: 'Stars présentes' }).click();
		await page.getByRole('region', { name: 'Widget Stars présentes' }).waitFor();
		const obs = await obsDirect();
		await cleanOverlays(obs);
		const { currentProgramSceneName: scene } = await obs.call('GetCurrentProgramScene');
		const inScene = async (name) => (await obs.call('GetSceneItemList', { sceneName: scene })).sceneItems.filter((item) => item.sourceName === name).length;
		await page.getByRole('combobox', { name: 'Ajouter ce widget à une scène' }).click();
		await page.getByRole('option', { name: scene, exact: true }).click();
		await waitUntil('widget ajouté à la scène', async () => (await inScene('OBSControl - Stars présentes')) === 1);
		await clickTab('Événements');
		await page.getByRole('combobox', { name: 'Ajouter Alertes à une scène' }).click();
		await page.getByRole('option', { name: scene, exact: true }).click();
		await waitUntil('alertes ajoutées à la scène', async () => (await inScene('OBSControl - Alertes')) === 1);
		check('sources navigateur créées dans la scène', true);
		await page.getByRole('combobox', { name: 'Ajouter Alertes à une scène' }).click();
		await page.getByRole('option', { name: scene, exact: true }).click();
		await sleep(600);
		check('un deuxième clic ne crée pas de doublon', (await inScene('OBSControl - Alertes')) === 1);
		await sleep(3500); // chargement des sources navigateur dans OBS
		const before = await captureObs(obs, scene, 's11a-avant-alerte');
		const ruleId = JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8')).alertRules[0].id;
		let attempt = 0;
		let during = before;
		// Une alerte envoyée avant que la source ait fini de charger est perdue : on réessaie, et on note à quel essai elle passe.
		while (attempt < 4 && Math.abs(during - before) / before < 0.02) {
			attempt++;
			await rpc('bot.alertRules', { action: 'test', id: ruleId });
			await sleep(2200);
			during = await captureObs(obs, scene, 's11-alerte-et-widget-dans-obs');
			if (Math.abs(during - before) / before < 0.02) await sleep(5000);
		}
		check("l'alerte s'affiche réellement dans la sortie d'OBS", Math.abs(during - before) / before >= 0.02, `essai ${attempt}, capture ${before} puis ${during} octets`);

		// Retire ce que le test a ajouté à la copie d'OBS.
		await cleanOverlays(obs);
		await obs.disconnect();

		console.log('\n[13] Les mêmes fonctions pour Claude, par le serveur MCP');
		const client = await mcpClient();
		const toolNames = (await client.listTools()).tools.map((tool) => tool.name);
		check('outils présents', toolNames.includes('bot_alert_rules') && toolNames.includes('bot_widgets'));
		const callTool = async (name, args) => {
			const result = await client.callTool({ name, arguments: args });
			return { isError: result.isError, value: JSON.parse(result.content[0].text) };
		};
		const listed = await callTool('bot_alert_rules', { action: 'list' });
		check('Claude lit les règles', !listed.isError && listed.value.some((rule) => rule.name === 'Stars'));
		const created = await callTool('bot_alert_rules', { action: 'set', rule: { name: 'Potes', trigger: { type: 'viewer_joined', logins: ['@Inoxtag'], onlyWhenLive: true, cooldownMin: 60 }, label: 'Un pote', message: '$(user) passe', chatMessage: '', mediaPath: '', durationSec: 5 } });
		check('Claude crée une liste', !created.isError && created.value.trigger.logins[0] === 'inoxtag', JSON.stringify(created.value).slice(0, 140));
		const refused = await callTool('bot_alert_rules', { action: 'set', rule: { name: '' } }).catch((error) => ({ isError: true, value: error.message }));
		check('une règle invalide est refusée', refused.isError === true);
		await callTool('bot_alert_rules', { action: 'remove', id: created.value.id });
		const templates = await callTool('bot_widgets', { action: 'templates' });
		check('Claude voit les modèles de widgets', templates.value.length >= 3);
		const made = await callTool('bot_widgets', { action: 'set', widget: { name: 'Par Claude', html: '<b>ok</b>', css: '', js: '', width: 300, height: 100 } });
		check('Claude crée un widget', !made.isError && (await (await fetch(made.value.url)).text()).includes('<b>ok</b>'));
		await callTool('bot_widgets', { action: 'remove', id: made.value.id });
		await client.close();

		const persisted = JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8'));
		check('règles et widgets enregistrés sur le disque', persisted.alertRules.some((rule) => rule.name === 'Stars') && persisted.alertRules.some((rule) => rule.name === 'Hype') && persisted.widgets.some((widget) => widget.name === 'Stars présentes'));
		overlay.stop();
	}

	if (scenario === 'sound') {
		// Chaque fichier de test est une note pure : sa fréquence dit, dans le flux reçu, quelle musique a réellement joué.
		const soundsDir = join(sandbox, 'sons');
		rmSync(soundsDir, { recursive: true, force: true });
		mkdirSync(soundsDir, { recursive: true });
		const tone = (name, frequency, seconds = 2, codec = []) => {
			const file = join(soundsDir, name);
			const made = spawnSync('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', `sine=frequency=${frequency}:sample_rate=48000:duration=${seconds}`, '-af', 'volume=6dB', ...codec, file], { encoding: 'utf8' });
			if (made.status !== 0 || !existsSync(file)) throw new Error(`ffmpeg n'a pas créé ${name} : ${made.stderr?.slice(0, 200)}`);
			return file;
		};
		const clip = (name, frequency) => {
			const file = join(soundsDir, name);
			const made = spawnSync('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'color=c=red:s=64x64:d=2:r=15', '-f', 'lavfi', '-i', `sine=frequency=${frequency}:sample_rate=48000:duration=2`, '-af', 'volume=6dB', '-c:v', 'libvpx', '-b:v', '200k', '-c:a', 'libvorbis', '-shortest', file], { encoding: 'utf8' });
			if (made.status !== 0 || !existsSync(file)) throw new Error(`ffmpeg n'a pas créé ${name} : ${made.stderr?.slice(0, 200)}`);
			return file;
		};
		const NOTES = { zerator: 500, squeezie: 800, liste: 1100, m4a: 1400, flac: 1700, opus: 2000, aac: 2300, faible: 2600, fort: 2900, video: 3500, musiqueVideo: 3800, videoCouverte: 4100, follow: 4400, jamais: 4700 };
		const files = {
			zerator: tone('zerator.mp3', NOTES.zerator),
			squeezie: tone('squeezie.ogg', NOTES.squeezie, 2, ['-c:a', 'libvorbis']),
			liste: tone('liste.wav', NOTES.liste),
			m4a: tone('m4a.m4a', NOTES.m4a, 2, ['-c:a', 'aac']),
			flac: tone('flac.flac', NOTES.flac),
			opus: tone('opus.opus', NOTES.opus, 2, ['-c:a', 'libopus']),
			aac: tone('aac.aac', NOTES.aac, 2, ['-c:a', 'aac']),
			faible: tone('faible.mp3', NOTES.faible),
			fort: tone('fort.mp3', NOTES.fort),
			musiqueVideo: tone('musique-video.mp3', NOTES.musiqueVideo),
			follow: tone('follow.mp3', NOTES.follow),
			longue: tone('longue.mp3', 300, 8),
			courte: tone('courte.mp3', 350, 1),
		};
		const clips = { avecSon: clip('video-son.webm', NOTES.video), couverte: clip('video-couverte.webm', NOTES.videoCouverte) };
		writeFileSync(join(soundsDir, 'texte.txt'), 'pas une musique');

		// Le dialogue natif de choix de fichier ne se pilote pas : on lui fait rendre le fichier voulu.
		const pickNext = (file) => app.evaluate(({ dialog }, path) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [path] }); }, file);

		fake.addProfile('zerator', 'ZeratoR');
		fake.addProfile('squeezie', 'Squeezie');
		fake.addProfile('gotaga', 'Gotaga');
		await splashGone();
		await waitObs();
		const dialog = page.getByRole('dialog');
		const info = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'));
		const base = `http://127.0.0.1:${info.port}`;
		const overlay = listenOverlay(base);
		const obs = await obsDirect();
		await cleanOverlays(obs);
		await obs.call('StopStream').catch(() => {});

		console.log('[1] Une musique par star, depuis l\'interface');
		await nav('Bot Twitch');
		await page.getByLabel('ID client Twitch').fill('client-de-test');
		await page.getByRole('region', { name: 'Application Twitch' }).getByRole('button', { name: 'Enregistrer' }).click();
		const accounts = page.getByRole('region', { name: 'Comptes Twitch' });
		await accounts.getByRole('button', { name: 'Connecter' }).first().click();
		await accounts.getByText('Pilote_Production').waitFor({ timeout: 8000 });
		await dialog.waitFor({ state: 'detached', timeout: 3000 });
		await accounts.getByRole('button', { name: 'Démarrer le bot' }).click();
		await waitUntil('bot connecté', async () => (await rpc('bot.status')).chatConnected);

		await nav('Alertes et widgets');
		await page.getByRole('button', { name: 'Créer ma liste de stars' }).click();
		await dialog.waitFor();
		const people = dialog.getByLabel('Ajouter des personnes');
		await people.fill('zerator squeezie gotaga');
		await people.press('Enter');
		await dialog.getByTestId('people').getByText('Gotaga').waitFor({ timeout: 5000 });

		await pickNext(files.zerator);
		await dialog.getByRole('button', { name: 'Choisir la musique de ZeratoR' }).click();
		await dialog.getByText('zerator.mp3').waitFor({ timeout: 5000 });
		await pickNext(files.squeezie);
		await dialog.getByRole('button', { name: 'Choisir la musique de Squeezie' }).click();
		await dialog.getByText('squeezie.ogg').waitFor({ timeout: 5000 });
		check('chaque star affiche sa musique', true);
		check('sans musique de liste, la troisième est indiquée sans musique', await dialog.locator('[data-login="gotaga"]').getByText('Pas de musique').isVisible());

		await pickNext(files.liste);
		await dialog.getByRole('button', { name: 'Choisir une musique' }).click();
		await dialog.getByText('liste.wav').waitFor({ timeout: 5000 });
		check('avec une musique de liste, elle prend le relais', await dialog.locator('[data-login="gotaga"]').getByText('Musique de la liste').isVisible());
		await dialog.getByLabel('Durée (s)').fill('1');

		console.log('\n    Écouter avant d\'enregistrer');
		const listen = dialog.getByRole('button', { name: 'Écouter : ZeratoR' });
		await listen.click();
		await dialog.getByRole('button', { name: "Arrêter l'écoute : ZeratoR" }).waitFor({ timeout: 5000 });
		check("l'écoute démarre", true);
		await shot('t1-regle-musiques');
		await dialog.getByRole('button', { name: 'Écouter : Squeezie' }).click();
		await dialog.getByRole('button', { name: "Arrêter l'écoute : Squeezie" }).waitFor({ timeout: 5000 });
		check('une seule écoute à la fois', await dialog.getByRole('button', { name: 'Écouter : ZeratoR' }).isVisible());
		await listen.waitFor({ timeout: 1000 });
		await dialog.getByRole('button', { name: 'Écouter : Squeezie' }).waitFor({ timeout: 6000 });
		check("l'écoute s'arrête à la fin du fichier", true);

		await dialog.getByRole('button', { name: 'Enregistrer' }).click();
		await dialog.waitFor({ state: 'detached' });
		const card = page.getByRole('region', { name: 'Règle Stars' });
		await card.waitFor();
		check('la carte annonce les musiques', await card.getByText('3 musiques').isVisible());
		const savedRule = JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8')).alertRules[0];
		check('musiques enregistrées sur le disque', savedRule.personalSounds.zerator.path === files.zerator && savedRule.personalSounds.squeezie.path === files.squeezie && savedRule.soundPath === files.liste);
		await sleep(400);
		await shot('t2-carte-musiques');

		console.log("\n[2] Dans OBS : le son doit partir dans le stream");
		const { currentProgramSceneName: scene } = await obs.call('GetCurrentProgramScene');
		await clickTab('Événements');
		await page.getByRole('combobox', { name: 'Ajouter Alertes à une scène' }).click();
		await page.getByRole('option', { name: scene, exact: true }).click();
		await page.getByText('Le son part dans le stream et dans ton casque.').first().waitFor({ timeout: 6000 });
		const alertsInput = 'OBSControl - Alertes';
		check('le son de la source passe par OBS', (await obs.call('GetInputSettings', { inputName: alertsInput })).inputSettings.reroute_audio === true);
		check('avec écoute, pour que le streamer entende', (await obs.call('GetInputAudioMonitorType', { inputName: alertsInput })).monitorType === 'OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT');

		// Seulement pour le test : pas d'écoute, pour ne rien envoyer dans les enceintes de la machine.
		await obs.call('SetInputAudioMonitorType', { inputName: alertsInput, monitorType: 'OBS_MONITORING_TYPE_NONE' });
		if ((await obs.call('GetInputAudioMonitorType', { inputName: alertsInput })).monitorType !== 'OBS_MONITORING_TYPE_NONE') throw new Error("Écoute encore active : le test s'arrête pour ne pas faire de bruit.");
		await sleep(3500); // la source recharge sa page

		rmSync(join(sandbox, 'sinks', 'son.flv'), { force: true });
		const sink = startSink(19350, 'son.flv');
		await sleep(800);
		await obs.call('SetStreamServiceSettings', { streamServiceType: 'rtmp_custom', streamServiceSettings: { server: 'rtmp://127.0.0.1:19350/app', key: 'k', use_auth: false } });
		await obs.call('StartStream');
		await waitUntil('flux lancé', async () => (await obs.call('GetStreamStatus')).outputActive, 15_000);
		await sleep(1500);

		const test = async (id, login, wait = 2800) => {
			await rpc('bot.alertRules', { action: 'test', id, login });
			await sleep(wait);
		};

		console.log('\n[3] De vraies arrivées, chacune sa musique');
		for (const [login, name] of [['zerator', 'ZeratoR'], ['squeezie', 'Squeezie'], ['gotaga', 'Gotaga']]) {
			fake.chatters = [...fake.chatters, [login, name]];
			await waitUntil(`arrivée de ${name}`, () => overlay.alerts().some((alert) => alert.user === name));
			await sleep(2800);
		}
		const cue = (name) => overlay.alerts().find((alert) => alert.user === name)?.sound?.key;
		check('chacun reçoit sa musique', cue('ZeratoR') === `sound:${savedRule.id}:zerator` && cue('Squeezie') === `sound:${savedRule.id}:squeezie`, `${cue('ZeratoR')}, ${cue('Squeezie')}`);
		check('la troisième a la musique de la liste', cue('Gotaga') === `sound:${savedRule.id}`, cue('Gotaga'));
		check("le chemin des fichiers n'est pas envoyé aux overlays", !JSON.stringify(overlay.events).includes('sons'));

		console.log('\n[4] Tous les formats, le volume, et les vidéos');
		const formats = await rpc('bot.alertRules', {
			action: 'set',
			rule: {
				name: 'Formats',
				trigger: { type: 'viewer_joined', logins: ['fmt_m4a', 'fmt_flac', 'fmt_opus', 'fmt_aac', 'faible', 'fort'], onlyWhenLive: false, cooldownMin: 9999 },
				label: 'Test',
				message: '',
				chatMessage: '',
				mediaPath: '',
				durationSec: 1,
				personalSounds: { fmt_m4a: { path: files.m4a }, fmt_flac: { path: files.flac }, fmt_opus: { path: files.opus }, fmt_aac: { path: files.aac }, faible: { path: files.faible, volume: 25 }, fort: { path: files.fort, volume: 100 } },
			},
		});
		for (const login of ['fmt_m4a', 'fmt_flac', 'fmt_opus', 'fmt_aac', 'faible', 'fort']) await test(formats.id, login);

		const video = await rpc('bot.alertRules', { action: 'set', rule: { name: 'Vidéo seule', trigger: { type: 'chat_keyword', keywords: ['vidéo-seule'], permission: 'everyone', cooldownSec: 0 }, label: 'Test', message: '', chatMessage: '', mediaPath: clips.avecSon, durationSec: 2 } });
		await test(video.id);
		const covered = await rpc('bot.alertRules', { action: 'set', rule: { name: 'Vidéo et musique', trigger: { type: 'chat_keyword', keywords: ['vidéo-musique'], permission: 'everyone', cooldownSec: 0 }, label: 'Test', message: '', chatMessage: '', mediaPath: clips.couverte, soundPath: files.musiqueVideo, durationSec: 2 } });
		await test(covered.id);

		console.log('\n[5] Un événement avec sa musique');
		await rpc('bot.settings', { settings: { alerts: { follow: { mediaPath: '', durationSec: 2, soundPath: files.follow } } } });
		await rpc('bot.testAlert', { type: 'follow', user: 'Spectateur' });
		await sleep(2800);

		await obs.call('StopStream');
		await waitUntil('flux arrêté', async () => !(await obs.call('GetStreamStatus')).outputActive, 15_000);
		await sleep(1500);
		spawnSync('taskkill', ['/PID', String(sink.pid), '/T', '/F']);
		await sleep(400);

		const recorded = join(sandbox, 'sinks', 'son.flv');
		check('le flux a bien été reçu', existsSync(recorded) && statSync(recorded).size > 100_000, existsSync(recorded) ? `${statSync(recorded).size} octets` : 'absent');
		const level = (frequency) => {
			const { stderr } = spawnSync('ffmpeg', ['-hide_banner', '-i', recorded, '-vn', '-af', `bandpass=f=${frequency}:width_type=h:width=30,volumedetect`, '-f', 'null', '-'], { encoding: 'utf8' });
			const match = /max_volume: (-?[\d.]+) dB/.exec(stderr);
			return match ? Number(match[1]) : -Infinity;
		};
		const levels = Object.fromEntries(Object.entries(NOTES).map(([name, frequency]) => [name, level(frequency)]));
		console.log('    niveaux dans le flux reçu (dB) :', Object.entries(levels).map(([name, value]) => `${name} ${value}`).join(', '));
		const silence = levels.jamais;
		// Le début et la fin brusques des notes de test laissent un bruit de fond large, autour de -38 dB.
		check('une note jamais jouée reste au niveau du bruit de fond', silence < -30, `${silence} dB`);
		const heard = (name) => levels[name] > silence + 15;
		check('la musique de ZeratoR arrive dans le stream (mp3)', heard('zerator'), `${levels.zerator} dB`);
		check('celle de Squeezie aussi (ogg)', heard('squeezie'), `${levels.squeezie} dB`);
		check('la musique de la liste aussi (wav)', heard('liste'), `${levels.liste} dB`);
		check('format m4a lu par OBS', heard('m4a'), `${levels.m4a} dB`);
		check('format flac lu par OBS', heard('flac'), `${levels.flac} dB`);
		check('format opus lu par OBS', heard('opus'), `${levels.opus} dB`);
		check('format aac lu par OBS', heard('aac'), `${levels.aac} dB`);
		const gap = levels.fort - levels.faible;
		check('le volume de chaque star est respecté (25 % = 12 dB de moins)', Math.abs(gap - 12) < 3, `${gap.toFixed(1)} dB d'écart`);
		check("une vidéo sans musique garde son propre son", heard('video'), `${levels.video} dB`);
		check("avec une musique, c'est elle qu'on entend", heard('musiqueVideo') && !heard('videoCouverte'), `musique ${levels.musiqueVideo} dB, vidéo ${levels.videoCouverte} dB`);
		check("un événement joue sa musique", heard('follow'), `${levels.follow} dB`);

		console.log('\n[6] Durée : l\'alerte suit la musique, jusqu\'à la limite');
		await clickTab('Star tracker');
		const preview = page.frameLocator('iframe[title="Aperçu des alertes"]');
		await preview.locator('#stage').waitFor({ timeout: 6000 });
		await sleep(400);
		const timed = await rpc('bot.alertRules', { action: 'set', rule: { name: 'Durées', trigger: { type: 'viewer_joined', logins: ['longue', 'courte'], onlyWhenLive: false, cooldownMin: 9999 }, label: 'Durée', message: '', chatMessage: '', mediaPath: '', durationSec: 1, soundMaxSec: 3, personalSounds: { longue: { path: files.longue }, courte: { path: files.courte } } } });

		const shownFor = async (login) => {
			await rpc('bot.alertRules', { action: 'test', id: timed.id, login });
			await preview.locator('.alert').waitFor({ timeout: 4000 });
			const start = Date.now();
			await preview.locator('.alert').waitFor({ state: 'detached', timeout: 12_000 });
			return Date.now() - start;
		};
		const cut = await shownFor('longue');
		check("musique de 8 s, limite de 3 s : l'alerte dure 3 s", cut > 2600 && cut < 4200, `${cut} ms`);
		const sounding = await preview.locator('audio').count();
		check('la musique coupée s\'efface en fondu', sounding <= 1);
		await sleep(1000);
		check('puis disparaît', (await preview.locator('audio').count()) === 0);

		const short = await shownFor('courte');
		check("musique de 1 s, durée de 1 s : l'alerte dure 1 s", short > 700 && short < 2000, `${short} ms`);
		await rpc('bot.alertRules', { action: 'test', id: timed.id, login: 'longue' });
		await preview.locator('audio').waitFor({ state: 'attached', timeout: 4000 });
		check("l'aperçu dans l'application reste muet", (await preview.locator('audio').evaluate((audio) => audio.muted)) === true);
		await preview.locator('.alert').waitFor({ state: 'detached', timeout: 8000 });

		console.log('\n[7] Tester une star en particulier');
		const beforeAvatar = overlay.alerts().length;
		await card.getByRole('button', { name: "Tester l'alerte de Squeezie" }).click();
		await waitUntil('alerte de test', () => overlay.alerts().length === beforeAvatar + 1);
		check("un clic sur un avatar teste sa musique", overlay.alerts().at(-1).sound?.key === `sound:${savedRule.id}:squeezie` && overlay.alerts().at(-1).user === 'Squeezie');
		await sleep(2800);

		console.log('\n[8] Modifier et retirer');
		await card.getByRole('button', { name: 'Modifier' }).click();
		await dialog.waitFor();
		await dialog.getByRole('button', { name: 'Retirer la musique de ZeratoR' }).click();
		await dialog.getByRole('button', { name: 'Retirer gotaga' }).click();
		await dialog.getByRole('button', { name: 'Enregistrer' }).click();
		await dialog.waitFor({ state: 'detached' });
		await sleep(300);
		const edited = (await rpc('bot.alertRules')).find((entry) => entry.id === savedRule.id);
		check('la musique retirée disparaît', !edited.personalSounds.zerator && !!edited.personalSounds.squeezie);
		check('la personne retirée aussi', !edited.trigger.logins.includes('gotaga'));
		await rpc('bot.alertRules', { action: 'test', id: savedRule.id, login: 'zerator' });
		await sleep(300);
		check('ZeratoR retombe sur la musique de la liste', overlay.alerts().at(-1).sound?.key === `sound:${savedRule.id}`);

		console.log('\n[9] Sécurité');
		check('une clé inconnue ne sert rien', (await fetch(`${base}/overlay/media/sound%3Ainconnue`)).status === 404);
		check('un fichier de musique configuré est servi', (await fetch(`${base}/overlay/media/${encodeURIComponent(`sound:${savedRule.id}`)}`)).status === 200);
		await rpc('bot.alertRules', { action: 'set', rule: { id: savedRule.id, soundPath: join(soundsDir, 'texte.txt') } });
		check("un fichier qui n'est pas de la musique n'est jamais servi", (await fetch(`${base}/overlay/media/${encodeURIComponent(`sound:${savedRule.id}`)}`)).status === 404);
		const refused = await page.evaluate((path) => window.obscontrol.call('media.preview', { path }).then(() => 'accepté', (error) => error.message), join(soundsDir, 'texte.txt'));
		check("l'écoute refuse aussi ce fichier", refused.includes('Format'), refused.slice(0, 90));

		await cleanOverlays(obs);
		await obs.disconnect();
		overlay.stop();
	}

	if (scenario === 'trim') {
		// 10 s : une note grave pendant 5 s, puis une aiguë. Le passage choisi ne doit contenir que l'aiguë.
		const dir = join(sandbox, 'coupe');
		rmSync(dir, { recursive: true, force: true });
		mkdirSync(dir, { recursive: true });
		const source = join(dir, 'Ma chanson.m4a');
		const made = spawnSync('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'sine=frequency=500:sample_rate=48000:duration=5', '-f', 'lavfi', '-i', 'sine=frequency=1500:sample_rate=48000:duration=5', '-filter_complex', '[0][1]concat=n=2:v=0:a=1,volume=6dB', '-c:a', 'aac', source], { encoding: 'utf8' });
		if (made.status !== 0) throw new Error(made.stderr);
		await app.evaluate(({ dialog }, path) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [path] }); }, source);

		await splashGone();
		await nav('Alertes et widgets');
		await page.getByRole('button', { name: 'Créer ma liste de stars' }).click();
		const ruleDialog = page.getByRole('dialog', { name: 'Nouvelle liste' });
		await ruleDialog.getByLabel('Ajouter des personnes').fill('zerator');
		await ruleDialog.getByLabel('Ajouter des personnes').press('Enter');
		await ruleDialog.getByRole('button', { name: 'Choisir la musique de zerator' }).click();

		const trim = page.getByRole('dialog', { name: 'Choisir le passage' });
		await trim.getByTestId('waveform').waitFor({ timeout: 10_000 });
		check("le fichier m4a est lu, sa forme d'onde s'affiche", true);
		await trim.getByLabel('Début (s)').fill('6');
		await trim.getByLabel('Début (s)').press('Enter');
		await trim.getByLabel('Fin (s)').fill('8');
		await trim.getByLabel('Fin (s)').press('Enter');
		await trim.getByText(/Passage de 2,0 s/).waitFor({ timeout: 3000 });
		await trim.getByRole('button', { name: 'Écouter le passage' }).click();
		await trim.getByRole('button', { name: 'Arrêter le passage' }).waitFor({ timeout: 3000 });
		check("le passage s'écoute", true);
		await sleep(500);
		await shot('u1-choisir-le-passage');
		await trim.getByRole('button', { name: 'Valider' }).click();
		await trim.waitFor({ state: 'detached', timeout: 5000 });
		await ruleDialog.getByText('ma-chanson.wav').waitFor({ timeout: 3000 });
		await ruleDialog.getByRole('button', { name: 'Enregistrer' }).click();
		await ruleDialog.waitFor({ state: 'detached' });

		const saved = JSON.parse(readFileSync(join(dataDir, 'bot.json'), 'utf8')).alertRules[0];
		const clip = saved.personalSounds.zerator.path;
		check("le passage est gardé dans le dossier de l'application", clip.startsWith(join(dataDir, 'media')), clip);
		rmSync(source);
		check("l'original supprimé, la copie reste", !existsSync(source) && existsSync(clip));
		const wav = readFileSync(clip);
		const channels = wav.readUInt16LE(22);
		const rate = wav.readUInt32LE(24);
		const dataStart = wav.indexOf('data') + 8;
		const frames = (wav.length - dataStart) / (2 * channels);
		check('le passage dure 2 s', Math.abs(frames / rate - 2) < 0.05, `${(frames / rate).toFixed(2)} s`);
		// Fréquence au milieu du passage : passages par zéro, montants, sur une demi-seconde.
		let crossings = 0;
		let previous = 0;
		const from = Math.floor(frames / 4);
		for (let frame = from; frame < from + Math.floor(rate / 2); frame++) {
			const value = wav.readInt16LE(dataStart + frame * 2 * channels);
			if (previous < 0 && value >= 0) crossings++;
			previous = value;
		}
		check("c'est bien le passage choisi, la note aiguë", Math.abs(crossings * 2 - 1500) < 30, `${crossings * 2} Hz`);
		const info = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'));
		const served = await fetch(`http://127.0.0.1:${info.port}/overlay/media/${encodeURIComponent(`sound:${saved.id}:zerator`)}`);
		check("l'alerte joue toujours la musique", served.status === 200 && (served.headers.get('content-type') ?? '').startsWith('audio/wav'));
	}

	if (scenario === 'chat') {
		await splashGone();
		await waitObs();
		await rpc('settings.setAnthropicKey', { key: 'sk-ant-test-1234567890abcdef' });
		await nav('Claude');
		const box = page.getByRole('textbox', { name: 'Message pour Claude' });
		await waitUntil('chat prêt', () => box.isEnabled(), 6000);
		const main = page.locator('main');
		const assistant = page.getByTestId('assistant-message');
		const send = async (text) => {
			await box.fill(text);
			await box.press('Enter');
		};
		const idle = () => page.getByRole('button', { name: 'Envoyer' }).waitFor({ timeout: 20_000 });

		console.log('[1] Question, outil en lecture seule, réponse mise en forme');
		fakeClaude.tool('obs_status');
		fakeClaude.text('Tout va **bien**. Regarde `obs_status` :\n```\nligne de code\n```\n<img src=x onerror="document.title=1">');
		await send('Où en est OBS ?');
		await assistant.getByText('ligne de code').waitFor({ timeout: 20_000 });
		await idle();
		check('le message envoyé est affiché', await main.getByText('Où en est OBS ?').isVisible());
		const statusCard = page.locator('details', { hasText: 'obs_status' });
		check("l'outil apparaît, terminé, sans validation", await statusCard.getByLabel('Terminé').isVisible());
		check('gras et code mis en forme', (await assistant.locator('b').first().textContent()) === 'bien' && (await assistant.locator('code').first().textContent()) === 'obs_status' && (await assistant.locator('pre').first().textContent()) === 'ligne de code');
		check('du HTML dans une réponse reste du texte', (await assistant.locator('img').count()) === 0 && (await assistant.first().innerText()).includes('<img src=x'));
		const toolResult = fakeClaude.requests[1].body.messages.at(-1).content[0];
		check("le vrai résultat d'OBS est renvoyé à Claude", toolResult.type === 'tool_result' && String(JSON.stringify(toolResult.content)).includes('31.1.0'), JSON.stringify(toolResult.content).slice(0, 80));
		check("un outil se déplie pour voir le détail", (await statusCard.evaluate((element) => element.open)) === false);
		await statusCard.locator('summary').click();
		await sleep(150);
		await shot('n1-claude-reponse');
		await statusCard.locator('summary').click();

		console.log('\n[2] Capture de la sortie, renvoyée en image');
		fakeClaude.tool('obs_screenshot');
		fakeClaude.text('Voilà ce que voient tes spectateurs.');
		await send('Montre-moi la sortie');
		await assistant.getByText('Voilà ce que voient').waitFor({ timeout: 20_000 });
		await idle();
		const capture = page.getByAltText('Capture renvoyée par OBS');
		await capture.waitFor({ timeout: 5000 });
		const width = await capture.evaluate((image) => image.naturalWidth);
		check("l'image s'affiche (autorisée par la politique de sécurité)", width > 0, `${width} px de large`);
		await sleep(150);
		await shot('n2-claude-capture');

		console.log('\n[3] Action sensible refusée');
		fakeClaude.tool('obs_stream_start');
		fakeClaude.text("D'accord, je ne lance rien.");
		await send('Lance le direct');
		const approval = page.getByRole('group', { name: /^Validation/ }).last();
		await approval.waitFor({ timeout: 20_000 });
		await sleep(150);
		await shot('n3-claude-validation');
		check('la validation est demandée', (await approval.getByRole('button', { name: 'Autoriser' }).isVisible()) && (await approval.getByRole('button', { name: 'Refuser' }).isVisible()));
		check("rien n'est lancé en attendant", (await rpc('dashboard.snapshot')).stream.outputActive === false);
		await approval.getByRole('button', { name: 'Refuser' }).click();
		await assistant.getByText('je ne lance rien').waitFor({ timeout: 20_000 });
		await idle();
		check('le refus est affiché', await approval.getByText('Refusé').isVisible());
		check("le direct n'a pas été lancé", (await rpc('dashboard.snapshot')).stream.outputActive === false);
		check('Claude reçoit le refus', JSON.stringify(fakeClaude.requests.at(-1).body.messages.at(-1).content[0]).toLowerCase().includes('refus'));

		console.log('\n[4] Action sensible autorisée');
		fakeClaude.tool('bot_say', { message: 'bonjour' });
		fakeClaude.text('Il faut connecter ta chaîne.');
		await send('Dis bonjour dans le chat');
		const secondApproval = page.getByRole('group', { name: /^Validation/ }).last();
		await secondApproval.getByRole('button', { name: 'Autoriser' }).waitFor({ timeout: 20_000 });
		await secondApproval.getByRole('button', { name: 'Autoriser' }).click();
		await assistant.getByText('Il faut connecter').waitFor({ timeout: 20_000 });
		await idle();
		const sayCard = page.locator('details', { hasText: 'bot_say' }).last();
		check("autorisé : l'outil s'exécute, et son échec se voit", await sayCard.getByLabel('Échec').isVisible());

		console.log('\n[5] Sans validation, si on le choisit');
		await toggle(main, 'Ne pas demander de validation').click();
		await waitUntil('réglage enregistré', () => JSON.parse(readFileSync(join(dataDir, 'config.json'), 'utf8')).chat.autonomy === 'auto');
		const approvalsBefore = await page.getByRole('group', { name: /^Validation/ }).count();
		fakeClaude.tool('bot_say', { message: 'bonjour' });
		fakeClaude.text('Fait sans demander.');
		await send('Redis bonjour');
		await assistant.getByText('Fait sans demander').waitFor({ timeout: 20_000 });
		await idle();
		check('aucune validation demandée', (await page.getByRole('group', { name: /^Validation/ }).count()) === approvalsBefore);
		await toggle(main, 'Ne pas demander de validation').click();

		console.log('\n[6] Arrêter une réponse en cours');
		fakeClaude.text('mot '.repeat(400), { chunkDelayMs: 60 });
		await send('Raconte une longue histoire');
		const stop = page.getByRole('button', { name: 'Arrêter' });
		await stop.waitFor({ timeout: 10_000 });
		await assistant.getByText(/mot mot/).waitFor({ timeout: 10_000 });
		await stop.click();
		await idle();
		check('la réponse s\'arrête, on peut réécrire', (await rpc('chat.status')).busy === false);

		console.log('\n[7] Clé refusée');
		fakeClaude.fail(401, 'invalid x-api-key');
		await send('Encore une question');
		await main.getByRole('alert').last().waitFor({ timeout: 15_000 });
		await idle();
		await sleep(150);
		await shot('n4-claude-erreur');
		const errorText = await main.getByRole('alert').last().innerText();
		check("l'erreur est expliquée", /clé/i.test(errorText), errorText);

		console.log('\n[8] Nouvelle conversation et suggestions');
		await page.getByRole('button', { name: 'Nouvelle conversation' }).click();
		await sleep(250);
		check('la conversation est vidée', (await assistant.count()) === 0);
		const requestsBefore = fakeClaude.requests.length;
		fakeClaude.text('Point complet : tout est prêt.');
		await page.getByRole('button', { name: 'Fais-moi un point complet avant mon live' }).click();
		await assistant.getByText('Point complet').waitFor({ timeout: 20_000 });
		await idle();
		check('une suggestion envoie sa question', fakeClaude.requests.length === requestsBefore + 1);
		check('la nouvelle conversation repart de zéro', fakeClaude.requests.at(-1).body.messages.length === 1);

		console.log('\n[9] La conversation survit à un changement de page');
		await nav('Direct');
		await sleep(250);
		await nav('Claude');
		await sleep(250);
		check('toujours là', await assistant.getByText('Point complet').isVisible());

		await rpc('settings.setAnthropicKey', { key: '' });
		// Le SDK officiel transmet la clé dans cet en-tête depuis sa version 1.
		check('la clé envoyée à la fausse API est bien celle saisie', fakeClaude.requests[0].headers.authorization === 'Bearer sk-ant-test-1234567890abcdef');
		check("la clé n'apparaît jamais à l'écran", !(await page.locator('body').innerText()).includes('sk-ant-test'));
	}

	if (scenario === 'packaged') {
		await splashGone();
		await waitObs();
		check("l'application empaquetée se connecte à OBS", true);
		await page.getByRole('region', { name: 'Scènes' }).getByRole('button').first().waitFor({ timeout: 20_000 });
		check('tableau de bord', true);
		const fontOk = await page.evaluate(async () => {
			await document.fonts.ready;
			return document.fonts.check('13px Geist') && [...document.fonts].some((font) => font.family.includes('Geist') && font.status === 'loaded');
		});
		check('police embarquée chargée', fontOk);

		const status = await rpc('setup.status');
		check('plugin trouvé dans les ressources', status.plugin.available === true);
		check('plugin chargé dans OBS', status.plugin.loaded === true);
		const encoders = await rpc('multistream.encoders');
		check('API du plugin joignable', encoders.video.length > 0);

		await nav('Réglages');
		await page.getByRole('heading', { name: 'Réglages' }).waitFor();
		await sleep(600);
		await shot('m-empaquetee-reglages');
		await nav('Alertes et widgets');
		await sleep(800);
		await shot('m-empaquetee-alertes');
		const selected = await page.evaluate(() => getSelection()?.toString() ?? '');
		check('aucun texte sélectionné par accident', selected === '', selected);
		check("l'aperçu de l'overlay se charge sous la politique de sécurité", await page.frameLocator('iframe[title="Aperçu des alertes"]').locator('#stage').count().then((n) => n === 1));
		// Écoute d'une musique : elle doit aussi passer la politique de sécurité de l'application empaquetée.
		const noteFile = join(sandbox, 'note-empaquetee.mp3');
		spawnSync('ffmpeg', ['-y', '-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=1', noteFile]);
		await app.evaluate(({ dialog }, path) => { dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [path] }); }, noteFile);
		await page.getByRole('button', { name: 'Créer ma liste de stars' }).click();
		const packagedDialog = page.getByRole('dialog');
		await packagedDialog.getByRole('button', { name: 'Choisir une musique' }).click();
		await packagedDialog.getByRole('button', { name: 'Écouter : Musique de la liste' }).click();
		await packagedDialog.getByRole('button', { name: "Arrêter l'écoute : Musique de la liste" }).waitFor({ timeout: 5000 });
		check("l'écoute fonctionne sous la politique de sécurité", true);
		await packagedDialog.getByRole('button', { name: 'Annuler' }).click();

		const { Client } = await import(pathToFileURL(join(root, 'packages', 'mcp-server', 'node_modules', '@modelcontextprotocol', 'sdk', 'dist', 'esm', 'client', 'index.js')).href);
		const { StdioClientTransport } = await import(pathToFileURL(join(root, 'packages', 'mcp-server', 'node_modules', '@modelcontextprotocol', 'sdk', 'dist', 'esm', 'client', 'stdio.js')).href);
		const client = new Client({ name: 'test', version: '1.0.0' });
		await client.connect(
			new StdioClientTransport({
				command: packagedExe,
				args: [join(dirname(packagedExe), 'resources', 'mcp', 'obscontrol-mcp.cjs')],
				env: { ...process.env, ELECTRON_RUN_AS_NODE: '1', OBS_WS_URL: 'ws://127.0.0.1:4466', OBS_WS_PASSWORD: 'sandbox-password', OBSCONTROL_DATA_DIR: dataDir },
				stderr: 'ignore',
			}),
		);
		const { tools } = await client.listTools();
		check('le serveur MCP embarqué tourne sans Node installé', tools.length > 50, `${tools.length} outils`);
		const result = await client.callTool({ name: 'obs_status', arguments: {} });
		check('et il atteint OBS', !result.isError && JSON.parse(result.content[0].text).version.obs === '31.1.0');
		const bridge = await client.callTool({ name: 'bot_status', arguments: {} });
		check("et il joint l'application par l'API locale", !bridge.isError, bridge.content[0].text.slice(0, 80).replace(/\s+/g, ' '));
		await client.close();
	}

	if (scenario === 'overlay') {
		await splashGone();
		await waitObs();
		const info = JSON.parse(readFileSync(join(dataDir, 'local-api.json'), 'utf8'));
		const base = `http://127.0.0.1:${info.port}`;

		console.log("[1] Texte de spectateur malveillant dans la page d'alerte");
		const opened = app.waitForEvent('window');
		await app.evaluate(({ BrowserWindow }, url) => {
			const win = new BrowserWindow({ width: 1280, height: 720, x: -3000, y: 0, show: true, focusable: false });
			void win.loadURL(url);
		}, `${base}/overlay/alerts`);
		const overlayPage = await opened;
		await overlayPage.waitForLoadState();
		await sleep(600);
		const payload = '<img src=x onerror="document.title=1">';
		await rpc('bot.testAlert', { type: 'raid', user: payload, amount: 42 });
		await overlayPage.waitForSelector('.alert .name', { timeout: 6000 });
		check('texte affiché tel quel, sans interprétation HTML', (await overlayPage.locator('.alert .name').textContent()) === payload && (await overlayPage.locator('.alert .name img').count()) === 0);
		await overlayPage.close();

		console.log('\n[2] Vraie alerte rendue DANS OBS par une source navigateur');
		const obs = await obsDirect();
		await cleanOverlays(obs);
		const { scenes } = await rpc('dashboard.snapshot');
		const scene = scenes[0];
		await rpc('obs.setScene', { scene });
		const videos = process.env.OBSCONTROL_ALERT_VIDEO;
		if (videos) {
			const current = await rpc('bot.settings');
			await rpc('bot.settings', { settings: { alerts: { ...current.alerts, raid: { mediaPath: videos, durationSec: 5 } } } });
			const media = await fetch(`${base}/overlay/media/raid`, { headers: { range: 'bytes=0-99' } });
			check("la vidéo configurée est servie, par plages d'octets", media.status === 206 && (await media.arrayBuffer()).byteLength === 100);
		}
		await rpc('overlay.add', { scene, kind: 'alerts' });
		await sleep(3500); // chargement de la source navigateur dans OBS
		if (scenes[1]) {
			await rpc('overlay.add', { scene: scenes[1], kind: 'alerts' });
			const { sceneItems } = await obs.call('GetSceneItemList', { sceneName: scenes[1] });
			check("la même source s'ajoute à une deuxième scène", sceneItems.some((item) => item.sourceName === 'OBSControl - Alertes'));
		}

		const before = await captureObs(obs, scene, 'l-avant-alerte');
		await rpc('bot.testAlert', { type: 'raid', user: 'Pilote_Production', amount: 42 });
		await sleep(2200);
		const during = await captureObs(obs, scene, 'l-alerte-dans-obs');
		check("l'alerte s'affiche réellement dans la sortie d'OBS", Math.abs(during - before) / before >= 0.02, `capture ${before} puis ${during} octets`);

		console.log('\n[3] Une source supprimée, encore gardée en mémoire par une scène non affichée');
		if (scenes[1]) {
			await obs.call('RemoveInput', { inputName: 'OBSControl - Alertes' });
			await sleep(300);
			const { inputs } = await obs.call('GetInputList', { inputKind: 'browser_source' });
			console.log(`    encore listée par OBS : ${inputs.some((input) => input.inputName === 'OBSControl - Alertes')}`);
			const target = scenes.find((name, index) => index > 1) ?? scene;
			await rpc('overlay.add', { scene: target, kind: 'alerts' });
			const { sceneItems } = await obs.call('GetSceneItemList', { sceneName: target });
			check("l'ajout fonctionne quand même", sceneItems.some((item) => item.sourceName.startsWith('OBSControl - Alertes')), sceneItems.map((item) => item.sourceName).join(', '));
		}
		await cleanOverlays(obs);
		await obs.disconnect();
	}

	console.log(`\nErreurs de console : ${consoleErrors.length}`);
	for (const error of consoleErrors.slice(0, 10)) console.log('   ', error.slice(0, 220));
	check('aucune erreur dans la console', consoleErrors.length === 0);
} catch (error) {
	failures++;
	console.error('ÉCHEC DU SCÉNARIO :', error.message?.slice(0, 900));
	await shot('zz-echec').catch(() => {});
	console.log(`Erreurs de console : ${consoleErrors.slice(0, 6).join(' | ').slice(0, 800)}`);
} finally {
	await app.close().catch(() => {});
	fake?.close();
	fakeClaude?.close();
}

console.log(`\n${failures === 0 ? 'TOUT EST OK' : `${failures} ÉCHEC(S)`}  (captures : ${shots})`);
process.exit(failures === 0 ? 0 : 1);
