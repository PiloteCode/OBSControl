// Modèle de données du bot Twitch.

export type Permission = 'everyone' | 'subscriber' | 'vip' | 'moderator' | 'broadcaster';

export interface ChatMessage {
	id: string;
	userId: string;
	login: string;
	displayName: string;
	text: string;
	isBroadcaster: boolean;
	isModerator: boolean;
	isVip: boolean;
	isSubscriber: boolean;
	color?: string;
	at: number;
}

/**
 * Actions OBS déclenchables depuis le chat ou les points de chaîne. Volontairement une liste fermée :
 * un spectateur ne doit jamais pouvoir provoquer une requête OBS arbitraire.
 */
export type BotAction =
	| { type: 'switch_scene'; scene: string }
	| { type: 'toggle_source'; scene: string; source: string; visible?: boolean; durationSec?: number }
	| { type: 'set_text'; source: string; text: string }
	| { type: 'restart_media'; source: string }
	| { type: 'hotkey'; name: string }
	| { type: 'mute_input'; input: string; muted?: boolean };

export interface BotCommand {
	name: string;
	aliases: string[];
	response: string;
	permission: Permission;
	cooldownGlobalSec: number;
	cooldownUserSec: number;
	enabled: boolean;
	actions: BotAction[];
	count: number;
	description?: string;
}

export interface BotTimer {
	id: string;
	message: string;
	intervalMin: number;
	minChatLines: number;
	enabled: boolean;
	onlyWhenLive: boolean;
}

export type ModerationAction = 'delete' | 'timeout';

export interface ModerationSettings {
	enabled: boolean;
	exemptVip: boolean;
	exemptSubscribers: boolean;
	/** Délai après sanction croissant : la récidive allonge l'exclusion temporaire. */
	escalate: boolean;
	timeoutSec: number;
	warnInChat: boolean;
	links: { enabled: boolean; action: ModerationAction; allowDomains: string[]; permitSec: number };
	caps: { enabled: boolean; action: ModerationAction; minLength: number; percent: number };
	bannedWords: { enabled: boolean; action: ModerationAction; words: string[] };
	symbols: { enabled: boolean; action: ModerationAction; minLength: number; percent: number };
	repetition: { enabled: boolean; action: ModerationAction; maxRepeats: number; windowSec: number };
}

export interface AiSettings {
	enabled: boolean;
	/** Modèle Claude utilisé pour répondre dans le chat. */
	model: string;
	persona: string;
	respondToMentions: boolean;
	permission: Permission;
	cooldownUserSec: number;
	cooldownGlobalSec: number;
	maxPerHour: number;
	contextMessages: number;
}

export interface EventTemplate {
	enabled: boolean;
	message: string;
}

export type BotEventType = 'follow' | 'subscribe' | 'resub' | 'gift' | 'cheer' | 'raid';

export interface RewardRule {
	reward: string;
	message: string;
	actions: BotAction[];
	enabled: boolean;
}

export interface AlertMedia {
	/** Fichier vidéo ou image affiché par l'overlay d'alertes. Vide si l'alerte n'a qu'une musique. */
	mediaPath: string;
	durationSec: number;
	/** Musique jouée avec l'alerte. */
	soundPath?: string;
}

/** Musique propre à une personne d'une liste. */
export interface PersonalSound {
	path: string;
	/** De 0 à 100. */
	volume?: number;
}

/** Ce que l'overlay doit jouer : une clé plutôt qu'un chemin de fichier. */
export interface AlertSoundCue {
	key: string;
	/** De 0 à 1. */
	volume: number;
	maxSec: number;
}

/**
 * Règle d'alerte personnalisée. Un Star tracker est une règle « viewer_joined » avec sa liste :
 * on peut en créer autant qu'on veut (stars, potes, modérateurs...), chacune avec son style.
 */
export interface AlertRule {
	id: string;
	name: string;
	enabled: boolean;
	trigger:
		| { type: 'viewer_joined'; logins: string[]; onlyWhenLive: boolean; cooldownMin: number }
		| { type: 'chat_keyword'; keywords: string[]; permission: Permission; cooldownSec: number };
	/** Petit titre de l'alerte, ex. « Une star est là ». */
	label: string;
	/** Ligne affichée sous le pseudo. Accepte $(user), $(login) et $(channel). */
	message: string;
	/** Message facultatif dans le chat. Mêmes variables. */
	chatMessage: string;
	mediaPath: string;
	durationSec: number;
	/** Musique de la règle : jouée pour les personnes qui n'en ont pas une à elles. */
	soundPath?: string;
	/** Volume de cette musique, de 0 à 100. */
	soundVolume?: number;
	/** Musiques propres à certaines personnes de la liste : pseudo vers musique. */
	personalSounds?: Record<string, PersonalSound>;
	/** Une musique plus longue s'arrête en fondu après ce temps. */
	soundMaxSec?: number;
}

/** Page affichée dans OBS par une source navigateur. */
export interface CustomWidget {
	id: string;
	name: string;
	html: string;
	css: string;
	js: string;
	width: number;
	height: number;
}

