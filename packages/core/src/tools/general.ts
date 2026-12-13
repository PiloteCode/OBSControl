// Outils généraux : état, requêtes brutes, documentation, captures d'écran, journaux.
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { z } from 'zod';
import { obsConfigDir } from '../obs/config.js';
import { ObsRequestError, PluginMissingError, type ObsConnection } from '../obs/connection.js';
import { searchProtocol } from '../obs/protocol.js';
import { containsMask, MASK, redactSecrets, redactText, restoreMasked } from '../obs/redact.js';
import { defineTool, type Tool } from './define.js';

/** Certaines requêtes échouent quand la fonction n'est pas configurée : ce n'est pas une erreur pour un état global. */
async function optional<T>(promise: Promise<T>): Promise<T | null> {
	try {
		return await promise;
	} catch (error) {
		if (error instanceof ObsRequestError) return null;
		throw error;
	}
}

/**
 * Exécute une requête brute en protégeant les secrets : la réponse est masquée, et réécrire
 * une valeur masquée restaure l'originale au lieu de l'écraser par le masque.
 */
export async function safeRequest(obs: ObsConnection, requestType: string, requestData?: Record<string, unknown>): Promise<unknown> {
	let data = requestData;
	if (data && containsMask(data)) {
		if (requestType !== 'SetStreamServiceSettings') {
			throw new Error(`La requête contient une valeur masquée (${MASK}) : remplace-la par la vraie valeur.`);
		}
		const current = await obs.call<{ streamServiceSettings: Record<string, unknown> }>('GetStreamServiceSettings');
		data = restoreMasked(data, { streamServiceSettings: current.streamServiceSettings });
	}
	return redactSecrets(await obs.call(requestType, data));
}

