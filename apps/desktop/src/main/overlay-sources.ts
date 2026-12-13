// Sources navigateur créées dans OBS pour les overlays et les widgets.
import { ObsRequestError, type ObsConnection } from '@obscontrol/core';

type Obs = Pick<ObsConnection, 'call'>;

/** Préfixe des sources créées par l'application : les autres ne sont jamais modifiées. */
export const OVERLAY_SOURCE_PREFIX = 'OBSControl - ';

/** Nom de la source des alertes, la seule à jouer du son. */
export const ALERTS_SOURCE = `${OVERLAY_SOURCE_PREFIX}Alertes`;

/**
 * - obs : le son passe par OBS, donc dans le stream, et par l'écoute, donc dans le casque.
 * - desktop : le son sort par Windows, et la capture de l'audio du bureau l'envoie au stream.
 */
export type OverlayAudioMode = 'obs' | 'desktop';

const OVERLAY_URL = /^http:\/\/127\.0\.0\.1:(\d+)(\/overlay\/(?:alerts|chat|widget\/[^?#]+))$/;

/**
 * Ajoute une source navigateur à une scène. Sans effet de double : si la source est déjà dans la scène,
 * seule son adresse est remise à jour. Si elle existe ailleurs, c'est la même source qui est réutilisée.
 */
export async function addBrowserOverlay(obs: Obs, scene: string, inputName: string, url: string, width: number, height: number): Promise<string> {
	const { inputs } = await obs.call<{ inputs: { inputName: string }[] }>('GetInputList', { inputKind: 'browser_source' });
	let name = inputName;

	if (inputs.some((input) => input.inputName === inputName)) {
		await obs.call('SetInputSettings', { inputName, inputSettings: { url, width, height }, overlay: true });
		const { sceneItems } = await obs.call<{ sceneItems: { sourceName: string }[] }>('GetSceneItemList', { sceneName: scene });
		if (sceneItems.some((item) => item.sourceName === inputName)) return inputName;
		try {
			await obs.call('CreateSceneItem', { sceneName: scene, sourceName: inputName, sceneItemEnabled: true });
			return inputName;
		} catch (error) {
			if (!(error instanceof ObsRequestError)) throw error;
			// OBS garde en mémoire une source supprimée tant que la scène qui la contient n'a pas été affichée :
			// elle reste listée mais ne peut plus être ajoutée. On en crée une nouvelle à côté.
			name = freeName(inputName, inputs);
		}
	}

	await obs.call('CreateInput', {
		sceneName: scene,
		inputName: name,
		inputKind: 'browser_source',
		inputSettings: { url, width, height, reroute_audio: false, shutdown: false },
		sceneItemEnabled: true,
	});
	return name;
}

/** Vrai si OBS enregistre le son du bureau : une écoute y serait capturée une seconde fois et s'entendrait en double. */
async function desktopAudioIsCaptured(obs: Obs): Promise<boolean> {
	const special = await obs.call<Record<string, string | null>>('GetSpecialInputs');
	const { inputs } = await obs.call<{ inputs: { inputName: string }[] }>('GetInputList', { inputKind: 'wasapi_output_capture' });
	const names = new Set([special.desktop1, special.desktop2, ...inputs.map((input) => input.inputName)].filter((name): name is string => !!name));
	for (const inputName of names) {
		const { inputMuted } = await obs.call<{ inputMuted: boolean }>('GetInputMute', { inputName });
		if (!inputMuted) return true;
	}
	return false;
}

/**
 * Règle la sortie du son d'une source. Le réglage par défaut d'une source navigateur envoie le son à Windows :
 * sans capture du bureau, les spectateurs n'entendraient rien.
 */
export async function configureOverlayAudio(obs: Obs, inputName: string): Promise<OverlayAudioMode> {
	const captured = await desktopAudioIsCaptured(obs);
	await obs.call('SetInputSettings', { inputName, inputSettings: { reroute_audio: !captured }, overlay: true });
	await obs.call('SetInputAudioMonitorType', { inputName, monitorType: captured ? 'OBS_MONITORING_TYPE_NONE' : 'OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT' });
	return captured ? 'desktop' : 'obs';
}

/** Une source créée par une version sans musique n'a pas ce réglage. Rend le mode choisi, ou null si la source n'existe pas. */
export async function upgradeAlertsSourceAudio(obs: Obs): Promise<OverlayAudioMode | null> {
	const { inputs } = await obs.call<{ inputs: { inputName: string }[] }>('GetInputList', { inputKind: 'browser_source' });
	return inputs.some((input) => input.inputName === ALERTS_SOURCE) ? configureOverlayAudio(obs, ALERTS_SOURCE) : null;
}

function freeName(base: string, inputs: { inputName: string }[]): string {
	for (let index = 2; ; index++) {
		const candidate = `${base} ${index}`;
		if (!inputs.some((input) => input.inputName === candidate)) return candidate;
	}
}

/**
 * Le serveur local change de port si le sien est occupé : les sources déjà en place pointeraient alors
 * vers le vide, sans aucun message. On les rebranche à la connexion. Rend les noms des sources corrigées.
 */
export async function repairOverlayUrls(obs: Obs, port: number): Promise<string[]> {
	const { inputs } = await obs.call<{ inputs: { inputName: string }[] }>('GetInputList', { inputKind: 'browser_source' });
	const repaired: string[] = [];
	for (const { inputName } of inputs) {
		if (!inputName.startsWith(OVERLAY_SOURCE_PREFIX)) continue;
		const { inputSettings } = await obs.call<{ inputSettings: { url?: unknown } }>('GetInputSettings', { inputName });
		const match = OVERLAY_URL.exec(String(inputSettings.url ?? ''));
		if (!match || Number(match[1]) === port) continue;
		await obs.call('SetInputSettings', { inputName, inputSettings: { url: `http://127.0.0.1:${port}${match[2]}` }, overlay: true });
		repaired.push(inputName);
	}
	return repaired;
}
