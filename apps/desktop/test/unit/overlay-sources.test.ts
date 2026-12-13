// Ajout et réparation des sources navigateur dans OBS, face à un faux OBS.
import { ObsRequestError } from '@obscontrol/core';
import { describe, expect, it } from 'vitest';
import { addBrowserOverlay, configureOverlayAudio, repairOverlayUrls, upgradeAlertsSourceAudio } from '../../src/main/overlay-sources.js';

interface FakeInput {
	url: string;
	/** Source supprimée que la scène garde en mémoire : listée, mais impossible à ajouter. */
	zombie?: boolean;
}

function fakeObs(inputs: Record<string, FakeInput> = {}, scenes: Record<string, string[]> = { Jeu: [] }) {
	const calls: { type: string; data: any }[] = [];
	const obs = {
		call: async <T,>(type: string, data: any): Promise<T> => {
			calls.push({ type, data });
			const answer = (value: unknown) => value as T;
			switch (type) {
				case 'GetInputList':
					return answer({ inputs: Object.keys(inputs).map((inputName) => ({ inputName })) });
				case 'GetInputSettings':
					return answer({ inputSettings: { url: inputs[data.inputName]?.url } });
				case 'SetInputSettings':
					inputs[data.inputName]!.url = data.inputSettings.url;
					return answer({});
				case 'GetSceneItemList':
					return answer({ sceneItems: (scenes[data.sceneName] ?? []).map((sourceName) => ({ sourceName })) });
				case 'CreateSceneItem':
					if (inputs[data.sourceName]?.zombie) throw new ObsRequestError('CreateSceneItem : Failed to create the scene item. (code 700)', 700);
					scenes[data.sceneName]!.push(data.sourceName);
					return answer({});
				case 'CreateInput':
					inputs[data.inputName] = { url: data.inputSettings.url };
					scenes[data.sceneName]!.push(data.inputName);
					return answer({});
				default:
					throw new Error(`requête inattendue : ${type}`);
			}
		},
	};
	return { obs, inputs, scenes, calls };
}

const URL_A = 'http://127.0.0.1:47800/overlay/alerts';

describe('ajout à une scène', () => {
	it('crée la source si elle n\'existe pas', async () => {
		const { obs, scenes, inputs } = fakeObs();
		await addBrowserOverlay(obs, 'Jeu', 'OBSControl - Alertes', URL_A, 1920, 1080);
		expect(scenes.Jeu).toEqual(['OBSControl - Alertes']);
		expect(inputs['OBSControl - Alertes']?.url).toBe(URL_A);
	});

	it('réutilise la même source dans une autre scène', async () => {
		const { obs, scenes, calls } = fakeObs({ 'OBSControl - Alertes': { url: URL_A } }, { Jeu: ['OBSControl - Alertes'], Pause: [] });
		await addBrowserOverlay(obs, 'Pause', 'OBSControl - Alertes', URL_A, 1920, 1080);
		expect(scenes.Pause).toEqual(['OBSControl - Alertes']);
		expect(calls.some((call) => call.type === 'CreateInput')).toBe(false);
	});

	it('un deuxième clic ne crée pas de doublon, mais remet l\'adresse à jour', async () => {
		const { obs, scenes, inputs } = fakeObs({ 'OBSControl - Alertes': { url: 'http://127.0.0.1:1111/overlay/alerts' } }, { Jeu: ['OBSControl - Alertes'] });
		await addBrowserOverlay(obs, 'Jeu', 'OBSControl - Alertes', URL_A, 1920, 1080);
		expect(scenes.Jeu).toEqual(['OBSControl - Alertes']);
		expect(inputs['OBSControl - Alertes']?.url).toBe(URL_A);
	});

	it('une source supprimée mais encore listée par OBS est remplacée', async () => {
		const { obs, scenes } = fakeObs({ 'OBSControl - Alertes': { url: URL_A, zombie: true }, 'OBSControl - Alertes 2': { url: URL_A } });
		await addBrowserOverlay(obs, 'Jeu', 'OBSControl - Alertes', URL_A, 1920, 1080);
		expect(scenes.Jeu).toEqual(['OBSControl - Alertes 3']);
	});

	it('une autre erreur n\'est pas masquée', async () => {
		const { obs } = fakeObs({ 'OBSControl - Alertes': { url: URL_A } });
		const failing = {
			call: async <T,>(type: string, data: unknown): Promise<T> => {
				if (type === 'CreateSceneItem') throw new Error('connexion perdue');
				return obs.call<T>(type, data);
			},
		};
		await expect(addBrowserOverlay(failing, 'Jeu', 'OBSControl - Alertes', URL_A, 1920, 1080)).rejects.toThrow('connexion perdue');
	});
});

