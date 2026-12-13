import { beforeEach, describe, expect, it } from 'vitest';
import { BotEngine, type AiRequest, type BotServices } from '../../src/bot/engine.js';
import { defaultBotSettings, type BotAction, type BotAlert, type BotSettings, type ChatMessage } from '../../src/bot/types.js';

function message(overrides: Partial<ChatMessage> = {}): ChatMessage {
	return {
		id: `m${Math.random()}`,
		userId: 'u1',
		login: 'viewer',
		displayName: 'Viewer',
		text: 'salut',
		isBroadcaster: false,
		isModerator: false,
		isVip: false,
		isSubscriber: false,
		at: 0,
		...overrides,
	};
}
const mod = (text: string) => message({ text, userId: 'mod', login: 'modo', displayName: 'Modo', isModerator: true });

class Fake implements BotServices {
	said: { text: string; replyTo?: string }[] = [];
	deleted: string[] = [];
	timeouts: { userId: string; seconds: number }[] = [];
	actions: BotAction[] = [];
	rendered: string[] = [];
	aiRequests: AiRequest[] = [];
	alerts: BotAlert[] = [];
	logs: string[] = [];
	persisted = 0;
	time = 1_000_000;
	aiAnswer = 'Réponse IA';
	scenes = ['Jeu', 'Pause'];
	switched: string[] = [];
	channel = { title: 'Mon titre', game: 'Minecraft' };
	stream = { live: true, viewers: 42, startedAt: new Date(1_000_000 - 3_660_000).toISOString() as string | null };
	updates: { title?: string; game?: string }[] = [];
	shoutouts: string[] = [];

	now = () => this.time;
	botUserId = () => 'bot';
	botLogin = () => 'monbot';
	channelName = () => 'MaChaine';
	say = async (text: string, replyTo?: string) => {
		this.said.push({ text, replyTo });
	};
	deleteMessage = async (id: string) => {
		this.deleted.push(id);
	};
	timeoutUser = async (userId: string, seconds: number) => {
		this.timeouts.push({ userId, seconds });
	};
	channelInfo = async () => this.channel;
	streamInfo = async () => this.stream;
	updateChannel = async (change: { title?: string; game?: string }) => {
		this.updates.push(change);
	};
	followedAt = async () => '2025-01-01T00:00:00Z';
	createClip = async () => 'https://clips.twitch.tv/x';
	createMarker = async () => {};
	shoutout = async (login: string) => {
		this.shoutouts.push(login);
		return login !== 'inconnu';
	};
	listScenes = async () => this.scenes;
	switchScene = async (scene: string) => {
		this.switched.push(scene);
	};
	runAction = async (action: BotAction, render: (text: string) => Promise<string>) => {
		this.actions.push(action);
		if (action.type === 'set_text') this.rendered.push(await render(action.text));
	};
	askAi = async (request: AiRequest) => {
		this.aiRequests.push(request);
		return this.aiAnswer;
	};
	persist = () => {
		this.persisted++;
	};
	alert = (alert: BotAlert) => {
		this.alerts.push(alert);
	};
	log = (_level: string, text: string) => {
		this.logs.push(text);
	};
}

let fake: Fake;
let settings: BotSettings;
let bot: BotEngine;
const texts = () => fake.said.map((entry) => entry.text);

beforeEach(() => {
	fake = new Fake();
	settings = defaultBotSettings();
	bot = new BotEngine(settings, fake);
});

