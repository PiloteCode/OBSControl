// Processus principal : fenêtre, icône de zone de notification, et assemblage des services.
import { join } from 'node:path';
import { appDataDir, BotRuntime, Helix, ObsConnection, resolveAlertMedia, TwitchAuth, type AppBridge } from '@obscontrol/core';
import { app, BrowserWindow, dialog, ipcMain, Menu, nativeImage, shell, Tray } from 'electron';
import type { ChatEvent, LogEntry } from '../shared/types.js';
import { askBotAi } from './bot-ai.js';
import { ChatService } from './chat.js';
import { LocalServer } from './local-server.js';
import { MediaLibrary, soundsInUse } from './media-library.js';
import { createRpc } from './rpc.js';
import { repairOverlayUrls, upgradeAlertsSourceAudio } from './overlay-sources.js';
import { writeLaunchConfig } from './setup.js';
import { Store } from './store.js';
import { YouTubeService } from './youtube.js';

const ICON_PATH = join(__dirname, '../../build/icon.png');

let mainWindow: BrowserWindow | null = null;
let tray: Tray | null = null;
let quitting = false;

// Le profil Chromium reste à part de nos fichiers de configuration.
app.setName('OBSControl');
app.setPath('userData', join(appDataDir(), 'electron'));

if (!app.requestSingleInstanceLock()) {
	app.quit();
} else {
	app.on('second-instance', () => showWindow());
	app.whenReady().then(start);
}

function send(channel: string, payload: unknown): void {
	if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, payload);
}

function showWindow(): void {
	if (!mainWindow) return;
	if (mainWindow.isMinimized()) mainWindow.restore();
	mainWindow.show();
	mainWindow.focus();
}

