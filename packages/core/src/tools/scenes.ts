// Outils de scènes, d'éléments de scène et de transitions.
import { z } from 'zod';
import type { ObsConnection } from '../obs/connection.js';
import { defineTool, type Tool } from './define.js';

export type Anchor =
	| 'top_left'
	| 'top_center'
	| 'top_right'
	| 'center_left'
	| 'center'
	| 'center_right'
	| 'bottom_left'
	| 'bottom_center'
	| 'bottom_right';

const ANCHORS = [
	'top_left',
	'top_center',
	'top_right',
	'center_left',
	'center',
	'center_right',
	'bottom_left',
	'bottom_center',
	'bottom_right',
] as const;

/** Alignement OBS : gauche + haut, pour que la position désigne le coin supérieur gauche. */
const ALIGN_TOP_LEFT = 5;

export interface Placement {
	anchor?: Anchor;
	/** Largeur ciblée, en % du canevas. */
	widthPct?: number;
	/** Hauteur ciblée, en % du canevas. Avec widthPct : l'image est déformée pour remplir. */
	heightPct?: number;
	/** Marge en pixels depuis le bord d'ancrage. */
	margin?: number;
	/** cover remplit le canevas en recadrant visuellement ; contain tient entier dedans. */
	fit?: 'cover' | 'contain' | 'stretch';
}

/** Calcule une transformation à partir d'une consigne lisible. Fonction pure, testée unitairement. */
export function computePlacement(
	placement: Placement,
	canvas: { width: number; height: number },
	source: { width: number; height: number },
	current: { scaleX: number; scaleY: number },
): { positionX: number; positionY: number; scaleX: number; scaleY: number } {
	if (source.width <= 0 || source.height <= 0) {
		throw new Error("Cette source n'a pas de taille (audio seul, ou pas encore chargée) : impossible de la placer.");
	}

	let scaleX = current.scaleX;
	let scaleY = current.scaleY;

	if (placement.fit) {
		const ratioX = canvas.width / source.width;
		const ratioY = canvas.height / source.height;
		if (placement.fit === 'stretch') {
			scaleX = ratioX;
			scaleY = ratioY;
		} else {
			scaleX = scaleY = placement.fit === 'cover' ? Math.max(ratioX, ratioY) : Math.min(ratioX, ratioY);
		}
	} else if (placement.widthPct !== undefined && placement.heightPct !== undefined) {
		scaleX = (canvas.width * placement.widthPct) / 100 / source.width;
		scaleY = (canvas.height * placement.heightPct) / 100 / source.height;
	} else if (placement.widthPct !== undefined) {
		scaleX = scaleY = (canvas.width * placement.widthPct) / 100 / source.width;
	} else if (placement.heightPct !== undefined) {
		scaleX = scaleY = (canvas.height * placement.heightPct) / 100 / source.height;
	}

	const finalWidth = source.width * scaleX;
	const finalHeight = source.height * scaleY;
	const margin = placement.margin ?? 0;
	const anchor = placement.anchor ?? (placement.fit ? 'center' : 'top_left');

	let positionX = margin;
	if (anchor.endsWith('center') || anchor === 'center') positionX = (canvas.width - finalWidth) / 2;
	else if (anchor.endsWith('right')) positionX = canvas.width - finalWidth - margin;

	let positionY = margin;
	if (anchor.startsWith('center')) positionY = (canvas.height - finalHeight) / 2;
	else if (anchor.startsWith('bottom')) positionY = canvas.height - finalHeight - margin;

	return { positionX, positionY, scaleX, scaleY };
}

/** Accepte un identifiant numérique ou le nom de la source. */
export async function resolveItemId(obs: ObsConnection, scene: string, item: string | number): Promise<number> {
	if (typeof item === 'number') return item;
	const { sceneItemId } = await obs.call<{ sceneItemId: number }>('GetSceneItemId', { sceneName: scene, sourceName: item });
	return sceneItemId;
}

const itemReference = z.union([z.number().int(), z.string()]).describe("Identifiant de l'élément ou nom de la source");