describe('sortie du son des alertes', () => {
	/** Faux OBS réduit à ce qui compte ici : les captures de l'audio du bureau, et ce que l'application règle. */
	function audioObs(options: { desktop1?: string | null; desktop2?: string | null; captures?: string[]; muted?: string[]; sources?: string[] } = {}) {
		const applied: { settings?: any; monitor?: string } = {};
		const obs = {
			call: async <T,>(type: string, data: any): Promise<T> => {
				const answer = (value: unknown) => value as T;
				switch (type) {
					case 'GetSpecialInputs':
						return answer({ desktop1: options.desktop1 ?? null, desktop2: options.desktop2 ?? null, mic1: 'Micro' });
					case 'GetInputList':
						if (data.inputKind === 'wasapi_output_capture') return answer({ inputs: (options.captures ?? []).map((inputName) => ({ inputName })) });
						return answer({ inputs: (options.sources ?? ['OBSControl - Alertes']).map((inputName) => ({ inputName })) });
					case 'GetInputMute':
						return answer({ inputMuted: (options.muted ?? []).includes(data.inputName) });
					case 'SetInputSettings':
						applied.settings = data;
						return answer({});
					case 'SetInputAudioMonitorType':
						applied.monitor = data.monitorType;
						return answer({});
					default:
						throw new Error(`requête inattendue : ${type}`);
				}
			},
		};
		return { obs, applied };
	}

	it('sans capture du bureau, le son passe par OBS : stream et casque', async () => {
		const { obs, applied } = audioObs();
		expect(await configureOverlayAudio(obs, 'OBSControl - Alertes')).toBe('obs');
		expect(applied.settings).toMatchObject({ inputName: 'OBSControl - Alertes', inputSettings: { reroute_audio: true }, overlay: true });
		expect(applied.monitor).toBe('OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT');
	});

	it("audio du bureau muet et captures par application : même chose, sinon rien n'irait au stream", async () => {
		const { obs, applied } = audioObs({ desktop1: 'Audio du bureau', captures: ['Audio du bureau - Scène'], muted: ['Audio du bureau', 'Audio du bureau - Scène'] });
		expect(await configureOverlayAudio(obs, 'OBSControl - Alertes')).toBe('obs');
		expect(applied.settings.inputSettings.reroute_audio).toBe(true);
	});

	it("audio du bureau actif : le son passe par Windows, pour ne pas s'entendre en double", async () => {
		const { obs, applied } = audioObs({ desktop1: 'Audio du bureau' });
		expect(await configureOverlayAudio(obs, 'OBSControl - Alertes')).toBe('desktop');
		expect(applied.settings.inputSettings.reroute_audio).toBe(false);
		expect(applied.monitor).toBe('OBS_MONITORING_TYPE_NONE');
	});

	it('une capture du bureau active dans une scène compte aussi', async () => {
		const { obs } = audioObs({ desktop1: 'Audio du bureau', captures: ['Bureau - Scène'], muted: ['Audio du bureau'] });
		expect(await configureOverlayAudio(obs, 'OBSControl - Alertes')).toBe('desktop');
	});

	it('la source existante est mise à niveau, et rien ne se passe si elle est absente', async () => {
		const present = audioObs();
		expect(await upgradeAlertsSourceAudio(present.obs)).toBe('obs');
		expect(present.applied.settings.inputSettings.reroute_audio).toBe(true);

		const absent = audioObs({ sources: ['Alert Box'] });
		expect(await upgradeAlertsSourceAudio(absent.obs)).toBeNull();
		expect(absent.applied.settings).toBeUndefined();
	});
});

describe('réparation au changement de port', () => {
	it("rebranche les sources de l'application vers le nouveau port", async () => {
		const { obs, inputs } = fakeObs({
			'OBSControl - Alertes': { url: 'http://127.0.0.1:49876/overlay/alerts' },
			'OBSControl - Chat': { url: 'http://127.0.0.1:49876/overlay/chat' },
			'OBSControl - Stars': { url: 'http://127.0.0.1:49876/overlay/widget/ab12' },
		});
		expect(await repairOverlayUrls(obs, 47800)).toHaveLength(3);
		expect(inputs['OBSControl - Alertes']?.url).toBe('http://127.0.0.1:47800/overlay/alerts');
		expect(inputs['OBSControl - Chat']?.url).toBe('http://127.0.0.1:47800/overlay/chat');
		expect(inputs['OBSControl - Stars']?.url).toBe('http://127.0.0.1:47800/overlay/widget/ab12');
	});

	it('ne touche à rien si le port est déjà le bon', async () => {
		const { obs, calls } = fakeObs({ 'OBSControl - Alertes': { url: URL_A } });
		expect(await repairOverlayUrls(obs, 47800)).toEqual([]);
		expect(calls.some((call) => call.type === 'SetInputSettings')).toBe(false);
	});

	it("ne touche jamais aux autres sources, même locales", async () => {
		const others = {
			'Alert Box': { url: 'https://streamlabs.com/alert-box/v3/xyz' },
			'Mon outil': { url: 'http://127.0.0.1:8080/overlay/alerts' },
			'OBSControl - Renommée à la main': { url: 'http://127.0.0.1:8080/autre/page' },
			'OBSControl - Autre hôte': { url: 'http://example.com:8080/overlay/alerts' },
		};
		const { obs, inputs } = fakeObs(structuredClone(others));
		expect(await repairOverlayUrls(obs, 47800)).toEqual([]);
		expect(inputs).toEqual(others);
	});
});