function createWindow(): void {
	mainWindow = new BrowserWindow({
		width: 1440,
		height: 900,
		minWidth: 1100,
		minHeight: 700,
		show: false,
		backgroundColor: '#09090b',
		autoHideMenuBar: true,
		title: 'OBSControl',
		// La barre de titre disparaît : ses boutons restent, posés sur l'interface.
		titleBarStyle: 'hidden',
		titleBarOverlay: { color: '#09090b', symbolColor: '#a1a1aa', height: 36 },
		icon: ICON_PATH,
		webPreferences: {
			preload: join(__dirname, '../preload/index.cjs'),
			contextIsolation: true,
			sandbox: true,
			nodeIntegration: false,
		},
	});
	mainWindow.setMenu(null);
	mainWindow.once('ready-to-show', () => {
		if (process.env.OBSCONTROL_E2E === '1') {
			// Tests pilotés : la fenêtre doit s'afficher pour être rendue, sans gêner l'écran de l'utilisateur.
			mainWindow?.setPosition(-3000, 0);
			mainWindow?.showInactive();
		} else {
			mainWindow?.show();
		}
	});

	// L'interface ne navigue jamais ailleurs : les liens externes partent dans le navigateur.
	mainWindow.webContents.setWindowOpenHandler(({ url }) => {
		if (/^https?:\/\//.test(url)) void shell.openExternal(url);
		return { action: 'deny' };
	});
	mainWindow.webContents.on('will-navigate', (event, url) => {
		if (url !== mainWindow?.webContents.getURL()) event.preventDefault();
	});

	// Fermer la fenêtre garde le bot actif : l'application reste dans la zone de notification.
	mainWindow.on('close', (event) => {
		if (!quitting && tray) {
			event.preventDefault();
			mainWindow?.hide();
		}
	});

	if (process.env.ELECTRON_RENDERER_URL) void mainWindow.loadURL(process.env.ELECTRON_RENDERER_URL);
	else void mainWindow.loadFile(join(__dirname, '../renderer/index.html'));
}

function createTray(): void {
	tray = new Tray(nativeImage.createFromPath(ICON_PATH).resize({ width: 16, height: 16, quality: 'best' }));
	tray.setToolTip('OBSControl');
	tray.setContextMenu(
		Menu.buildFromTemplate([
			{ label: 'Ouvrir OBSControl', click: showWindow },
			{ type: 'separator' },
			{
				label: 'Quitter',
				click: () => {
					quitting = true;
					app.quit();
				},
			},
		]),
	);
	tray.on('click', showWindow);
}

async function start(): Promise<void> {
	const store = new Store();
	const obs = new ObsConnection({ autoReconnect: true });

	// Tests pilotés uniquement : tout le trafic Twitch part vers un faux serveur local.
	const testMode = process.env.OBSCONTROL_E2E === '1';
	const fakeTwitch = testMode ? process.env.OBSCONTROL_E2E_TWITCH : undefined;
	const openExternal = (url: string) => {
		if (!testMode) void shell.openExternal(url);
	};

	const clientId = () => store.settings.twitchClientId;
	const twitchAuth = new TwitchAuth(clientId, fakeTwitch ? { idBaseUrl: `${fakeTwitch}/oauth2`, helixBaseUrl: `${fakeTwitch}/helix` } : {});
	const helix = new Helix(clientId, twitchAuth, store, fakeTwitch ? `${fakeTwitch}/helix` : undefined);

	const bot = new BotRuntime({
		helix,
		accounts: store,
		obs,
		loadSettings: () => store.loadBotSettings(),
		saveSettings: (settings) => store.saveBotSettings(settings),
		askAi: (request) => askBotAi(store.secrets().anthropicKey, request),
		eventSubUrl: testMode ? process.env.OBSCONTROL_E2E_EVENTSUB : undefined,
		presencePollMs: testMode && process.env.OBSCONTROL_E2E_PRESENCE_MS ? Number(process.env.OBSCONTROL_E2E_PRESENCE_MS) : undefined,
	});

	const youtube = new YouTubeService(store, openExternal);

	// Le chat de l'application appelle les méthodes directement, sans passer par HTTP.
	let rpc: Record<string, (params: unknown) => unknown> = {};
	const directBridge: AppBridge = {
		call: async <T,>(method: string, params?: unknown) => {
			const handler = rpc[method];
			if (!handler) throw new Error(`Méthode inconnue : ${method}`);
			return (await handler(params)) as T;
		},
	};

	const chat = new ChatService({
		store,
		obs,
		app: directBridge,
		emit: (event: ChatEvent) => send('chat:event', event),
	});

	const server = new LocalServer({
		rpc: (method, params) => directBridge.call(method, params),
		alertMedia: (key) => resolveAlertMedia(bot.engine.settings, key),
		widget: (id) => bot.engine.settings.widgets.find((widget) => widget.id === id) ?? null,
		initialEvents: () => [{ event: 'presence', data: { present: bot.presentStars() } }],
	});
	await server.start();

	// Les copies de musiques que plus rien n'utilise sont supprimées au démarrage, quand aucune édition n'est en cours.
	const library = new MediaLibrary(join(appDataDir(), 'media'));
	try {
		library.prune(soundsInUse(bot.engine.settings));
	} catch {
		// Un fichier verrouillé sera supprimé au prochain démarrage.
	}

	rpc = createRpc({
		store,
		obs,
		helix,
		twitchAuth,
		bot,
		chat,
		youtube,
		server,
		library,
		openExternal,
		pickFile: async (filters) => {
			const result = await dialog.showOpenDialog({ properties: ['openFile'], filters });
			return result.canceled ? null : (result.filePaths[0] ?? null);
		},
	});

	ipcMain.handle('rpc', async (_event, method: string, params: unknown) => {
		const handler = rpc[method];
		if (!handler) throw new Error(`Méthode inconnue : ${method}`);
		return handler(params);
	});

	// Événements vers l'interface et les overlays.
	obs.on('state', (state) => {
		send('obs:state', { state, error: obs.lastError });
		if (state !== 'connected') return;
		const log = (message: string) => send('bot:log', { at: Date.now(), level: 'info', message } satisfies LogEntry);
		repairOverlayUrls(obs, server.port)
			.then((names) => {
				if (names.length > 0) log(`Overlays rebranchés sur le nouveau port : ${names.join(', ')}`);
			})
			.catch(() => {});
		if (!store.settings.overlayAudioReady) {
			upgradeAlertsSourceAudio(obs)
				.then((mode) => {
					store.settings.overlayAudioReady = true;
					store.saveSettings();
					if (mode === 'obs') log("Le son des alertes passe maintenant par OBS : il arrive dans le stream et dans ton casque.");
					if (mode === 'desktop') log("Le son des alertes passe par Windows : ta capture de l'audio du bureau l'envoie au stream.");
				})
				.catch(() => {});
		}
	});
	obs.on('vendor', (type, data) => send('obs:vendor', { type, data }));
	obs.on('event', (event) => send('obs:event', { type: event.type }));
	bot.on('status', (status) => send('bot:status', status));
	bot.on('accounts', () => send('bot:accounts', null));
	bot.on('chat', (message) => {
		send('bot:chat', message);
		server.broadcast('chat', { displayName: message.displayName, text: message.text, color: message.color });
	});
	bot.on('alert', (alert) => server.broadcast('alert', alert));
	bot.on('presence', (present) => {
		send('bot:presence', present);
		server.broadcast('presence', { present });
	});
	bot.on('log', (level: LogEntry['level'], message: string) => send('bot:log', { at: Date.now(), level, message } satisfies LogEntry));

	createTray();
	createWindow();
	obs.startInBackground();
	writeLaunchConfig(store.settings.launchWithObs);

	// Le bot repart seul si un compte est déjà connecté.
	if (store.get('broadcaster')) {
		bot.start().catch((error) => send('bot:log', { at: Date.now(), level: 'error', message: error instanceof Error ? error.message : String(error) } satisfies LogEntry));
	}

	app.on('before-quit', () => {
		quitting = true;
		bot.stop();
		chat.stop();
		server.stop();
		void obs.disconnect();
	});
}

app.on('window-all-closed', () => {
	// Rien à faire : l'application vit dans la zone de notification jusqu'à « Quitter ».
});
