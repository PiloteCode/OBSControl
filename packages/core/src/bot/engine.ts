// Moteur du bot : indépendant du réseau, entièrement piloté par les services injectés.
import { soundCueForEvent, soundCueForRule } from './alert-sounds.js';
import { checkModeration, containsBannedWord, newModerationState, normalizeForMatch, stripLinks, type ModerationState, type Violation } from './moderation.js';
import { formatDuration, formatSince, randomBetween, renderTemplate, sanitizeOutgoing, type TemplateResolver } from './template.js';
import {
	BUILTIN_COMMANDS,
	hasPermission,
	type AlertRule,
	type BotAction,
	type BotAlert,
	type BotCommand,
	type BotEventType,
	type BotSettings,
	type ChatMessage,
	type Permission,
} from './types.js';

export interface AiRequest {
	question: string;
	user: string;
	persona: string;
	model: string;
	channel: string;
	recentChat: { user: string; text: string }[];
}

export interface BotServices {
	botUserId(): string | null;
	botLogin(): string | null;
	channelName(): string;
	say(text: string, replyToId?: string): Promise<void>;
	deleteMessage(messageId: string): Promise<void>;
	timeoutUser(userId: string, seconds: number, reason: string): Promise<void>;
	channelInfo(): Promise<{ title: string; game: string }>;
	streamInfo(): Promise<{ live: boolean; viewers: number; startedAt: string | null }>;
	updateChannel(change: { title?: string; game?: string }): Promise<void>;
	followedAt(userId: string): Promise<string | null>;
	createClip(): Promise<string>;
	createMarker(description?: string): Promise<void>;
	shoutout(login: string): Promise<boolean>;
	listScenes(): Promise<string[]>;
	switchScene(scene: string): Promise<void>;
	runAction(action: BotAction, render: (text: string) => Promise<string>): Promise<void>;
	askAi(request: AiRequest): Promise<string>;
	/** Enregistre les réglages après une modification. */
	persist(settings: BotSettings): void;
	alert(alert: BotAlert): void;
	log(level: 'info' | 'warn' | 'error', message: string): void;
	now?(): number;
}

const RECENT_CHAT_SIZE = 100;
const TIMEOUT_MAX_SEC = 86_400;

function parseCommandLine(text: string, prefix: string): { name: string; args: string[]; rest: string } | null {
	if (!text.startsWith(prefix)) return null;
	const body = text.slice(prefix.length).trim();
	if (!body) return null;
	const [first, ...args] = body.split(/\s+/);
	if (!first) return null;
	return { name: first.toLowerCase(), args, rest: args.join(' ') };
}

function stripAt(value: string): string {
	return value.replace(/^@/, '');
}

export class BotEngine {
	private readonly cooldowns = new Map<string, number>();
	private readonly strikes = new Map<string, number>();
	private readonly moderationState: ModerationState = newModerationState();
	private readonly recent: ChatMessage[] = [];
	private readonly timerLastSent = new Map<string, number>();
	private readonly timerLinesSince = new Map<string, number>();
	private aiCalls: number[] = [];
	private live = false;

	constructor(
		public settings: BotSettings,
		private readonly services: BotServices,
	) {}

	private now(): number {
		return this.services.now?.() ?? Date.now();
	}

	get recentMessages(): readonly ChatMessage[] {
		return this.recent;
	}

	setLive(live: boolean): void {
		this.live = live;
	}

	/** Point d'entrée de chaque message du chat. Ne lève jamais : un échec ne doit pas arrêter le bot. */
	async handleMessage(message: ChatMessage): Promise<void> {
		this.recent.push(message);
		if (this.recent.length > RECENT_CHAT_SIZE) this.recent.shift();

		const ownId = this.services.botUserId();
		if (ownId && message.userId === ownId) return;
		if (!this.settings.enabled) return;

		for (const timer of this.settings.timers) {
			this.timerLinesSince.set(timer.id, (this.timerLinesSince.get(timer.id) ?? 0) + 1);
		}

		try {
			const violation = checkModeration(message, this.settings.moderation, this.moderationState, this.now());
			if (violation) {
				await this.applyViolation(message, violation);
				return;
			}

			await this.checkKeywordRules(message);

			const parsed = parseCommandLine(message.text, this.settings.prefix);
			if (parsed && (await this.runCommand(message, parsed))) return;

			if (this.settings.ai.enabled && this.settings.ai.respondToMentions && this.mentionsBot(message.text)) {
				await this.answerWithAi(message, this.removeMention(message.text));
			}
		} catch (error) {
			this.services.log('error', `Message de ${message.login} : ${error instanceof Error ? error.message : String(error)}`);
		}
	}

