// Exécute les actions OBS déclenchées par le chat ou les points de chaîne.
import type { ObsConnection } from '../obs/connection.js';
import type { BotAction } from './types.js';

export async function runObsAction(obs: ObsConnection, action: BotAction, render: (text: string) => Promise<string>): Promise<void> {
	switch (action.type) {
		case 'switch_scene':
			await obs.call('SetCurrentProgramScene', { sceneName: action.scene });
			return;
		case 'toggle_source': {
			const { sceneItemId } = await obs.call<{ sceneItemId: number }>('GetSceneItemId', { sceneName: action.scene, sourceName: action.source });
			const target = { sceneName: action.scene, sceneItemId };
			const { sceneItemEnabled } = await obs.call<{ sceneItemEnabled: boolean }>('GetSceneItemEnabled', target);
			const next = action.visible ?? !sceneItemEnabled;
			await obs.call('SetSceneItemEnabled', { ...target, sceneItemEnabled: next });
			if (action.durationSec) {
				const timer = setTimeout(() => {
					obs.call('SetSceneItemEnabled', { ...target, sceneItemEnabled: !next }).catch(() => {});
				}, action.durationSec * 1000);
				timer.unref?.();
			}
			return;
		}
		case 'set_text':
			await obs.call('SetInputSettings', { inputName: action.source, inputSettings: { text: await render(action.text) }, overlay: true });
			return;
		case 'restart_media':
			await obs.call('TriggerMediaInputAction', { inputName: action.source, mediaAction: 'OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART' });
			return;
		case 'hotkey':
			await obs.call('TriggerHotkeyByName', { hotkeyName: action.name });
			return;
		case 'mute_input':
			if (action.muted === undefined) await obs.call('ToggleInputMute', { inputName: action.input });
			else await obs.call('SetInputMute', { inputName: action.input, inputMuted: action.muted });
			return;
	}
}
