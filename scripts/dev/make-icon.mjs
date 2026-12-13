#!/usr/bin/env node
// Génère l'icône de l'application (apps/desktop/build/icon.png) en dessinant le SVG de la marque avec Electron.
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { _electron as electron } from 'playwright-core';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const desktop = join(root, 'apps', 'desktop');
const dataDir = process.env.OBSCONTROL_DATA_DIR ?? join(process.env.TEMP ?? root, 'obscontrol-icon');

const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
<rect width="512" height="512" rx="112" fill="#ff7a2b"/>
<g transform="translate(64 64) scale(16)" fill="none" stroke="#1a0d04" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">
<path d="M16.247 7.761a6 6 0 0 1 0 8.478"/><path d="M19.075 4.933a10 10 0 0 1 0 14.134"/><path d="M4.925 19.067a10 10 0 0 1 0-14.134"/><path d="M7.753 16.239a6 6 0 0 1 0-8.478"/><circle cx="12" cy="12" r="2"/>
</g></svg>`;
const html = `<!doctype html><html><body style="margin:0;background:transparent">${svg}</body></html>`;

const app = await electron.launch({
	executablePath: join(desktop, 'node_modules', 'electron', 'dist', 'electron.exe'),
	args: [desktop],
	cwd: desktop,
	env: { ...process.env, OBSCONTROL_E2E: '1', OBSCONTROL_DATA_DIR: dataDir, OBS_WS_URL: 'ws://127.0.0.1:1' },
});
try {
	const png = await app.evaluate(async ({ BrowserWindow }, content) => {
		const win = new BrowserWindow({ width: 512, height: 512, useContentSize: true, frame: false, transparent: true, x: -3000, y: 0, show: true });
		await win.loadURL(`data:text/html;charset=utf-8,${encodeURIComponent(content)}`);
		await new Promise((r) => setTimeout(r, 300));
		const image = await win.webContents.capturePage();
		win.destroy();
		return image.resize({ width: 512, height: 512, quality: 'best' }).toPNG().toString('base64');
	}, html);
	const target = join(desktop, 'build', 'icon.png');
	mkdirSync(dirname(target), { recursive: true });
	writeFileSync(target, Buffer.from(png, 'base64'));
	console.log(`Icône écrite : ${target}`);
} finally {
	await app.close();
}