	private mentionsBot(text: string): boolean {
		const login = this.services.botLogin();
		return !!login && new RegExp(`(^|\\W)@${login}\\b`, 'i').test(text);
	}

	private removeMention(text: string): string {
		const login = this.services.botLogin();
		return login ? text.replace(new RegExp(`@${login}\\b`, 'gi'), '').trim() : text;
	}

	// --- Modération ---------------------------------------------------------

	private async applyViolation(message: ChatMessage, violation: Violation): Promise<void> {
		const { moderation } = this.settings;
		const strikes = (this.strikes.get(message.login) ?? 0) + 1;
		this.strikes.set(message.login, strikes);

		// Récidive : un simple effacement devient une exclusion temporaire de plus en plus longue.
		const escalated = moderation.escalate && strikes > 1;
		if (violation.action === 'timeout' || escalated) {
			const seconds = Math.min(moderation.timeoutSec * (moderation.escalate ? 2 ** (strikes - 1) : 1), TIMEOUT_MAX_SEC);
			await this.services.timeoutUser(message.userId, seconds, violation.reason);
		} else {
			await this.services.deleteMessage(message.id);
		}

		this.services.log('info', `Modération de ${message.login} (${violation.rule}, infraction ${strikes})`);
		if (moderation.warnInChat) await this.say(`@${message.displayName} ${violation.reason}`);
	}

	// --- Commandes ----------------------------------------------------------

	private findCustomCommand(name: string): BotCommand | undefined {
		return this.settings.commands.find((command) => command.name === name || command.aliases.includes(name));
	}

	private async runCommand(message: ChatMessage, parsed: { name: string; args: string[]; rest: string }): Promise<boolean> {
		const custom = this.findCustomCommand(parsed.name);
		if (custom) {
			if (custom.enabled) await this.runCustomCommand(message, custom, parsed);
			return true;
		}

		const builtin = BUILTIN_COMMANDS[parsed.name];
		if (!builtin || this.settings.disabledBuiltins.includes(parsed.name)) return false;
		if (!hasPermission(message, builtin.permission)) return true;
		await this.runBuiltin(message, parsed);
		return true;
	}

	/** Vrai si la commande est utilisable, et lance son délai. Modérateurs et streamer ne sont pas limités. */
	private consumeCooldown(key: string, message: ChatMessage, globalSec: number, userSec: number): boolean {
		if (message.isBroadcaster || message.isModerator) return true;
		const now = this.now();
		const globalKey = `g:${key}`;
		const userKey = `u:${key}:${message.userId}`;
		if ((this.cooldowns.get(globalKey) ?? 0) > now || (this.cooldowns.get(userKey) ?? 0) > now) return false;
		if (globalSec > 0) this.cooldowns.set(globalKey, now + globalSec * 1000);
		if (userSec > 0) this.cooldowns.set(userKey, now + userSec * 1000);
		return true;
	}

	private async runCustomCommand(message: ChatMessage, command: BotCommand, parsed: { args: string[]; rest: string }): Promise<void> {
		if (!hasPermission(message, command.permission)) return;
		if (!this.consumeCooldown(`cmd:${command.name}`, message, command.cooldownGlobalSec, command.cooldownUserSec)) return;

		command.count++;
		this.services.persist(this.settings);

		const resolver = this.resolverFor(message, parsed, command);
		const render = (text: string) => renderTemplate(text, resolver);

		for (const action of command.actions) {
			try {
				await this.services.runAction(action, render);
			} catch (error) {
				this.services.log('error', `Commande ${command.name} : ${error instanceof Error ? error.message : String(error)}`);
			}
		}
		if (command.response) await this.say(await render(command.response));
	}