export interface BotSettings {
	enabled: boolean;
	prefix: string;
	commands: BotCommand[];
	timers: BotTimer[];
	disabledBuiltins: string[];
	moderation: ModerationSettings;
	ai: AiSettings;
	events: Record<BotEventType, EventTemplate>;
	autoShoutoutOnRaid: boolean;
	rewards: RewardRule[];
	alerts: Partial<Record<BotEventType, AlertMedia>>;
	alertRules: AlertRule[];
	widgets: CustomWidget[];
}

export interface BotAlert {
	type: BotEventType | 'custom';
	user: string;
	amount?: number;
	message?: string;
	media?: AlertMedia;
	/** Clé du média servi par l'overlay : le type d'événement, ou rule:<id>. */
	mediaKey?: string;
	/** Règle personnalisée : petit titre, durée et avatar. */
	ruleId?: string;
	label?: string;
	durationSec?: number;
	avatarUrl?: string;
	sound?: AlertSoundCue;
}

/** Modèle par défaut des réponses IA : voir AiSettings.model. */
export const DEFAULT_AI_MODEL = 'claude-opus-5-5';

export function defaultBotSettings(): BotSettings {
	return {
		enabled: true,
		prefix: '!',
		commands: [],
		timers: [],
		disabledBuiltins: [],
		moderation: {
			enabled: false,
			exemptVip: true,
			exemptSubscribers: false,
			escalate: true,
			timeoutSec: 60,
			warnInChat: true,
			links: { enabled: true, action: 'delete', allowDomains: ['twitch.tv', 'clips.twitch.tv', 'youtube.com', 'youtu.be'], permitSec: 60 },
			caps: { enabled: false, action: 'delete', minLength: 15, percent: 75 },
			bannedWords: { enabled: true, action: 'timeout', words: [] },
			symbols: { enabled: false, action: 'delete', minLength: 15, percent: 70 },
			repetition: { enabled: false, action: 'delete', maxRepeats: 3, windowSec: 30 },
		},
		ai: {
			enabled: false,
			model: DEFAULT_AI_MODEL,
			persona: 'Tu es le bot sympathique de cette chaîne Twitch. Tu réponds en français, avec humour et bienveillance, en une ou deux phrases courtes.',
			respondToMentions: true,
			permission: 'everyone',
			cooldownUserSec: 30,
			cooldownGlobalSec: 5,
			maxPerHour: 60,
			contextMessages: 10,
		},
		events: {
			follow: { enabled: true, message: 'Merci pour le follow $(user) !' },
			subscribe: { enabled: true, message: 'Merci pour ton abonnement $(user) !' },
			resub: { enabled: true, message: 'Merci $(user) pour tes $(months) mois d\'abonnement !' },
			gift: { enabled: true, message: 'Merci $(user) pour les $(amount) abonnements offerts !' },
			cheer: { enabled: true, message: 'Merci $(user) pour les $(amount) bits !' },
			raid: { enabled: true, message: 'Bienvenue au raid de $(user) et à ses $(amount) spectateurs !' },
		},
		autoShoutoutOnRaid: true,
		rewards: [],
		alerts: {},
		alertRules: [],
		widgets: [],
	};
}

/** Commandes intégrées, avec leur permission. */
export const BUILTIN_COMMANDS: Record<string, { permission: Permission; description: string }> = {
	commands: { permission: 'everyone', description: 'Liste les commandes' },
	uptime: { permission: 'everyone', description: 'Durée du direct' },
	followage: { permission: 'everyone', description: 'Depuis quand le spectateur suit la chaîne' },
	title: { permission: 'everyone', description: 'Affiche le titre ; les modérateurs peuvent le changer' },
	game: { permission: 'everyone', description: 'Affiche la catégorie ; les modérateurs peuvent la changer' },
	ask: { permission: 'everyone', description: 'Pose une question à l\'IA du bot' },
	clip: { permission: 'subscriber', description: 'Crée un clip' },
	so: { permission: 'moderator', description: 'Fait une dédicace à une chaîne' },
	marker: { permission: 'moderator', description: 'Ajoute un repère dans la VOD' },
	scene: { permission: 'moderator', description: 'Change de scène OBS' },
	permit: { permission: 'moderator', description: 'Autorise temporairement un spectateur à poster un lien' },
	addcom: { permission: 'moderator', description: 'Crée une commande' },
	editcom: { permission: 'moderator', description: 'Modifie une commande' },
	delcom: { permission: 'moderator', description: 'Supprime une commande' },
};

export function hasPermission(message: Pick<ChatMessage, 'isBroadcaster' | 'isModerator' | 'isVip' | 'isSubscriber'>, permission: Permission): boolean {
	if (message.isBroadcaster) return true;
	switch (permission) {
		case 'everyone':
			return true;
		case 'subscriber':
			return message.isSubscriber || message.isVip || message.isModerator;
		case 'vip':
			return message.isVip || message.isModerator;
		case 'moderator':
			return message.isModerator;
		case 'broadcaster':
			return false;
	}
}
