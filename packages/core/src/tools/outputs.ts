// Outils de sortie : direct, enregistrement, multistream, réglages.
import { z } from 'zod';
import { redactSecrets } from '../obs/redact.js';
import { defineTool, type Tool } from './define.js';

const destinationFields = {
	enabled: z.boolean().optional().describe('Démarre et s\'arrête avec le stream principal (vrai par défaut)'),
	encoderMode: z
		.enum(['shared', 'dedicated'])
		.optional()
		.describe('shared : réutilise les encodeurs du stream principal, sans charge en plus. dedicated : encodeurs propres (débit ou résolution différents).'),
	videoEncoder: z.string().optional().describe('dedicated : identifiant, voir obs_capabilities (encoders)'),
	videoBitrate: z.number().int().min(100).max(200000).optional().describe('dedicated : débit vidéo en kb/s'),
	audioBitrate: z.number().int().min(32).max(512).optional().describe('dedicated : débit audio en kb/s'),
	audioTrack: z.number().int().min(0).max(5).optional().describe('dedicated : piste audio (0 = piste 1)'),
	keyintSec: z.number().int().min(1).max(20).optional().describe("dedicated : intervalle d'images clés (2 pour Twitch et YouTube)"),
	preset: z.string().optional().describe('dedicated : préréglage de l\'encodeur'),
	profile: z.string().optional().describe('dedicated : profil, ex. high'),
	width: z.number().int().min(0).optional().describe('dedicated : largeur de sortie, avec height'),
	height: z.number().int().min(0).optional().describe('dedicated : hauteur de sortie, avec width'),
	encoderSettings: z.record(z.string(), z.unknown()).optional().describe('dedicated : réglages bruts de l\'encodeur'),
};

/** Serveurs d'ingestion par défaut. */
export const PLATFORM_SERVERS: Record<string, string> = {
	twitch: 'rtmp://live.twitch.tv/app',
	youtube: 'rtmps://a.rtmps.youtube.com:443/live2',
};

interface DestinationSummary {
	id: string;
	name: string;
}

async function resolveDestinationId(list: DestinationSummary[], reference: string): Promise<string> {
	const match = list.find((d) => d.id === reference) ?? list.find((d) => d.name.toLowerCase() === reference.toLowerCase());
	if (!match) throw new Error(`Destination introuvable : ${reference}. Existantes : ${list.map((d) => d.name).join(', ') || 'aucune'}.`);
	return match.id;
}