	private resolverFor(message: ChatMessage, parsed: { args: string[]; rest: string }, command?: BotCommand): TemplateResolver {
		return (name, argument) => {
			if (/^[1-9]$/.test(name)) return parsed.args[Number(name) - 1] ?? '';
			switch (name) {
				case 'user':
					return message.displayName;
				case 'touser':
					return parsed.args[0] ? stripAt(parsed.args[0]) : message.displayName;
				case 'args':
					return parsed.rest;
				case 'count':
					return String(command?.count ?? 0);
				case 'random':
					return randomBetween(argument);
				case 'channel':
					return this.services.channelName();
				case 'uptime':
					return this.uptimeText();
				case 'viewers':
					return this.services.streamInfo().then((stream) => String(stream.viewers));
				case 'title':
					return this.services.channelInfo().then((channel) => channel.title);
				case 'game':
					return this.services.channelInfo().then((channel) => channel.game);
				case 'followage':
					return this.followageText(message);
				default:
					return undefined;
			}
		};
	}

	private async uptimeText(): Promise<string> {
		const stream = await this.services.streamInfo();
		if (!stream.live || !stream.startedAt) return 'hors ligne';
		return formatDuration(this.now() - new Date(stream.startedAt).getTime());
	}

	private async followageText(message: ChatMessage): Promise<string> {
		const followedAt = await this.services.followedAt(message.userId);
		return followedAt ? formatSince(new Date(followedAt), new Date(this.now())) : 'ne suit pas encore la chaîne';
	}

	private async runBuiltin(message: ChatMessage, parsed: { name: string; args: string[]; rest: string }): Promise<void> {
		const isMod = hasPermission(message, 'moderator');
		switch (parsed.name) {
			case 'commands': {
				if (!this.consumeCooldown('builtin:commands', message, 30, 0)) return;
				const custom = this.settings.commands.filter((command) => command.enabled && hasPermission(message, command.permission));
				const names = custom.map((command) => this.settings.prefix + command.name);
				await this.say(names.length ? `Commandes : ${names.join(' ')}` : 'Aucune commande personnalisée pour le moment.');
				return;
			}
			case 'uptime': {
				if (!this.consumeCooldown('builtin:uptime', message, 10, 0)) return;
				const uptime = await this.uptimeText();
				await this.say(uptime === 'hors ligne' ? 'La chaîne est hors ligne.' : `En direct depuis ${uptime}.`);
				return;
			}
			case 'followage': {
				if (!this.consumeCooldown('builtin:followage', message, 0, 30)) return;
				const followedAt = await this.services.followedAt(message.userId);
				await this.say(
					followedAt
						? `@${message.displayName} suit la chaîne depuis ${formatSince(new Date(followedAt), new Date(this.now()))}.`
						: `@${message.displayName} ne suit pas encore la chaîne.`,
				);
				return;
			}
			case 'title': {
				if (parsed.rest && isMod) {
					await this.services.updateChannel({ title: parsed.rest });
					await this.say(`Titre mis à jour : ${parsed.rest}`);
				} else if (this.consumeCooldown('builtin:title', message, 10, 0)) {
					await this.say(`Titre : ${(await this.services.channelInfo()).title}`);
				}
				return;
			}
			case 'game': {
				if (parsed.rest && isMod) {
					await this.services.updateChannel({ game: parsed.rest });
					await this.say(`Catégorie mise à jour : ${(await this.services.channelInfo()).game}`);
				} else if (this.consumeCooldown('builtin:game', message, 10, 0)) {
					await this.say(`Catégorie : ${(await this.services.channelInfo()).game}`);
				}
				return;
			}
			case 'ask': {
				if (!this.settings.ai.enabled) return;
				if (!parsed.rest) {
					await this.say(`@${message.displayName} pose ta question : ${this.settings.prefix}ask ta question`);
					return;
				}
				await this.answerWithAi(message, parsed.rest);
				return;
			}
			case 'clip': {
				if (!this.consumeCooldown('builtin:clip', message, 30, 60)) return;
				const url = await this.services.createClip();
				await this.say(`Clip créé par ${message.displayName} : ${url}`);
				return;
			}
			case 'so': {
				const target = parsed.args[0] ? stripAt(parsed.args[0]) : '';
				if (!target) {
					await this.say(`Utilisation : ${this.settings.prefix}so pseudo`);
					return;
				}
				const found = await this.services.shoutout(target);
				await this.say(found ? `Allez voir ${target} : https://twitch.tv/${target.toLowerCase()}` : `Chaîne introuvable : ${target}`);
				return;
			}
			case 'marker': {
				await this.services.createMarker(parsed.rest);
				await this.say('Repère ajouté à la VOD.');
				return;
			}
			case 'scene': {
				const scenes = await this.services.listScenes();
				if (!parsed.rest) {
					await this.say(`Scènes : ${scenes.join(', ')}`);
					return;
				}
				const wanted = parsed.rest.toLowerCase();
				const scene = scenes.find((name) => name.toLowerCase() === wanted);
				if (!scene) {
					await this.say(`Scène inconnue. Disponibles : ${scenes.join(', ')}`);
					return;
				}
				await this.services.switchScene(scene);
				await this.say(`Scène : ${scene}`);
				return;
			}
			case 'permit': {
				const target = parsed.args[0] ? stripAt(parsed.args[0]).toLowerCase() : '';
				if (!target) return;
				const seconds = this.settings.moderation.links.permitSec;
				this.moderationState.permits.set(target, this.now() + seconds * 1000);
				await this.say(`${target} peut poster un lien pendant ${seconds} secondes.`);
				return;
			}
			case 'addcom':
			case 'editcom':
				await this.editCommand(parsed);
				return;
			case 'delcom': {
				const name = parsed.args[0]?.replace(this.settings.prefix, '').toLowerCase();
				if (!name) return;
				const before = this.settings.commands.length;
				this.settings.commands = this.settings.commands.filter((command) => command.name !== name);
				if (this.settings.commands.length === before) {
					await this.say(`Commande inconnue : ${name}`);
					return;
				}
				this.services.persist(this.settings);
				await this.say(`Commande ${this.settings.prefix}${name} supprimée.`);
				return;
			}
		}
	}