describe('commandes personnalisées', () => {
	it('répond et remplace les variables', async () => {
		bot.upsertCommand({ name: 'salut', response: 'Salut $(touser), de la part de $(user) ! $(count)' });
		await bot.handleMessage(message({ text: '!salut @Bob' }));
		expect(texts()).toEqual(['Salut Bob, de la part de Viewer ! 1']);
	});

	it("garde le nom en minuscules et accepte les alias", async () => {
		bot.upsertCommand({ name: '!Discord', response: 'lien', aliases: ['dc'], cooldownGlobalSec: 0 });
		await bot.handleMessage(message({ text: '!DISCORD' }));
		await bot.handleMessage(message({ text: '!dc' }));
		expect(texts()).toEqual(['lien', 'lien']);
	});

	it('respecte les permissions', async () => {
		bot.upsertCommand({ name: 'secret', response: 'ok', permission: 'moderator' });
		await bot.handleMessage(message({ text: '!secret' }));
		expect(texts()).toEqual([]);
		await bot.handleMessage(mod('!secret'));
		expect(texts()).toEqual(['ok']);
	});

	it('respecte le délai global, dont modérateurs et streamer sont exemptés', async () => {
		bot.upsertCommand({ name: 'c', response: 'ok', cooldownGlobalSec: 10 });
		await bot.handleMessage(message({ text: '!c' }));
		await bot.handleMessage(message({ text: '!c', userId: 'u2' }));
		expect(texts()).toHaveLength(1);
		await bot.handleMessage(mod('!c'));
		expect(texts()).toHaveLength(2);
		fake.time += 11_000;
		await bot.handleMessage(message({ text: '!c', userId: 'u2' }));
		expect(texts()).toHaveLength(3);
	});

	it('respecte le délai par spectateur', async () => {
		bot.upsertCommand({ name: 'c', response: 'ok', cooldownGlobalSec: 0, cooldownUserSec: 10 });
		await bot.handleMessage(message({ text: '!c' }));
		await bot.handleMessage(message({ text: '!c' }));
		await bot.handleMessage(message({ text: '!c', userId: 'u2' }));
		expect(texts()).toHaveLength(2);
	});

	it('déclenche des actions OBS avec rendu des variables', async () => {
		bot.upsertCommand({
			name: 'pseudo',
			permission: 'moderator',
			actions: [{ type: 'set_text', source: 'Texte', text: 'Vu : $(args)' }, { type: 'switch_scene', scene: 'Pause' }],
		});
		await bot.handleMessage(mod('!pseudo Bob et Alice'));
		expect(fake.actions.map((action) => action.type)).toEqual(['set_text', 'switch_scene']);
		expect(fake.rendered).toEqual(['Vu : Bob et Alice']);
		expect(texts()).toEqual([]);
	});

	it('continue après l\'échec d\'une action', async () => {
		fake.runAction = async (action) => {
			if (action.type === 'hotkey') throw new Error('raté');
			fake.actions.push(action);
		};
		bot.upsertCommand({ name: 'x', response: 'fini', actions: [{ type: 'hotkey', name: 'a' }, { type: 'switch_scene', scene: 'Jeu' }] });
		await bot.handleMessage(message({ text: '!x' }));
		expect(fake.actions).toHaveLength(1);
		expect(texts()).toEqual(['fini']);
		expect(fake.logs.join()).toContain('raté');
	});

	it('compte les utilisations et enregistre', async () => {
		bot.upsertCommand({ name: 'c', response: '$(count)', cooldownGlobalSec: 0 });
		const before = fake.persisted;
		await bot.handleMessage(message({ text: '!c' }));
		await bot.handleMessage(message({ text: '!c' }));
		expect(texts()).toEqual(['1', '2']);
		expect(fake.persisted).toBe(before + 2);
	});

	it('refuse un nom de commande invalide', () => {
		expect(() => bot.upsertCommand({ name: 'a b' })).toThrow();
	});

	it('une réponse ne peut pas devenir une commande de chat', async () => {
		bot.upsertCommand({ name: 'echo', response: '$(args)' });
		await bot.handleMessage(message({ text: '!echo /ban quelquun' }));
		expect(texts()).toEqual(['ban quelquun']);
	});

	it('variable inconnue laissée telle quelle', async () => {
		bot.upsertCommand({ name: 'c', response: 'x $(inconnu) y' });
		await bot.handleMessage(message({ text: '!c' }));
		expect(texts()).toEqual(['x $(inconnu) y']);
	});
});

