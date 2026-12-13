// Outils de sources (entrées), de filtres et d'audio.
import { z } from 'zod';
import { redactSecrets } from '../obs/redact.js';
import { defineTool, type Tool } from './define.js';

const settingsSchema = z.record(z.string(), z.unknown());

/** Convertit un multiplicateur de volume (0 à 1) en dB. */
export function mulToDb(mul: number): number {
	return mul <= 0 ? -Infinity : 20 * Math.log10(mul);
}

export const sourceTools: Tool[] = [
	defineTool({
		name: 'obs_inputs',
		title: 'Liste des sources',
		description: 'Liste les sources (entrées) existantes, éventuellement filtrées par type.',
		risk: 'read',
		input: { kind: z.string().optional().describe('Type, ex. browser_source') },
		async run({ kind }, { obs }) {
			const { inputs } = await obs.call<{ inputs: { inputName: string; inputKind: string }[] }>('GetInputList', kind ? { inputKind: kind } : {});
			return inputs.map((input) => ({ name: input.inputName, kind: input.inputKind }));
		},
	}),

	defineTool({
		name: 'obs_input_create',
		title: 'Créer une source',
		description:
			"Crée une source et l'ajoute à une scène. Types courants : browser_source, image_source, ffmpeg_source (vidéo), text_gdiplus_v3, color_source_v3, monitor_capture, window_capture, game_capture, dshow_input (webcam), wasapi_input_capture (micro), wasapi_output_capture (son du PC). Utilise obs_capabilities et obs_describe_properties pour les types et réglages exacts de cette installation.",
		risk: 'write',
		input: {
			scene: z.string(),
			name: z.string(),
			kind: z.string(),
			settings: settingsSchema.optional(),
			enabled: z.boolean().optional(),
		},
		async run({ scene, name, kind, settings, enabled }, { obs }) {
			return obs.call('CreateInput', {
				sceneName: scene,
				inputName: name,
				inputKind: kind,
				inputSettings: settings ?? {},
				sceneItemEnabled: enabled ?? true,
			});
		},
	}),

	defineTool({
		name: 'obs_input_get',
		title: "Réglages d'une source",
		description: "Donne le type et les réglages actuels d'une source. Pour les réglages possibles, utilise obs_describe_properties.",
		risk: 'read',
		input: { name: z.string() },
		async run({ name }, { obs }) {
			return redactSecrets(await obs.call('GetInputSettings', { inputName: name }));
		},
	}),

	defineTool({
		name: 'obs_input_update',
		title: 'Modifier une source',
		description: 'Modifie les réglages (fusionnés avec les réglages existants) et/ou le nom d\'une source.',
		risk: 'write',
		input: { name: z.string(), settings: settingsSchema.optional(), newName: z.string().optional() },
		async run({ name, settings, newName }, { obs }) {
			if (settings) await obs.call('SetInputSettings', { inputName: name, inputSettings: settings, overlay: true });
			if (newName) await obs.call('SetInputName', { inputName: name, newInputName: newName });
			return redactSecrets(await obs.call('GetInputSettings', { inputName: newName ?? name }));
		},
	}),

	defineTool({
		name: 'obs_input_remove',
		title: 'Supprimer une source',
		description: 'Supprime définitivement une source et tous ses éléments dans toutes les scènes.',
		risk: 'sensitive',
		input: { name: z.string() },
		run: ({ name }, { obs }) => obs.call('RemoveInput', { inputName: name }),
	}),

	defineTool({
		name: 'obs_input_press_button',
		title: 'Bouton de propriété',
		description: "Clique sur un bouton des propriétés d'une source, ex. refreshnocache pour recharger une source navigateur.",
		risk: 'write',
		input: { name: z.string(), property: z.string() },
		run: ({ name, property }, { obs }) => obs.call('PressInputPropertiesButton', { inputName: name, propertyName: property }),
	}),

	defineTool({
		name: 'obs_text_set',
		title: 'Changer un texte',
		description: 'Raccourci : remplace le contenu d\'une source texte.',
		risk: 'write',
		input: { name: z.string(), text: z.string() },
		async run({ name, text }, { obs }) {
			await obs.call('SetInputSettings', { inputName: name, inputSettings: { text }, overlay: true });
			return { name, text };
		},
	}),

	defineTool({
		name: 'obs_source_interact',
		title: 'Interagir avec une source',
		description:
			"Clique, déplace la souris, fait défiler ou tape dans une source interactive (navigateur). Coordonnées en pixels de la source. Nécessite le plugin natif.",
		risk: 'write',
		input: {
			source: z.string(),
			type: z.enum(['mouse_move', 'mouse_click', 'mouse_wheel', 'focus', 'key']),
			x: z.number().int().optional(),
			y: z.number().int().optional(),
			button: z.enum(['left', 'middle', 'right']).optional(),
			clickCount: z.number().int().min(1).max(3).optional(),
			deltaX: z.number().int().optional(),
			deltaY: z.number().int().optional(),
			focus: z.boolean().optional(),
			text: z.string().optional().describe('key : texte à taper'),
		},
		run: (args, { obs }) => obs.vendor('source_interact', args),
	}),

	defineTool({
		name: 'obs_open_dialog',
		title: "Ouvrir une fenêtre d'OBS",
		description: "Ouvre sur l'écran de l'utilisateur la fenêtre de propriétés, de filtres ou d'interaction d'une source.",
		risk: 'write',
		input: { source: z.string(), dialog: z.enum(['properties', 'filters', 'interaction']) },
		run: ({ source, dialog }, { obs }) =>
			obs.call({ properties: 'OpenInputPropertiesDialog', filters: 'OpenInputFiltersDialog', interaction: 'OpenInputInteractDialog' }[dialog], {
				inputName: source,
			}),
	}),

	defineTool({
		name: 'obs_filters',
		title: "Filtres d'une source",
		description: "Liste les filtres d'une source ou d'une scène, leur ordre et leurs réglages. Pour les types disponibles : obs_capabilities (source_kinds).",
		risk: 'read',
		input: { source: z.string() },
		run: ({ source }, { obs }) => obs.call('GetSourceFilterList', { sourceName: source }),
	}),

	defineTool({
		name: 'obs_filter_add',
		title: 'Ajouter un filtre',
		description:
			"Ajoute un filtre. Types courants : noise_suppress_filter_v2, compressor_filter, gain_filter, noise_gate_filter, limiter_filter (audio) ; color_filter_v2, chroma_key_filter_v2, color_key_filter_v2, crop_filter, sharpness_filter_v2, mask_filter_v2, scroll_filter (vidéo). Consulte obs_describe_properties pour les réglages.",
		risk: 'write',
		input: { source: z.string(), name: z.string(), kind: z.string(), settings: settingsSchema.optional() },
		run: ({ source, name, kind, settings }, { obs }) =>
			obs.call('CreateSourceFilter', { sourceName: source, filterName: name, filterKind: kind, filterSettings: settings ?? {} }),
	}),

	defineTool({
		name: 'obs_filter_update',
		title: 'Modifier un filtre',
		description: 'Modifie les réglages, active/désactive, réordonne ou renomme un filtre.',
		risk: 'write',
		input: {
			source: z.string(),
			name: z.string(),
			settings: settingsSchema.optional(),
			enabled: z.boolean().optional(),
			index: z.number().int().min(0).optional(),
			newName: z.string().optional(),
		},
		async run({ source, name, settings, enabled, index, newName }, { obs }) {
			const target = { sourceName: source, filterName: name };
			if (settings) await obs.call('SetSourceFilterSettings', { ...target, filterSettings: settings, overlay: true });
			if (enabled !== undefined) await obs.call('SetSourceFilterEnabled', { ...target, filterEnabled: enabled });
			if (index !== undefined) await obs.call('SetSourceFilterIndex', { ...target, filterIndex: index });
			if (newName) await obs.call('SetSourceFilterName', { ...target, newFilterName: newName });
			return obs.call('GetSourceFilter', { sourceName: source, filterName: newName ?? name });
		},
	}),

	defineTool({
		name: 'obs_filter_remove',
		title: 'Supprimer un filtre',
		description: "Supprime un filtre d'une source.",
		risk: 'sensitive',
		input: { source: z.string(), name: z.string() },
		run: ({ source, name }, { obs }) => obs.call('RemoveSourceFilter', { sourceName: source, filterName: name }),
	}),

	defineTool({
		name: 'obs_audio_mixer',
		title: 'Mélangeur audio',
		description: 'Liste toutes les sources audio : volume en dB, sourdine, écoute (monitoring), pistes, balance et décalage.',
		risk: 'read',
		input: {},
		async run(_args, { obs }) {
			const { inputs } = await obs.call<{ inputs: { inputName: string; inputKind: string }[] }>('GetInputList');
			const results = await Promise.all(
				inputs.map(async (input) => {
					try {
						const target = { inputName: input.inputName };
						const [volume, mute, monitor, tracks, balance, offset] = await Promise.all([
							obs.call<{ inputVolumeDb: number }>('GetInputVolume', target),
							obs.call<{ inputMuted: boolean }>('GetInputMute', target),
							obs.call<{ monitorType: string }>('GetInputAudioMonitorType', target),
							obs.call<{ inputAudioTracks: Record<string, boolean> }>('GetInputAudioTracks', target),
							obs.call<{ inputAudioBalance: number }>('GetInputAudioBalance', target),
							obs.call<{ inputAudioSyncOffset: number }>('GetInputAudioSyncOffset', target),
						]);
						return {
							name: input.inputName,
							kind: input.inputKind,
							volumeDb: volume.inputVolumeDb,
							muted: mute.inputMuted,
							monitor: monitor.monitorType,
							tracks: tracks.inputAudioTracks,
							balance: balance.inputAudioBalance,
							syncOffsetMs: offset.inputAudioSyncOffset,
						};
					} catch {
						return null; // source sans audio
					}
				}),
			);
			return results.filter(Boolean);
		},
	}),

	defineTool({
		name: 'obs_audio_set',
		title: "Régler l'audio d'une source",
		description: 'Change le volume (dB, 0 = nominal, -100 = silence), la sourdine, le monitoring, les pistes, la balance ou le décalage d\'une source audio.',
		risk: 'write',
		input: {
			input: z.string(),
			volumeDb: z.number().min(-100).max(26).optional(),
			muted: z.boolean().optional(),
			monitor: z.enum(['OBS_MONITORING_TYPE_NONE', 'OBS_MONITORING_TYPE_MONITOR_ONLY', 'OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT']).optional(),
			tracks: z.record(z.string(), z.boolean()).optional().describe('Pistes de 1 à 6, ex. {"1":true,"2":false}'),
			balance: z.number().min(0).max(1).optional().describe('0 gauche, 0.5 centre, 1 droite'),
			syncOffsetMs: z.number().int().min(-950).max(20000).optional(),
		},
		async run({ input, volumeDb, muted, monitor, tracks, balance, syncOffsetMs }, { obs }) {
			const target = { inputName: input };
			if (volumeDb !== undefined) await obs.call('SetInputVolume', { ...target, inputVolumeDb: volumeDb });
			if (muted !== undefined) await obs.call('SetInputMute', { ...target, inputMuted: muted });
			if (monitor) await obs.call('SetInputAudioMonitorType', { ...target, monitorType: monitor });
			if (tracks) await obs.call('SetInputAudioTracks', { ...target, inputAudioTracks: tracks });
			if (balance !== undefined) await obs.call('SetInputAudioBalance', { ...target, inputAudioBalance: balance });
			if (syncOffsetMs !== undefined) await obs.call('SetInputAudioSyncOffset', { ...target, inputAudioSyncOffset: syncOffsetMs });
			return { input, ok: true };
		},
	}),

	defineTool({
		name: 'obs_audio_levels',
		title: 'Niveaux audio en direct',
		description:
			"Mesure le niveau réel de chaque source audio pendant quelques secondes. Permet de vérifier que le micro capte bien, ou de repérer une source qui sature (crête proche de 0 dB).",
		risk: 'read',
		input: { durationMs: z.number().int().min(200).max(10000).optional() },
		async run({ durationMs }, { obs }) {
			const peaks = await obs.sampleVolumeMeters(durationMs ?? 2000);
			return [...peaks.entries()].map(([name, peak]) => ({
				name,
				peakDb: peak > 0 ? Math.round(mulToDb(peak) * 10) / 10 : null,
				silent: peak <= 0,
			}));
		},
	}),

	defineTool({
		name: 'obs_media',
		title: 'Contrôle média',
		description: "Lit, met en pause, arrête, redémarre ou déplace une source média (vidéo), et donne sa position.",
		risk: 'write',
		input: {
			input: z.string(),
			action: z.enum(['status', 'play', 'pause', 'stop', 'restart', 'next', 'previous', 'seek']),
			positionMs: z.number().int().min(0).optional().describe('seek : position en millisecondes'),
		},
		async run({ input, action, positionMs }, { obs }) {
			const target = { inputName: input };
			if (action === 'seek') {
				if (positionMs === undefined) throw new Error('Indique positionMs.');
				await obs.call('SetMediaInputCursor', { ...target, mediaCursor: positionMs });
			} else if (action !== 'status') {
				const actions = {
					play: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY',
					pause: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE',
					stop: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP',
					restart: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART',
					next: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_NEXT',
					previous: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PREVIOUS',
				} as const;
				await obs.call('TriggerMediaInputAction', { ...target, mediaAction: actions[action] });
			}
			return obs.call('GetMediaInputStatus', target);
		},
	}),
];