	private async editCommand(parsed: { name: string; args: string[] }): Promise<void> {
		const name = parsed.args[0]?.replace(this.settings.prefix, '').toLowerCase();
		const response = parsed.args.slice(1).join(' ');
		if (!name || !response) {
			await this.say(`Utilisation : ${this.settings.prefix}${parsed.name} nom réponse`);
			return;
		}
		if (BUILTIN_COMMANDS[name]) {
			await this.say(`${this.settings.prefix}${name} est une commande intégrée.`);
			return;
		}
		const existing = this.findCustomCommand(name);
		if (parsed.name === 'addcom' && existing) {
			await this.say(`${this.settings.prefix}${name} existe déjà : utilise ${this.settings.prefix}editcom.`);
			return;
		}
		if (parsed.name === 'editcom' && !existing) {
			await this.say(`Commande inconnue : ${name}`);
			return;
		}
		this.upsertCommand({ name, response });
		await this.say(`Commande ${this.settings.prefix}${name} ${existing ? 'modifiée' : 'créée'}.`);
	}

	/** Crée ou modifie une commande en gardant les champs non précisés. */
	upsertCommand(input: Partial<BotCommand> & { name: string }): BotCommand {
		const name = input.name.replace(/^[!/.]/, '').trim().toLowerCase();
		if (!/^[\p{L}\p{N}_-]+$/u.test(name)) throw new Error(`Nom de commande invalide : ${input.name}`);
		const existing = this.settings.commands.find((command) => command.name === name);
		const command: BotCommand = {
			aliases: [],
			response: '',
			permission: 'everyone' as Permission,
			cooldownGlobalSec: 5,
			cooldownUserSec: 0,
			enabled: true,
			actions: [],
			count: 0,
			...existing,
			...input,
			name,
		};
		if (existing) Object.assign(existing, command);
		else this.settings.commands.push(command);
		this.services.persist(this.settings);
		return existing ?? command;
	}

	removeCommand(rawName: string): boolean {
		const name = rawName.replace(/^[!/.]/, '').toLowerCase();
		const before = this.settings.commands.length;
		this.settings.commands = this.settings.commands.filter((command) => command.name !== name);
		const removed = this.settings.commands.length !== before;
		if (removed) this.services.persist(this.settings);
		return removed;
	}

	// --- IA -----------------------------------------------------------------