describe('commandes intégrées', () => {
	it('uptime', async () => {
		await bot.handleMessage(message({ text: '!uptime' }));
		expect(texts()).toEqual(['En direct depuis 1 h 01.']);
	});

	it('uptime hors ligne', async () => {
		fake.stream = { live: false, viewers: 0, startedAt: null };
		await bot.handleMessage(message({ text: '!uptime' }));
		expect(texts()).toEqual(['La chaîne est hors ligne.']);
	});

	it("un spectateur ne peut pas changer le titre", async () => {
		await bot.handleMessage(message({ text: '!title Piraté' }));
		expect(fake.updates).toEqual([]);
		expect(texts()).toEqual(['Titre : Mon titre']);
	});

	it('un modérateur peut changer le titre', async () => {
		await bot.handleMessage(mod('!title Nouveau titre'));
		expect(fake.updates).toEqual([{ title: 'Nouveau titre' }]);
	});

	it('scène : réservée aux modérateurs, insensible à la casse', async () => {
		await bot.handleMessage(message({ text: '!scene pause' }));
		expect(fake.switched).toEqual([]);
		await bot.handleMessage(mod('!scene pause'));
		expect(fake.switched).toEqual(['Pause']);
		await bot.handleMessage(mod('!scene nimportequoi'));
		expect(fake.switched).toEqual(['Pause']);
		expect(texts().at(-1)).toContain('Scène inconnue');
	});

	it('addcom, editcom et delcom', async () => {
		await bot.handleMessage(mod('!addcom !discord Rejoins-nous $(user)'));
		await bot.handleMessage(message({ text: '!discord' }));
		expect(texts().at(-1)).toBe('Rejoins-nous Viewer');
		await bot.handleMessage(mod('!addcom discord doublon'));
		expect(texts().at(-1)).toContain('existe déjà');
		await bot.handleMessage(mod('!editcom discord Nouveau'));
		fake.time += 10_000;
		await bot.handleMessage(message({ text: '!discord' }));
		expect(texts().at(-1)).toBe('Nouveau');
		await bot.handleMessage(mod('!delcom discord'));
		expect(settings.commands).toEqual([]);
	});

	it('addcom réservé aux modérateurs', async () => {
		await bot.handleMessage(message({ text: '!addcom x y' }));
		expect(settings.commands).toEqual([]);
	});

	it("addcom ne peut pas masquer une commande intégrée", async () => {
		await bot.handleMessage(mod('!addcom scene hack'));
		expect(settings.commands).toEqual([]);
	});

	it('une commande intégrée désactivée ne répond plus', async () => {
		settings.disabledBuiltins = ['uptime'];
		await bot.handleMessage(message({ text: '!uptime' }));
		expect(texts()).toEqual([]);
	});

	it("ignore ses propres messages", async () => {
		bot.upsertCommand({ name: 'c', response: 'ok' });
		await bot.handleMessage(message({ text: '!c', userId: 'bot' }));
		expect(texts()).toEqual([]);
	});

	it('ne fait rien quand le bot est désactivé', async () => {
		bot.upsertCommand({ name: 'c', response: 'ok' });
		settings.enabled = false;
		await bot.handleMessage(message({ text: '!c' }));
		expect(texts()).toEqual([]);
	});

	it('so : gère une chaîne inconnue', async () => {
		await bot.handleMessage(mod('!so @amie'));
		expect(fake.shoutouts).toEqual(['amie']);
		await bot.handleMessage(mod('!so inconnu'));
		expect(texts().at(-1)).toContain('introuvable');
	});
});