const placementSchema = z
	.object({
		anchor: z.enum(ANCHORS).optional().describe('Coin ou bord de référence'),
		widthPct: z.number().min(0.1).max(1000).optional().describe('Largeur en % du canevas (proportions conservées)'),
		heightPct: z.number().min(0.1).max(1000).optional().describe('Hauteur en % du canevas'),
		margin: z.number().min(0).optional().describe("Marge en pixels depuis le bord d'ancrage"),
		fit: z.enum(['cover', 'contain', 'stretch']).optional().describe('Adapte au canevas entier'),
	})
	.describe('Placement simple, sans calcul : préfère-le à transform');

async function applyPlacement(obs: ObsConnection, scene: string, itemId: number, placement: Placement): Promise<void> {
	const [video, { sceneItemTransform }] = await Promise.all([
		obs.call<{ baseWidth: number; baseHeight: number }>('GetVideoSettings'),
		obs.call<{ sceneItemTransform: { sourceWidth: number; sourceHeight: number; scaleX: number; scaleY: number } }>(
			'GetSceneItemTransform',
			{ sceneName: scene, sceneItemId: itemId },
		),
	]);
	const computed = computePlacement(
		placement,
		{ width: video.baseWidth, height: video.baseHeight },
		{ width: sceneItemTransform.sourceWidth, height: sceneItemTransform.sourceHeight },
		{ scaleX: sceneItemTransform.scaleX, scaleY: sceneItemTransform.scaleY },
	);
	await obs.call('SetSceneItemTransform', {
		sceneName: scene,
		sceneItemId: itemId,
		sceneItemTransform: { ...computed, alignment: ALIGN_TOP_LEFT, boundsType: 'OBS_BOUNDS_NONE' },
	});
}