	private async answerWithAi(message: ChatMessage, question: string): Promise<void> {
		const { ai } = this.settings;
		if (!question || !hasPermission(message, ai.permission)) return;
		if (!this.consumeCooldown('ai', message, ai.cooldownGlobalSec, ai.cooldownUserSec)) return;

		// Plafond horaire : le coût de l'API dépend de l'activité d'inconnus, il doit rester borné.
		const now = this.now();
		this.aiCalls = this.aiCalls.filter((at) => now - at < 3_600_000);
		if (this.aiCalls.length >= ai.maxPerHour) {
			this.services.log('warn', 'Plafond horaire de réponses IA atteint.');
			return;
		}
		this.aiCalls.push(now);

		const ownId = this.services.botUserId();
		const context = this.recent
			.filter((entry) => entry.id !== message.id && entry.userId !== ownId)
			.slice(-ai.contextMessages)
			.map((entry) => ({ user: entry.displayName, text: entry.text }));

		const answer = await this.services.askAi({
			question,
			user: message.displayName,
			persona: ai.persona,
			model: ai.model,
			channel: this.services.channelName(),
			recentChat: context,
		});
		if (!answer) return;

		// Un spectateur peut tenter de manipuler l'IA : ce qu'elle génère passe par les mêmes garde-fous.
		if (containsBannedWord(answer, this.settings.moderation.bannedWords.words)) {
			this.services.log('warn', `Réponse IA écartée (mot interdit) pour ${message.login}.`);
			return;
		}
		await this.say(`@${message.displayName} ${stripLinks(answer)}`, message.id);
	}

	// --- Messages automatiques ----------------------------------------------

	/** À appeler régulièrement. Envoie les messages dont l'intervalle est écoulé. */
	async tickTimers(): Promise<void> {
		if (!this.settings.enabled) return;
		const now = this.now();
		for (const timer of this.settings.timers) {
			if (!timer.enabled || (timer.onlyWhenLive && !this.live)) continue;
			const last = this.timerLastSent.get(timer.id);
			if (last === undefined) {
				this.timerLastSent.set(timer.id, now); // pas d'envoi immédiat au démarrage
				continue;
			}
			if (now - last < timer.intervalMin * 60_000) continue;
			if ((this.timerLinesSince.get(timer.id) ?? 0) < timer.minChatLines) continue;
			this.timerLastSent.set(timer.id, now);
			this.timerLinesSince.set(timer.id, 0);
			await this.say(timer.message).catch((error) => this.services.log('error', `Message automatique : ${error instanceof Error ? error.message : String(error)}`));
		}
	}

	// --- Événements de chaîne -----------------------------------------------

	/** Réagit à une notification EventSub de chaîne. */
	async handleChannelEvent(type: string, event: Record<string, unknown>): Promise<void> {
		try {
			switch (type) {
				case 'stream.online':
					this.live = true;
					return;
				case 'stream.offline':
					this.live = false;
					return;
				case 'channel.follow':
					await this.celebrate('follow', { user: String(event.user_name ?? '') });
					return;
				case 'channel.subscribe':
					if (event.is_gift) return; // déjà annoncé par l'événement du cadeau
					await this.celebrate('subscribe', { user: String(event.user_name ?? '') });
					return;
				case 'channel.subscription.message':
					await this.celebrate('resub', {
						user: String(event.user_name ?? ''),
						months: Number(event.cumulative_months ?? 0),
						message: (event.message as { text?: string } | undefined)?.text,
					});
					return;
				case 'channel.subscription.gift':
					await this.celebrate('gift', {
						user: event.is_anonymous ? 'Anonyme' : String(event.user_name ?? ''),
						amount: Number(event.total ?? 1),
					});
					return;
				case 'channel.cheer':
					await this.celebrate('cheer', {
						user: event.is_anonymous ? 'Anonyme' : String(event.user_name ?? ''),
						amount: Number(event.bits ?? 0),
						message: event.message as string | undefined,
					});
					return;
				case 'channel.raid': {
					const raider = String(event.from_broadcaster_user_name ?? '');
					await this.celebrate('raid', { user: raider, amount: Number(event.viewers ?? 0) });
					if (this.settings.autoShoutoutOnRaid) {
						await this.services.shoutout(String(event.from_broadcaster_user_login ?? raider));
					}
					return;
				}
				case 'channel.channel_points_custom_reward_redemption.add':
					await this.runReward(event);
					return;
				default:
					return;
			}
		} catch (error) {
			this.services.log('error', `Événement ${type} : ${error instanceof Error ? error.message : String(error)}`);
		}
	}