describe('modération', () => {
	beforeEach(() => {
		settings.moderation.enabled = true;
		settings.moderation.warnInChat = false;
	});

	it('efface un lien non autorisé, sans exécuter de commande', async () => {
		bot.upsertCommand({ name: 'c', response: 'ok' });
		await bot.handleMessage(message({ id: 'm1', text: '!c va sur http://arnaque.xyz/x' }));
		expect(fake.deleted).toEqual(['m1']);
		expect(texts()).toEqual([]);
	});

	it('autorise les domaines de la liste', async () => {
		await bot.handleMessage(message({ text: 'regarde https://www.youtube.com/watch?v=1' }));
		await bot.handleMessage(message({ text: 'et https://clips.twitch.tv/abc' }));
		expect(fake.deleted).toEqual([]);
	});

	it('ne confond pas un domaine autorisé avec un domaine piégé', async () => {
		await bot.handleMessage(message({ id: 'piege', text: 'https://youtube.com.arnaque.xyz/x' }));
		expect(fake.deleted).toEqual(['piege']);
	});

	it('!permit accorde un seul lien, et expire', async () => {
		await bot.handleMessage(mod('!permit @Viewer'));
		await bot.handleMessage(message({ id: 'ok', text: 'voici site.com' }));
		expect(fake.deleted).toEqual([]);
		await bot.handleMessage(message({ id: 'non', text: 'encore site.com' }));
		expect(fake.deleted).toEqual(['non']);

		await bot.handleMessage(mod('!permit viewer'));
		fake.time += 61_000;
		await bot.handleMessage(message({ id: 'tard', text: 'site.com' }));
		expect(fake.timeouts).toHaveLength(1); // récidive : exclusion temporaire
	});

	it('la récidive allonge la sanction', async () => {
		await bot.handleMessage(message({ id: 'a', text: 'site.com' }));
		await bot.handleMessage(message({ id: 'b', text: 'site.com' }));
		await bot.handleMessage(message({ id: 'c', text: 'site.com' }));
		expect(fake.deleted).toEqual(['a']);
		expect(fake.timeouts.map((t) => t.seconds)).toEqual([120, 240]);
	});

	it('mots interdits : insensible à la casse et aux accents, mots entiers', async () => {
		settings.moderation.bannedWords.words = ['interdit'];
		await bot.handleMessage(message({ text: 'c est INTERDÎT ici' }));
		expect(fake.timeouts).toHaveLength(1);
		await bot.handleMessage(message({ userId: 'u9', login: 'autre', text: 'interdite et interdits' }));
		expect(fake.timeouts).toHaveLength(1);
	});

	it('exempte streamer, modérateurs et VIP', async () => {
		await bot.handleMessage(message({ text: 'site.com', isBroadcaster: true }));
		await bot.handleMessage(message({ text: 'site.com', isModerator: true }));
		await bot.handleMessage(message({ text: 'site.com', isVip: true }));
		expect(fake.deleted).toEqual([]);
	});

	it('majuscules, seulement à partir de la longueur minimale', async () => {
		settings.moderation.caps.enabled = true;
		await bot.handleMessage(message({ text: 'OK SUPER' }));
		expect(fake.deleted).toEqual([]);
		await bot.handleMessage(message({ id: 'cri', text: 'JE CRIE TRES FORT DANS LE CHAT' }));
		expect(fake.deleted).toEqual(['cri']);
	});

	it('répétitions', async () => {
		settings.moderation.repetition.enabled = true;
		await bot.handleMessage(message({ id: '1', text: 'Salut  tout le monde' }));
		await bot.handleMessage(message({ id: '2', text: 'salut tout le monde' }));
		expect(fake.deleted).toEqual([]);
		await bot.handleMessage(message({ id: '3', text: 'SALUT tout le monde' }));
		expect(fake.deleted).toEqual(['3']);
	});

	it('un échec de sanction ne fait pas tomber le bot', async () => {
		fake.deleteMessage = async () => {
			throw new Error('le bot n\'est pas modérateur');
		};
		await expect(bot.handleMessage(message({ text: 'site.com' }))).resolves.toBeUndefined();
		expect(fake.logs.join()).toContain('pas modérateur');
	});

	it('avertit dans le chat si activé', async () => {
		settings.moderation.warnInChat = true;
		await bot.handleMessage(message({ text: 'site.com' }));
		expect(texts()[0]).toContain('@Viewer');
	});
});

