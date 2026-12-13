// Serveur local : API pour le serveur MCP (jeton obligatoire) et overlays pour OBS.
import { randomBytes } from 'node:crypto';
import { createReadStream, existsSync, mkdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { dirname, extname } from 'node:path';
import { localApiInfoPath, renderWidgetPage, type CustomWidget } from '@obscontrol/core';
import { ALERTS_PAGE, CHAT_PAGE } from './overlays.js';

const PREFERRED_PORT = 47800;
const MAX_BODY_BYTES = 1024 * 1024;
/** Le serveur MCP n'accède qu'à ces familles de méthodes : pas aux réglages ni aux secrets. */
const MCP_METHOD_PREFIXES = ['twitch.', 'youtube.', 'bot.'];

const MEDIA_TYPES: Record<string, string> = {
	'.webm': 'video/webm',
	'.mp4': 'video/mp4',
	'.mov': 'video/quicktime',
	'.png': 'image/png',
	'.jpg': 'image/jpeg',
	'.jpeg': 'image/jpeg',
	'.gif': 'image/gif',
	'.webp': 'image/webp',
	'.mp3': 'audio/mpeg',
	'.wav': 'audio/wav',
	'.ogg': 'audio/ogg',
	'.opus': 'audio/ogg',
	'.m4a': 'audio/mp4',
	'.aac': 'audio/aac',
	'.flac': 'audio/flac',
};

export interface LocalServerOptions {
	rpc: (method: string, params: unknown) => Promise<unknown>;
	/** Fichier média configuré pour cette alerte. Seuls ces fichiers sont servis. */
	alertMedia: (key: string) => string | null;
	widget: (id: string) => CustomWidget | null;
	/** Événements envoyés à chaque overlay qui se connecte, pour qu'il démarre à jour. */
	initialEvents: () => { event: string; data: unknown }[];
}

function readBody(req: IncomingMessage): Promise<string> {
	return new Promise((resolve, reject) => {
		let size = 0;
		const chunks: Buffer[] = [];
		req.on('data', (chunk: Buffer) => {
			size += chunk.length;
			if (size > MAX_BODY_BYTES) {
				reject(new Error('Requête trop volumineuse.'));
				req.destroy();
				return;
			}
			chunks.push(chunk);
		});
		req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
		req.on('error', reject);
	});
}

function send(res: ServerResponse, status: number, body: string, type = 'application/json'): void {
	res.writeHead(status, { 'content-type': `${type}; charset=utf-8`, 'cache-control': 'no-store' });
	res.end(body);
}

/** Vrai si la méthode est accessible depuis le serveur MCP. */
export function isMcpMethodAllowed(method: string): boolean {
	return MCP_METHOD_PREFIXES.some((prefix) => method.startsWith(prefix));
}

export class LocalServer {
	private server: Server | null = null;
	private readonly token = randomBytes(32).toString('hex');
	private readonly listeners = new Set<ServerResponse>();
	private preview: { key: string; file: string } | null = null;
	port = 0;

	constructor(private readonly options: LocalServerOptions) {}

	async start(): Promise<void> {
		this.server = createServer((req, res) => {
			this.handle(req, res).catch((error) => {
				if (!res.headersSent) send(res, 500, JSON.stringify({ error: error instanceof Error ? error.message : String(error) }));
			});
		});
		await new Promise<void>((resolve, reject) => {
			const server = this.server as Server;
			server.once('error', (error: NodeJS.ErrnoException) => {
				if (error.code !== 'EADDRINUSE') {
					reject(error);
					return;
				}
				server.listen(0, '127.0.0.1', resolve); // port occupé : un autre au hasard
			});
			server.listen(PREFERRED_PORT, '127.0.0.1', resolve);
		});
		this.port = (this.server.address() as AddressInfo).port;

		const infoPath = localApiInfoPath();
		mkdirSync(dirname(infoPath), { recursive: true });
		writeFileSync(infoPath, JSON.stringify({ port: this.port, token: this.token }), { mode: 0o600 });
	}

	stop(): void {
		for (const res of this.listeners) res.end();
		this.listeners.clear();
		this.server?.close();
		this.server = null;
		rmSync(localApiInfoPath(), { force: true });
	}

	overlayUrl(name: 'alerts' | 'chat'): string {
		return `http://127.0.0.1:${this.port}/overlay/${name}`;
	}

	widgetUrl(id: string): string {
		return `http://127.0.0.1:${this.port}/overlay/widget/${encodeURIComponent(id)}`;
	}

	/** Adresse pour écouter un fichier depuis l'interface. Seul le dernier fichier demandé reste accessible. */
	previewMediaUrl(file: string): string {
		if (!MEDIA_TYPES[extname(file).toLowerCase()]) throw new Error('Format de fichier non pris en charge.');
		if (!existsSync(file)) throw new Error(`Fichier introuvable : ${file}`);
		const key = `preview:${randomBytes(8).toString('hex')}`;
		this.preview = { key, file };
		return `http://127.0.0.1:${this.port}/overlay/media/${encodeURIComponent(key)}`;
	}

	/** Diffuse un événement à tous les overlays connectés. */
	broadcast(event: 'alert' | 'chat' | 'presence', data: unknown): void {
		const message = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
		for (const res of this.listeners) res.write(message);
	}

	private async handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
		// Empêche une page web de joindre ce serveur en se faisant passer pour localhost (DNS rebinding).
		const host = req.headers.host ?? '';
		if (host !== `127.0.0.1:${this.port}` && host !== `localhost:${this.port}`) {
			send(res, 403, JSON.stringify({ error: 'Hôte refusé.' }));
			return;
		}

		const path = new URL(req.url ?? '/', 'http://127.0.0.1').pathname;

		if (path === '/rpc' && req.method === 'POST') {
			await this.handleRpc(req, res);
			return;
		}
		if (req.method !== 'GET') {
			send(res, 405, JSON.stringify({ error: 'Méthode non autorisée.' }));
			return;
		}

		if (path === '/overlay/alerts') send(res, 200, ALERTS_PAGE, 'text/html');
		else if (path === '/overlay/chat') send(res, 200, CHAT_PAGE, 'text/html');
		else if (path === '/overlay/events') this.handleEvents(req, res);
		else if (path.startsWith('/overlay/widget/')) this.handleWidget(decodeURIComponent(path.slice('/overlay/widget/'.length)), res);
		else if (path.startsWith('/overlay/media/')) this.handleMedia(decodeURIComponent(path.slice('/overlay/media/'.length)), req, res);
		else send(res, 404, JSON.stringify({ error: 'Introuvable.' }));
	}

	private async handleRpc(req: IncomingMessage, res: ServerResponse): Promise<void> {
		if (req.headers.authorization !== `Bearer ${this.token}`) {
			send(res, 401, JSON.stringify({ error: 'Jeton invalide.' }));
			return;
		}
		let call: { method?: string; params?: unknown };
		try {
			call = JSON.parse(await readBody(req));
		} catch {
			send(res, 400, JSON.stringify({ error: 'Requête invalide.' }));
			return;
		}
		if (!call.method || !isMcpMethodAllowed(call.method)) {
			send(res, 403, JSON.stringify({ error: `Méthode non autorisée : ${call.method}` }));
			return;
		}
		try {
			send(res, 200, JSON.stringify({ result: (await this.options.rpc(call.method, call.params)) ?? null }));
		} catch (error) {
			send(res, 200, JSON.stringify({ error: error instanceof Error ? error.message : String(error) }));
		}
	}

	private handleEvents(req: IncomingMessage, res: ServerResponse): void {
		res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store', connection: 'keep-alive' });
		res.write(': ok\n\n');
		for (const { event, data } of this.options.initialEvents()) res.write(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
		this.listeners.add(res);
		req.on('close', () => this.listeners.delete(res));
	}

	private handleWidget(id: string, res: ServerResponse): void {
		const widget = this.options.widget(id);
		if (!widget) {
			// Page vide : la source reste en place dans OBS, et rien de disgracieux ne s'affiche sur le stream.
			send(res, 404, '<!doctype html><title>Widget supprimé</title>', 'text/html');
			return;
		}
		send(res, 200, renderWidgetPage(widget), 'text/html');
	}

	private handleMedia(key: string, req: IncomingMessage, res: ServerResponse): void {
		const file = key === this.preview?.key ? this.preview.file : this.options.alertMedia(key);
		const contentType = file ? MEDIA_TYPES[extname(file).toLowerCase()] : undefined;
		if (!file || !contentType || !existsSync(file)) {
			send(res, 404, JSON.stringify({ error: 'Média introuvable.' }));
			return;
		}

		// Le lecteur vidéo de la source navigateur demande des plages d'octets.
		const size = statSync(file).size;
		const range = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range ?? '');
		if (range && (range[1] || range[2])) {
			const start = range[1] ? Number(range[1]) : Math.max(size - Number(range[2]), 0);
			const end = range[1] && range[2] ? Math.min(Number(range[2]), size - 1) : size - 1;
			if (start > end || start >= size) {
				res.writeHead(416, { 'content-range': `bytes */${size}` }).end();
				return;
			}
			res.writeHead(206, {
				'content-type': contentType,
				'accept-ranges': 'bytes',
				'content-range': `bytes ${start}-${end}/${size}`,
				'content-length': end - start + 1,
			});
			createReadStream(file, { start, end }).pipe(res);
			return;
		}
		res.writeHead(200, { 'content-type': contentType, 'accept-ranges': 'bytes', 'content-length': size });
		createReadStream(file).pipe(res);
	}
}