	/** Déclenche l'alerte d'une règle personnalisée : même chemin qu'un follow. */
	async fireAlertRule(rule: AlertRule, who: { login: string; displayName: string; avatarUrl?: string }, options: { skipChat?: boolean } = {}): Promise<void> {
		const render = (template: string) =>
			renderTemplate(template, (name) => {
				if (name === 'user') return who.displayName;
				if (name === 'login') return who.login;
				if (name === 'channel') return this.services.channelName();
				return undefined;
			});

		this.services.alert({
			type: 'custom',
			ruleId: rule.id,
			label: rule.label,
			user: who.displayName,
			message: rule.message ? await render(rule.message) : undefined,
			durationSec: rule.durationSec,
			avatarUrl: who.avatarUrl,
			media: rule.mediaPath ? { mediaPath: rule.mediaPath, durationSec: rule.durationSec } : undefined,
			mediaKey: rule.mediaPath ? `rule:${rule.id}` : undefined,
			sound: soundCueForRule(rule, who.login),
		});
		if (rule.chatMessage && !options.skipChat) await this.say(await render(rule.chatMessage));
	}

	private async checkKeywordRules(message: ChatMessage): Promise<void> {
		const text = normalizeForMatch(message.text);
		for (const rule of this.settings.alertRules) {
			if (!rule.enabled || rule.trigger.type !== 'chat_keyword') continue;
			if (!hasPermission(message, rule.trigger.permission)) continue;
			if (!rule.trigger.keywords.some((keyword) => text.includes(normalizeForMatch(keyword)))) continue;
			if (!this.consumeCooldown(`rule:${rule.id}`, message, rule.trigger.cooldownSec, 0)) continue;
			await this.fireAlertRule(rule, { login: message.login, displayName: message.displayName });
		}
	}

	/** Alerte d'un événement de chaîne, avec son média et sa musique. */
	eventAlert(type: BotEventType, data: { user: string; amount?: number; message?: string }): BotAlert {
		const media = this.settings.alerts[type];
		return { type, ...data, media, mediaKey: media?.mediaPath ? type : undefined, sound: soundCueForEvent(type, media) };
	}

	private async celebrate(type: BotEventType, data: { user: string; amount?: number; months?: number; message?: string }): Promise<void> {
		this.services.alert(this.eventAlert(type, { user: data.user, amount: data.amount ?? data.months, message: data.message }));

		const template = this.settings.events[type];
		if (!this.settings.enabled || !template?.enabled || !template.message) return;
		const text = await renderTemplate(template.message, (name) => {
			if (name === 'user') return data.user;
			if (name === 'amount') return String(data.amount ?? 0);
			if (name === 'months') return String(data.months ?? 0);
			if (name === 'channel') return this.services.channelName();
			return undefined;
		});
		await this.say(text);
	}

	private async runReward(event: Record<string, unknown>): Promise<void> {
		const title = String((event.reward as { title?: string } | undefined)?.title ?? '').toLowerCase();
		const rule = this.settings.rewards.find((entry) => entry.enabled && entry.reward.toLowerCase() === title);
		if (!rule) return;

		const user = String(event.user_name ?? '');
		const input = String(event.user_input ?? '');
		const render = (text: string) =>
			renderTemplate(text, (name) => {
				if (name === 'user') return user;
				if (name === 'input' || name === 'args') return input;
				if (name === 'channel') return this.services.channelName();
				return undefined;
			});

		for (const action of rule.actions) {
			try {
				await this.services.runAction(action, render);
			} catch (error) {
				this.services.log('error', `Récompense « ${rule.reward} » : ${error instanceof Error ? error.message : String(error)}`);
			}
		}
		if (rule.message) await this.say(await render(rule.message));
	}

	private async say(text: string, replyToId?: string): Promise<void> {
		const safe = sanitizeOutgoing(text);
		if (safe) await this.services.say(safe, replyToId);
	}
}