describe('réponses IA', () => {
	beforeEach(() => {
		settings.ai.enabled = true;
	});

	it('répond à une mention, en réponse au message', async () => {
		await bot.handleMessage(message({ id: 'q', text: '@MonBot quelle heure est-il ?' }));
		expect(fake.aiRequests[0]?.question).toBe('quelle heure est-il ?');
		expect(fake.said[0]).toEqual({ text: '@Viewer Réponse IA', replyTo: 'q' });
	});

	it('répond à !ask', async () => {
		await bot.handleMessage(message({ text: '!ask ça va ?' }));
		expect(fake.aiRequests[0]?.question).toBe('ça va ?');
	});

	it("n'appelle pas l'IA quand elle est désactivée", async () => {
		settings.ai.enabled = false;
		await bot.handleMessage(message({ text: '!ask ça va ?' }));
		await bot.handleMessage(message({ text: '@monbot ça va ?' }));
		expect(fake.aiRequests).toEqual([]);
	});

	it('limite par spectateur et globalement', async () => {
		await bot.handleMessage(message({ text: '!ask un' }));
		await bot.handleMessage(message({ text: '!ask deux' }));
		expect(fake.aiRequests).toHaveLength(1);
		await bot.handleMessage(message({ text: '!ask trois', userId: 'u2' }));
		expect(fake.aiRequests).toHaveLength(1); // délai global
		fake.time += 6_000;
		await bot.handleMessage(message({ text: '!ask quatre', userId: 'u2' }));
		expect(fake.aiRequests).toHaveLength(2);
	});

	it('plafonne les appels par heure, pour borner le coût', async () => {
		settings.ai.maxPerHour = 2;
		settings.ai.cooldownGlobalSec = 0;
		settings.ai.cooldownUserSec = 0;
		for (let i = 0; i < 5; i++) await bot.handleMessage(message({ text: `!ask ${i}`, userId: `u${i}` }));
		expect(fake.aiRequests).toHaveLength(2);
		fake.time += 3_600_001;
		await bot.handleMessage(message({ text: '!ask encore', userId: 'z' }));
		expect(fake.aiRequests).toHaveLength(3);
	});

	it('fournit le contexte récent, sans la question ni les messages du bot', async () => {
		await bot.handleMessage(message({ id: 'a', text: 'premier', displayName: 'Alice' }));
		await bot.handleMessage(message({ id: 'b', text: 'du bot', userId: 'bot' }));
		await bot.handleMessage(message({ id: 'c', text: '!ask question' }));
		expect(fake.aiRequests[0]?.recentChat).toEqual([{ user: 'Alice', text: 'premier' }]);
	});

	it('une réponse IA ne peut pas lancer de commande', async () => {
		fake.aiAnswer = 'ok';
		await bot.handleMessage(message({ text: '!ask x' }));
		fake.time += 60_000;
		fake.aiAnswer = '\n/ban toto';
		await bot.handleMessage(message({ text: '!ask y', userId: 'u2' }));
		// Le préfixe @pseudo empêche le message de commencer par une commande.
		expect(texts()[1]).toBe('@Viewer /ban toto');
	});

	it("retire les liens d'une réponse IA", async () => {
		fake.aiAnswer = 'Va voir https://arnaque.xyz/x vite';
		await bot.handleMessage(message({ text: '!ask lien ?' }));
		expect(texts()[0]).toBe('@Viewer Va voir [lien retiré] vite');
	});

	it('écarte une réponse IA contenant un mot interdit', async () => {
		settings.moderation.bannedWords.words = ['interdit'];
		fake.aiAnswer = 'Voici un mot INTERDIT';
		await bot.handleMessage(message({ text: '!ask répète' }));
		expect(texts()).toEqual([]);
		expect(fake.logs.join()).toContain('écartée');
	});

	it("un échec de l'IA ne fait pas tomber le bot", async () => {
		fake.askAi = async () => {
			throw new Error('API indisponible');
		};
		await expect(bot.handleMessage(message({ text: '!ask x' }))).resolves.toBeUndefined();
		expect(fake.logs.join()).toContain('API indisponible');
	});
});

describe('messages automatiques', () => {
	const timer = (overrides = {}) => ({ id: 't', message: 'Rejoins le Discord', intervalMin: 10, minChatLines: 0, enabled: true, onlyWhenLive: false, ...overrides });

	it("n'envoie pas au démarrage, puis respecte l'intervalle", async () => {
		settings.timers = [timer()];
		await bot.tickTimers();
		expect(texts()).toEqual([]);
		fake.time += 9 * 60_000;
		await bot.tickTimers();
		expect(texts()).toEqual([]);
		fake.time += 2 * 60_000;
		await bot.tickTimers();
		expect(texts()).toEqual(['Rejoins le Discord']);
	});

	it('attend assez de messages dans le chat', async () => {
		settings.timers = [timer({ minChatLines: 2 })];
		await bot.tickTimers();
		fake.time += 11 * 60_000;
		await bot.tickTimers();
		expect(texts()).toEqual([]);
		await bot.handleMessage(message({ text: 'a' }));
		await bot.handleMessage(message({ text: 'b' }));
		await bot.tickTimers();
		expect(texts()).toEqual(['Rejoins le Discord']);
	});

	it('peut se limiter au direct', async () => {
		settings.timers = [timer({ onlyWhenLive: true })];
		await bot.tickTimers();
		fake.time += 11 * 60_000;
		await bot.tickTimers();
		expect(texts()).toEqual([]);
		await bot.handleChannelEvent('stream.online', {});
		await bot.tickTimers();
		await bot.tickTimers();
		fake.time += 11 * 60_000;
		await bot.tickTimers();
		expect(texts()).toEqual(['Rejoins le Discord']);
	});
});

