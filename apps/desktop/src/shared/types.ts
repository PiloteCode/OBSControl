// Types partagés entre le processus principal et l'interface.

export type ChatAutonomy = 'ask' | 'auto';

export interface AppSettings {
	twitchClientId: string;
	youtubeClientId: string;
	launchWithObs: boolean;
	/** Le son de la source d'alertes a été réglé : ce n'est fait qu'une fois, pour respecter un réglage changé à la main ensuite. */
	overlayAudioReady?: boolean;
	chat: {
		model: string;
		autonomy: ChatAutonomy;
	};
}

export interface SecretFlags {
	anthropicKey: boolean;
	youtubeSecret: boolean;
	youtubeConnected: boolean;
}

export type ChatEvent =
	| { type: 'status'; busy: boolean }
	| { type: 'text'; text: string }
	| { type: 'tool_start'; id: string; name: string; title: string; input: unknown; risk: 'read' | 'write' | 'sensitive' }
	| { type: 'tool_result'; id: string; isError: boolean; text: string; image?: string }
	| { type: 'approval'; id: string; name: string; title: string; input: unknown }
	| { type: 'approval_done'; id: string; approved: boolean }
	| { type: 'turn_end' }
	| { type: 'error'; message: string };

export interface SetupStatus {
	obs: { installed: boolean; path: string | null; version: string | null; running: boolean };
	plugin: { installed: boolean; path: string; available: boolean; loaded: boolean | null };
	webSocket: { enabled: boolean | null; port: number | null; hasPassword: boolean };
	mcp: { claudeCode: boolean; claudeDesktop: boolean; claudeCliFound: boolean };
}

export interface LogEntry {
	at: number;
	level: 'info' | 'warn' | 'error';
	message: string;
}