export const sceneTools: Tool[] = [
	defineTool({
		name: 'obs_scenes',
		title: 'Liste des scènes',
		description: 'Liste les scènes, la scène en direct et celle en aperçu. includeItems ajoute le contenu de chaque scène.',
		risk: 'read',
		input: { includeItems: z.boolean().optional() },
		async run({ includeItems }, { obs }) {
			const list = await obs.call<{
				currentProgramSceneName: string;
				currentPreviewSceneName: string | null;
				scenes: { sceneName: string; sceneIndex: number }[];
			}>('GetSceneList');

			const names = list.scenes.map((scene) => scene.sceneName).reverse();
			if (!includeItems) {
				return { current: list.currentProgramSceneName, preview: list.currentPreviewSceneName, scenes: names };
			}
			const scenes = await Promise.all(
				names.map(async (name) => {
					const { sceneItems } = await obs.call<{ sceneItems: Record<string, unknown>[] }>('GetSceneItemList', { sceneName: name });
					return {
						name,
						items: sceneItems.map((item) => ({
							id: item.sceneItemId,
							source: item.sourceName,
							kind: item.inputKind ?? item.sourceType,
							enabled: item.sceneItemEnabled,
						})),
					};
				}),
			);
			return { current: list.currentProgramSceneName, preview: list.currentPreviewSceneName, scenes };
		},
	}),

	defineTool({
		name: 'obs_scene_switch',
		title: 'Changer de scène',
		description: "Passe à une scène, avec la transition courante. preview=true la met en aperçu (mode studio) sans toucher au direct.",
		risk: 'write',
		input: { scene: z.string(), preview: z.boolean().optional() },
		async run({ scene, preview }, { obs }) {
			await obs.call(preview ? 'SetCurrentPreviewScene' : 'SetCurrentProgramScene', { sceneName: scene });
			return { current: scene, preview: !!preview };
		},
	}),

	defineTool({
		name: 'obs_scene_create',
		title: 'Créer une scène',
		description: 'Crée une scène vide.',
		risk: 'write',
		input: { scene: z.string() },
		run: ({ scene }, { obs }) => obs.call('CreateScene', { sceneName: scene }),
	}),

	defineTool({
		name: 'obs_scene_rename',
		title: 'Renommer une scène',
		description: 'Renomme une scène.',
		risk: 'write',
		input: { scene: z.string(), newName: z.string() },
		run: ({ scene, newName }, { obs }) => obs.call('SetSceneName', { sceneName: scene, newSceneName: newName }),
	}),

	defineTool({
		name: 'obs_scene_remove',
		title: 'Supprimer une scène',
		description: "Supprime définitivement une scène. Les sources qu'elle seule utilisait disparaissent aussi.",
		risk: 'sensitive',
		input: { scene: z.string() },
		run: ({ scene }, { obs }) => obs.call('RemoveScene', { sceneName: scene }),
	}),

	defineTool({
		name: 'obs_items',
		title: "Éléments d'une scène",
		description: "Détaille les éléments d'une scène ou d'un groupe : identifiant, source, visibilité, verrou, ordre et transformation complète.",
		risk: 'read',
		input: { scene: z.string(), group: z.boolean().optional().describe('Vrai si « scene » est un groupe') },
		async run({ scene, group }, { obs }) {
			const { sceneItems } = await obs.call<{ sceneItems: unknown[] }>(group ? 'GetGroupSceneItemList' : 'GetSceneItemList', { sceneName: scene });
			return sceneItems;
		},
	}),

	defineTool({
		name: 'obs_item_add',
		title: 'Ajouter une source à une scène',
		description: "Ajoute une source déjà existante à une scène (pour en créer une nouvelle, utilise obs_input_create). L'élément créé en haut de la pile peut être placé avec place.",
		risk: 'write',
		input: {
			scene: z.string(),
			source: z.string(),
			enabled: z.boolean().optional(),
			place: placementSchema.optional(),
		},
		async run({ scene, source, enabled, place }, { obs }) {
			const { sceneItemId } = await obs.call<{ sceneItemId: number }>('CreateSceneItem', {
				sceneName: scene,
				sourceName: source,
				sceneItemEnabled: enabled ?? true,
			});
			if (place) await applyPlacement(obs, scene, sceneItemId, place);
			return { sceneItemId };
		},
	}),

	defineTool({
		name: 'obs_item_update',
		title: 'Modifier un élément de scène',
		description:
			"Modifie un élément : visibilité, verrou, ordre (index, 0 = tout en bas), mode de fusion, placement simple (place) ou transformation brute (transform : positionX, positionY, scaleX, scaleY, rotation, cropLeft, cropTop, cropRight, cropBottom, alignment, boundsType, boundsWidth, boundsHeight, boundsAlignment).",
		risk: 'write',
		input: {
			scene: z.string(),
			item: itemReference,
			enabled: z.boolean().optional(),
			locked: z.boolean().optional(),
			index: z.number().int().min(0).optional(),
			blendMode: z
				.enum([
					'OBS_BLEND_NORMAL',
					'OBS_BLEND_ADDITIVE',
					'OBS_BLEND_SUBTRACT',
					'OBS_BLEND_SCREEN',
					'OBS_BLEND_MULTIPLY',
					'OBS_BLEND_LIGHTEN',
					'OBS_BLEND_DARKEN',
				])
				.optional(),
			place: placementSchema.optional(),
			transform: z.record(z.string(), z.unknown()).optional(),
		},
		async run({ scene, item, enabled, locked, index, blendMode, place, transform }, { obs }) {
			const sceneItemId = await resolveItemId(obs, scene, item);
			const target = { sceneName: scene, sceneItemId };
			if (transform) await obs.call('SetSceneItemTransform', { ...target, sceneItemTransform: transform });
			if (place) await applyPlacement(obs, scene, sceneItemId, place);
			if (enabled !== undefined) await obs.call('SetSceneItemEnabled', { ...target, sceneItemEnabled: enabled });
			if (locked !== undefined) await obs.call('SetSceneItemLocked', { ...target, sceneItemLocked: locked });
			if (index !== undefined) await obs.call('SetSceneItemIndex', { ...target, sceneItemIndex: index });
			if (blendMode) await obs.call('SetSceneItemBlendMode', { ...target, sceneItemBlendMode: blendMode });
			const { sceneItemTransform } = await obs.call<{ sceneItemTransform: unknown }>('GetSceneItemTransform', target);
			return { sceneItemId, transform: sceneItemTransform };
		},
	}),

	defineTool({
		name: 'obs_item_remove',
		title: 'Retirer un élément de scène',
		description: "Retire un élément d'une scène. La source continue d'exister si une autre scène l'utilise.",
		risk: 'sensitive',
		input: { scene: z.string(), item: itemReference },
		async run({ scene, item }, { obs }) {
			const sceneItemId = await resolveItemId(obs, scene, item);
			await obs.call('RemoveSceneItem', { sceneName: scene, sceneItemId });
			return { removed: sceneItemId };
		},
	}),

	defineTool({
		name: 'obs_item_advanced',
		title: "Réglages avancés d'un élément",
		description:
			"Réglages hors protocole WebSocket : filtre de mise à l'échelle (disable, point, bilinear, bicubic, lanczos, area) et transitions d'apparition/disparition. Nécessite le plugin natif.",
		risk: 'write',
		input: {
			scene: z.string(),
			item: itemReference,
			scaleFilter: z.enum(['disable', 'point', 'bilinear', 'bicubic', 'lanczos', 'area']).optional(),
			showTransition: z
				.object({ kind: z.string().describe('ex. fade_transition, vide pour retirer'), durationMs: z.number().int().optional(), settings: z.record(z.string(), z.unknown()).optional() })
				.optional(),
			hideTransition: z
				.object({ kind: z.string(), durationMs: z.number().int().optional(), settings: z.record(z.string(), z.unknown()).optional() })
				.optional(),
		},
		async run({ scene, item, ...rest }, { obs }) {
			const sceneItemId = await resolveItemId(obs, scene, item);
			return obs.vendor('set_item_advanced', { scene, sceneItemId, ...rest });
		},
	}),

	defineTool({
		name: 'obs_group',
		title: 'Groupes',
		description: "Crée un groupe (avec éventuellement des éléments existants) ou le dissout. Le protocole WebSocket ne sait pas le faire : nécessite le plugin natif.",
		risk: 'write',
		input: {
			action: z.enum(['create', 'ungroup']),
			scene: z.string(),
			name: z.string().optional().describe('create : nom du nouveau groupe'),
			items: z.array(itemReference).optional().describe('create : éléments à y placer'),
			group: itemReference.optional().describe('ungroup : groupe à dissoudre'),
		},
		async run({ action, scene, name, items, group }, { obs }) {
			if (action === 'create') {
				if (!name) throw new Error('Indique le nom du groupe.');
				const ids = await Promise.all((items ?? []).map((item) => resolveItemId(obs, scene, item)));
				return obs.vendor('create_group', { scene, name, sceneItemIds: ids.map((id) => ({ id })) });
			}
			if (group === undefined) throw new Error('Indique le groupe à dissoudre.');
			return obs.vendor('ungroup', { scene, sceneItemId: await resolveItemId(obs, scene, group) });
		},
	}),

	defineTool({
		name: 'obs_transitions',
		title: 'Transitions',
		description: 'Liste les transitions disponibles, la transition courante et sa durée.',
		risk: 'read',
		input: {},
		run: (_args, { obs }) => obs.call('GetSceneTransitionList'),
	}),

	defineTool({
		name: 'obs_transition_set',
		title: 'Régler la transition',
		description:
			"Change la transition courante, sa durée et ses réglages. Une transition doit déjà exister dans OBS pour être choisie : ni le protocole ni l'API des plugins ne permettent d'en ajouter à la liste. Si elle manque, demande à l'utilisateur de l'ajouter dans le dock Transitions de scène (+), puis configure-la ici.",
		risk: 'write',
		input: {
			name: z.string().optional(),
			durationMs: z.number().int().min(50).max(20000).optional(),
			settings: z.record(z.string(), z.unknown()).optional(),
		},
		async run({ name, durationMs, settings }, { obs }) {
			if (name) await obs.call('SetCurrentSceneTransition', { transitionName: name });
			if (durationMs) await obs.call('SetCurrentSceneTransitionDuration', { transitionDuration: durationMs });
			if (settings) await obs.call('SetCurrentSceneTransitionSettings', { transitionSettings: settings, overlay: true });
			return obs.call('GetCurrentSceneTransition');
		},
	}),

	defineTool({
		name: 'obs_transition_trigger',
		title: 'Lancer la transition',
		description: "Mode studio : envoie l'aperçu vers le direct.",
		risk: 'write',
		input: {},
		run: (_args, { obs }) => obs.call('TriggerStudioModeTransition'),
	}),

	defineTool({
		name: 'obs_studio_mode',
		title: 'Mode studio',
		description: 'Active ou désactive le mode studio (aperçu séparé du direct).',
		risk: 'write',
		input: { enabled: z.boolean() },
		run: ({ enabled }, { obs }) => obs.call('SetStudioModeEnabled', { studioModeEnabled: enabled }),
	}),
];