describe('événements de chaîne', () => {
	it('follow : message et alerte', async () => {
		await bot.handleChannelEvent('channel.follow', { user_name: 'Bob' });
		expect(texts()).toEqual(['Merci pour le follow Bob !']);
		expect(fake.alerts[0]).toMatchObject({ type: 'follow', user: 'Bob' });
	});

	it("un abonnement offert n'est pas annoncé deux fois", async () => {
		await bot.handleChannelEvent('channel.subscribe', { user_name: 'Bob', is_gift: true });
		expect(texts()).toEqual([]);
		expect(fake.alerts).toEqual([]);
	});

	it('ré-abonnement avec le nombre de mois', async () => {
		await bot.handleChannelEvent('channel.subscription.message', { user_name: 'Bob', cumulative_months: 12, message: { text: 'coucou' } });
		expect(texts()).toEqual(["Merci Bob pour tes 12 mois d'abonnement !"]);
		expect(fake.alerts[0]).toMatchObject({ type: 'resub', amount: 12, message: 'coucou' });
	});

	it('cadeau anonyme', async () => {
		await bot.handleChannelEvent('channel.subscription.gift', { user_name: 'Caché', is_anonymous: true, total: 5 });
		expect(texts()).toEqual(['Merci Anonyme pour les 5 abonnements offerts !']);
	});

	it('raid : message, alerte et dédicace automatique', async () => {
		await bot.handleChannelEvent('channel.raid', { from_broadcaster_user_name: 'Amie', from_broadcaster_user_login: 'amie', viewers: 30 });
		expect(texts()).toEqual(['Bienvenue au raid de Amie et à ses 30 spectateurs !']);
		expect(fake.shoutouts).toEqual(['amie']);
	});

	it('modèle désactivé : alerte quand même, sans message', async () => {
		settings.events.follow.enabled = false;
		await bot.handleChannelEvent('channel.follow', { user_name: 'Bob' });
		expect(texts()).toEqual([]);
		expect(fake.alerts).toHaveLength(1);
	});

	it('alerte avec son média configuré', async () => {
		settings.alerts.follow = { mediaPath: 'C:/alerte.webm', durationSec: 5 };
		await bot.handleChannelEvent('channel.follow', { user_name: 'Bob' });
		expect(fake.alerts[0]?.media?.mediaPath).toBe('C:/alerte.webm');
	});

	it('point de chaîne : lance les actions de la récompense', async () => {
		settings.rewards = [{ reward: 'Hydrate-toi', message: '$(user) dit : $(input)', actions: [{ type: 'set_text', source: 'T', text: '$(input)' }], enabled: true }];
		await bot.handleChannelEvent('channel.channel_points_custom_reward_redemption.add', { user_name: 'Bob', user_input: 'bois', reward: { title: 'hydrate-TOI' } });
		expect(fake.rendered).toEqual(['bois']);
		expect(texts()).toEqual(['Bob dit : bois']);
	});

	it('récompense inconnue ou désactivée : aucune action', async () => {
		settings.rewards = [{ reward: 'A', message: 'x', actions: [], enabled: false }];
		await bot.handleChannelEvent('channel.channel_points_custom_reward_redemption.add', { user_name: 'Bob', reward: { title: 'A' } });
		await bot.handleChannelEvent('channel.channel_points_custom_reward_redemption.add', { user_name: 'Bob', reward: { title: 'B' } });
		expect(texts()).toEqual([]);
	});
});
