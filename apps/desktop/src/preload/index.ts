// Pont minimal entre l'interface et le processus principal.
import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';

const ALLOWED_CHANNELS = new Set(['obs:state', 'obs:vendor', 'obs:event', 'bot:status', 'bot:accounts', 'bot:chat', 'bot:log', 'bot:presence', 'chat:event']);

contextBridge.exposeInMainWorld('obscontrol', {
	call: (method: string, params?: unknown) => ipcRenderer.invoke('rpc', method, params),
	on: (channel: string, listener: (payload: unknown) => void) => {
		if (!ALLOWED_CHANNELS.has(channel)) throw new Error(`Canal non autorisé : ${channel}`);
		const wrapped = (_event: IpcRendererEvent, payload: unknown) => listener(payload);
		ipcRenderer.on(channel, wrapped);
		return () => ipcRenderer.removeListener(channel, wrapped);
	},
});