export const outputTools: Tool[] = [
	defineTool({
		name: 'obs_stream_start',
		title: 'Lancer le direct',
		description:
			"Lance le direct : le stream principal et toutes les destinations multistream actives partent ensemble. C'est public : ne l'appelle que si l'utilisateur le demande clairement.",
		risk: 'sensitive',
		input: {},
		async run(_args, { obs }) {
			if (await obs.hasPlugin()) return obs.vendor('start_all');
			await obs.call('StartStream');
			return { mainStarting: true, multistream: 'plugin natif non chargé : stream principal seul' };
		},
	}),

	defineTool({
		name: 'obs_stream_stop',
		title: 'Arrêter le direct',
		description: "Arrête le direct partout : stream principal et toutes les destinations. Ne l'appelle que si l'utilisateur le demande clairement.",
		risk: 'sensitive',
		input: {},
		async run(_args, { obs }) {
			if (await obs.hasPlugin()) return obs.vendor('stop_all', { includeMain: true });
			return obs.call('StopStream');
		},
	}),

	defineTool({
		name: 'obs_stream_service',
		title: 'Service du stream principal',
		description: "Montre le service et le serveur du stream principal (la clé est masquée). Pour changer de clé, l'utilisateur passe par l'application OBSControl.",
		risk: 'read',
		input: {},
		run: async (_args, { obs }) => redactSecrets(await obs.call('GetStreamServiceSettings')),
	}),

	defineTool({
		name: 'obs_record',
		title: 'Enregistrement',
		description: "Contrôle l'enregistrement local : start, stop, pause, resume, split (découpe le fichier), chapter (ajoute un chapitre), status.",
		risk: 'write',
		input: {
			action: z.enum(['status', 'start', 'stop', 'pause', 'resume', 'split', 'chapter']),
			chapterName: z.string().optional(),
		},
		async run({ action, chapterName }, { obs }) {
			const requests = {
				start: 'StartRecord',
				stop: 'StopRecord',
				pause: 'PauseRecord',
				resume: 'ResumeRecord',
				split: 'SplitRecordFile',
			} as const;
			let result: unknown = {};
			if (action === 'chapter') result = await obs.call('CreateRecordChapter', chapterName ? { chapterName } : {});
			else if (action !== 'status') result = await obs.call(requests[action]);
			return { result, status: await obs.call('GetRecordStatus') };
		},
	}),

	defineTool({
		name: 'obs_replay_buffer',
		title: 'Tampon de relecture',
		description: 'Contrôle le tampon de relecture : start, stop, save (enregistre les dernières secondes), status.',
		risk: 'write',
		input: { action: z.enum(['status', 'start', 'stop', 'save']) },
		async run({ action }, { obs }) {
			const requests = { start: 'StartReplayBuffer', stop: 'StopReplayBuffer', save: 'SaveReplayBuffer' } as const;
			if (action !== 'status') await obs.call(requests[action]);
			return obs.call('GetReplayBufferStatus');
		},
	}),

	defineTool({
		name: 'obs_virtual_cam',
		title: 'Caméra virtuelle',
		description: 'Démarre, arrête ou lit l\'état de la caméra virtuelle.',
		risk: 'write',
		input: { action: z.enum(['status', 'start', 'stop']) },
		async run({ action }, { obs }) {
			if (action === 'start') await obs.call('StartVirtualCam');
			if (action === 'stop') await obs.call('StopVirtualCam');
			return obs.call('GetVirtualCamStatus');
		},
	}),

	defineTool({
		name: 'obs_hotkeys',
		title: 'Raccourcis',
		description: "Liste les raccourcis d'OBS ou en déclenche un par son nom.",
		risk: 'write',
		input: { action: z.enum(['list', 'trigger']), name: z.string().optional() },
		async run({ action, name }, { obs }) {
			if (action === 'list') return obs.call('GetHotkeyList');
			if (!name) throw new Error('Indique le nom du raccourci.');
			return obs.call('TriggerHotkeyByName', { hotkeyName: name });
		},
	}),

	defineTool({
		name: 'obs_video_settings',
		title: 'Réglages vidéo',
		description: "Lit ou change la résolution du canevas, la résolution de sortie et les images par seconde. Impossible pendant un direct ou un enregistrement.",
		risk: 'write',
		input: {
			baseWidth: z.number().int().optional(),
			baseHeight: z.number().int().optional(),
			outputWidth: z.number().int().optional(),
			outputHeight: z.number().int().optional(),
			fps: z.number().int().min(1).max(240).optional(),
		},
		async run({ baseWidth, baseHeight, outputWidth, outputHeight, fps }, { obs }) {
			const change: Record<string, number> = {};
			if (baseWidth) change.baseWidth = baseWidth;
			if (baseHeight) change.baseHeight = baseHeight;
			if (outputWidth) change.outputWidth = outputWidth;
			if (outputHeight) change.outputHeight = outputHeight;
			if (fps) {
				change.fpsNumerator = fps;
				change.fpsDenominator = 1;
			}
			if (Object.keys(change).length) await obs.call('SetVideoSettings', change);
			return obs.call('GetVideoSettings');
		},
	}),

	defineTool({
		name: 'obs_profiles',
		title: 'Profils et collections de scènes',
		description:
			"Liste, change, crée ou supprime un profil (réglages d'encodage) ou une collection de scènes. Changer de collection remplace toutes les scènes affichées.",
		risk: 'sensitive',
		input: {
			type: z.enum(['profile', 'scene_collection']),
			action: z.enum(['list', 'switch', 'create', 'remove']),
			name: z.string().optional(),
		},
		async run({ type, action, name }, { obs }) {
			if (action !== 'list' && !name) throw new Error('Indique le nom.');
			if (type === 'profile') {
				if (action === 'switch') await obs.call('SetCurrentProfile', { profileName: name });
				if (action === 'create') await obs.call('CreateProfile', { profileName: name });
				if (action === 'remove') await obs.call('RemoveProfile', { profileName: name });
				return obs.call('GetProfileList');
			}
			if (action === 'remove') throw new Error("OBS ne permet pas de supprimer une collection de scènes à distance : fais-le dans le menu Collection de scènes.");
			if (action === 'switch') await obs.call('SetCurrentSceneCollection', { sceneCollectionName: name });
			if (action === 'create') await obs.call('CreateSceneCollection', { sceneCollectionName: name });
			return obs.call('GetSceneCollectionList');
		},
	}),

	defineTool({
		name: 'multistream_status',
		title: 'État du multistream',
		description:
			"Donne l'état du stream principal et de chaque destination (Twitch, YouTube...) : statut, débit, images perdues, erreur éventuelle. Les clés ne sont jamais renvoyées.",
		risk: 'read',
		input: {},
		run: (_args, { obs }) => obs.vendor('list_destinations'),
	}),

	defineTool({
		name: 'multistream_destination_add',
		title: 'Ajouter une destination',
		description:
			"Ajoute une destination de multistream. Pour des raisons de sécurité, la clé de stream ne passe jamais par cet outil : demande à l'utilisateur de la saisir dans l'application OBSControl (onglet Multistream).",
		risk: 'write',
		input: {
			name: z.string(),
			platform: z.enum(['twitch', 'youtube', 'custom']).describe('Choisit le serveur par défaut'),
			server: z.string().optional().describe('URL rtmp:// ou rtmps:// (obligatoire pour custom)'),
			...destinationFields,
		},
		run({ platform, server, ...rest }, { obs }) {
			const resolved = server ?? PLATFORM_SERVERS[platform];
			if (!resolved) throw new Error('Indique le serveur RTMP de cette destination.');
			return obs.vendor('add_destination', { platform, server: resolved, ...rest });
		},
	}),

	defineTool({
		name: 'multistream_destination_update',
		title: 'Modifier une destination',
		description: "Modifie une destination. Pendant le direct, seuls name et enabled peuvent changer. La clé se change dans l'application OBSControl.",
		risk: 'write',
		input: {
			destination: z.string().describe('Nom ou identifiant'),
			name: z.string().optional(),
			server: z.string().optional(),
			...destinationFields,
		},
		async run({ destination, ...rest }, { obs }) {
			const { destinations } = await obs.vendor<{ destinations: DestinationSummary[] }>('list_destinations');
			return obs.vendor('update_destination', { id: await resolveDestinationId(destinations, destination), ...rest });
		},
	}),

	defineTool({
		name: 'multistream_destination_remove',
		title: 'Supprimer une destination',
		description: 'Supprime une destination et sa clé enregistrée. La coupe si elle est en direct.',
		risk: 'sensitive',
		input: { destination: z.string().describe('Nom ou identifiant') },
		async run({ destination }, { obs }) {
			const { destinations } = await obs.vendor<{ destinations: DestinationSummary[] }>('list_destinations');
			return obs.vendor('remove_destination', { id: await resolveDestinationId(destinations, destination) });
		},
	}),

	defineTool({
		name: 'multistream_toggle',
		title: 'Démarrer ou couper une destination',
		description:
			"Démarre ou coupe une seule destination sans toucher au reste du direct. Une destination en encodeur partagé exige que le stream principal soit lancé. Pour tout lancer, utilise obs_stream_start.",
		risk: 'sensitive',
		input: { destination: z.string().describe('Nom ou identifiant'), action: z.enum(['start', 'stop']) },
		async run({ destination, action }, { obs }) {
			const { destinations } = await obs.vendor<{ destinations: DestinationSummary[] }>('list_destinations');
			const id = await resolveDestinationId(destinations, destination);
			await obs.vendor(action === 'start' ? 'start_destination' : 'stop_destination', { id });
			return obs.vendor('list_destinations');
		},
	}),
];