export const generalTools: Tool[] = [
	defineTool({
		name: 'obs_status',
		title: "État d'OBS",
		description:
			"Vue d'ensemble d'OBS : versions, scène en cours, direct, enregistrement, performances et multistream. À appeler en premier pour connaître la situation.",
		risk: 'read',
		input: {},
		async run(_args, { obs }) {
			const [version, stats, stream, record, scene, studio, virtualCam, replay, video] = await Promise.all([
				obs.call('GetVersion'),
				obs.call('GetStats'),
				obs.call('GetStreamStatus'),
				obs.call('GetRecordStatus'),
				obs.call<{ currentProgramSceneName: string }>('GetCurrentProgramScene'),
				obs.call<{ studioModeEnabled: boolean }>('GetStudioModeEnabled'),
				optional(obs.call<{ outputActive: boolean }>('GetVirtualCamStatus')),
				optional(obs.call<{ outputActive: boolean }>('GetReplayBufferStatus')),
				obs.call('GetVideoSettings'),
			]);

			let multistream: unknown = 'plugin natif non chargé';
			try {
				multistream = await obs.vendor('list_destinations');
			} catch (error) {
				if (!(error instanceof PluginMissingError)) throw error;
			}

			return {
				version: {
					obs: (version as { obsVersion: string }).obsVersion,
					webSocket: (version as { obsWebSocketVersion: string }).obsWebSocketVersion,
				},
				currentScene: scene.currentProgramSceneName,
				studioMode: studio.studioModeEnabled,
				stream,
				record,
				virtualCamActive: virtualCam?.outputActive ?? null,
				replayBufferActive: replay?.outputActive ?? null,
				video,
				stats,
				multistream,
			};
		},
	}),

	defineTool({
		name: 'obs_request',
		title: 'Requête obs-websocket',
		description:
			"Exécute n'importe quelle requête du protocole obs-websocket 5 (146 disponibles) quand aucun outil dédié ne convient. Consulte obs_protocol_search pour le nom et les paramètres exacts. Les secrets sont masqués dans les réponses.",
		risk: 'sensitive',
		input: {
			requestType: z.string().describe('Nom de la requête, ex. SetSceneItemBlendMode'),
			requestData: z.record(z.string(), z.unknown()).optional().describe('Paramètres de la requête'),
		},
		run: ({ requestType, requestData }, { obs }) => safeRequest(obs, requestType, requestData),
	}),

	defineTool({
		name: 'obs_batch',
		title: 'Lot de requêtes',
		description:
			"Exécute plusieurs requêtes obs-websocket d'un seul bloc, dans l'ordre. Idéal pour animer ou appliquer un changement d'un coup. Insère {requestType:'Sleep', requestData:{sleepMillis:500}} pour temporiser.",
		risk: 'sensitive',
		input: {
			requests: z
				.array(z.object({ requestType: z.string(), requestData: z.record(z.string(), z.unknown()).optional() }))
				.min(1)
				.max(200),
			haltOnFailure: z.boolean().optional().describe('Arrêter au premier échec'),
			executionType: z.enum(['realtime', 'per_frame']).optional().describe('per_frame : une requête par image, pour des animations fluides'),
		},
		async run({ requests, haltOnFailure, executionType }, { obs }) {
			for (const request of requests) {
				if (containsMask(request.requestData)) throw new Error(`Valeur masquée (${MASK}) dans ${request.requestType} : remplace-la par la vraie valeur.`);
			}
			const results = await obs.batch(requests, {
				haltOnFailure,
				executionType: executionType === 'per_frame' ? 0 : -1,
			});
			return redactSecrets(results);
		},
	}),

	defineTool({
		name: 'obs_protocol_search',
		title: 'Documentation du protocole',
		description:
			'Cherche dans la documentation officielle obs-websocket : requêtes, paramètres, réponses, événements, énumérations. À utiliser avant obs_request.',
		risk: 'read',
		input: {
			query: z.string().optional().describe('Mots-clés, ex. "blend mode" ou "SetSceneItemTransform"'),
			category: z.string().optional().describe('general, config, sources, scenes, inputs, transitions, filters, scene items, outputs, stream, record, media inputs, ui'),
			kind: z.enum(['request', 'event', 'enum']).optional(),
			limit: z.number().int().min(1).max(50).optional(),
		},
		run: async (args) => searchProtocol(args),
	}),

	defineTool({
		name: 'obs_screenshot',
		title: "Capture d'écran",
		description:
			"Renvoie une image de la sortie du direct, d'une scène ou d'une source. Permet de VOIR le résultat : à utiliser pour vérifier chaque changement visuel.",
		risk: 'read',
		input: {
			source: z.string().optional().describe('Scène ou source. Par défaut, la scène en direct.'),
			width: z.number().int().min(64).max(3840).optional().describe('Largeur en pixels (960 par défaut)'),
			quality: z.number().int().min(1).max(100).optional().describe('Qualité JPEG (75 par défaut)'),
		},
		async run({ source, width, quality }, { obs }) {
			const sourceName =
				source ?? (await obs.call<{ currentProgramSceneName: string }>('GetCurrentProgramScene')).currentProgramSceneName;
			const { imageData } = await obs.call<{ imageData: string }>('GetSourceScreenshot', {
				sourceName,
				imageFormat: 'jpg',
				imageWidth: width ?? 960,
				imageCompressionQuality: quality ?? 75,
			});
			return {
				content: [
					{ type: 'image', data: imageData.replace(/^data:image\/\w+;base64,/, ''), mimeType: 'image/jpeg' },
					{ type: 'text', text: `Capture de « ${sourceName} ».` },
				],
			};
		},
	}),

	defineTool({
		name: 'obs_logs',
		title: "Journal d'OBS",
		description: "Lit la fin du journal d'OBS pour diagnostiquer un problème (encodeur, connexion, source, plugin). Les clés de stream sont masquées.",
		risk: 'read',
		input: {
			lines: z.number().int().min(1).max(2000).optional().describe('Nombre de lignes (100 par défaut)'),
			filter: z.string().optional().describe('Ne garde que les lignes contenant ce texte'),
		},
		async run({ lines, filter }, { obs }) {
			const wanted = lines ?? 100;
			let text: string;
			try {
				({ text } = await obs.vendor<{ text: string }>('tail_log', { lines: filter ? 2000 : wanted }));
			} catch (error) {
				if (!(error instanceof PluginMissingError)) throw error;
				text = readLatestLogFile();
			}
			let result = text.split(/\r?\n/);
			if (filter) result = result.filter((line) => line.toLowerCase().includes(filter.toLowerCase()));
			return redactText(result.slice(-wanted).join('\n'));
		},
	}),

	defineTool({
		name: 'obs_events',
		title: 'Événements récents',
		description:
			"Liste les derniers événements d'OBS depuis la connexion, ou attend le prochain d'un type donné (ex. StreamStateChanged). Les types sont documentés par obs_protocol_search.",
		risk: 'read',
		input: {
			types: z.array(z.string()).optional().describe("Types d'événements à garder"),
			limit: z.number().int().min(1).max(200).optional(),
			waitMs: z.number().int().min(1).max(60000).optional().describe('Attend le prochain événement de ces types'),
		},
		async run({ types, limit, waitMs }, { obs }) {
			await obs.connect();
			if (waitMs) {
				if (!types?.length) throw new Error('Indique « types » pour attendre un événement.');
				const event = await obs.waitForEvent(types, waitMs);
				return redactSecrets(event ?? { timeout: true });
			}
			return redactSecrets(obs.recentEvents(limit ?? 50, types));
		},
	}),

	defineTool({
		name: 'obs_capabilities',
		title: "Capacités d'OBS",
		description:
			"Liste ce que cet OBS sait faire : types de sources, filtres et transitions (source_kinds), encodeurs, services, sorties, plugins chargés (modules). Inclut les plugins tiers. Nécessite le plugin natif.",
		risk: 'read',
		input: { what: z.enum(['source_kinds', 'encoders', 'services', 'outputs', 'modules']) },
		run({ what }, { obs }) {
			const requests = {
				source_kinds: 'list_source_kinds',
				encoders: 'list_encoders',
				services: 'list_services',
				outputs: 'list_outputs',
				modules: 'list_modules',
			} as const;
			return obs.vendor(requests[what]);
		},
	}),

	defineTool({
		name: 'obs_describe_properties',
		title: 'Schéma des propriétés',
		description:
			"Donne tous les réglages possibles d'un type (source, filtre, transition, encodeur, service, sortie) ou d'une source existante : nom, type, limites, valeurs autorisées (fenêtres, webcams, périphériques...). À consulter avant de créer ou modifier une source. Nécessite le plugin natif.",
		risk: 'read',
		input: {
			target: z.enum(['source', 'encoder', 'service', 'output']).optional().describe('source par défaut (inclut filtres et transitions)'),
			kind: z.string().optional().describe('Identifiant du type, ex. browser_source, color_filter_v2, obs_x264'),
			name: z.string().optional().describe('Source existante : renvoie aussi ses valeurs actuelles et les options réelles'),
			filter: z.string().optional().describe('Avec name : décrit ce filtre de la source'),
		},
		run: (args, { obs }) => obs.vendor('get_properties', args),
	}),
];

/** Secours sans plugin : lit directement le journal le plus récent. */
function readLatestLogFile(): string {
	const directory = join(obsConfigDir(), 'logs');
	if (!existsSync(directory)) throw new Error('Dossier des journaux introuvable.');
	const latest = readdirSync(directory).sort().at(-1);
	if (!latest) throw new Error('Aucun journal trouvé.');
	return readFileSync(join(directory, latest), 'utf8');
}
