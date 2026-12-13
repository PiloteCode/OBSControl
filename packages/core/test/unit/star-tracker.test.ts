// Star tracker, règles d'alerte personnalisées et widgets.
import { describe, expect, it } from 'vitest';
import { BotEngine, type BotServices } from '../../src/bot/engine.js';
import { normalizeLogin, PresenceTracker, type Chatter } from '../../src/bot/presence.js';
import { customWidgetSchema, upsertAlertRule, upsertWidget } from '../../src/bot/settings.js';
import { defaultBotSettings, type AlertRule, type BotAlert, type ChatMessage } from '../../src/bot/types.js';
import { renderWidgetPage, WIDGET_TEMPLATES } from '../../src/bot/widgets.js';

const MINUTE = 60_000;

function starRule(overrides: Partial<AlertRule> = {}, logins = ['zerator', 'squeezie'], cooldownMin = 180, onlyWhenLive = true): AlertRule {
	return {
		id: 'stars',
		name: 'Stars',
		enabled: true,
		trigger: { type: 'viewer_joined', logins, onlyWhenLive, cooldownMin },
		label: 'Une star est là',
		message: '$(user) regarde',
		chatMessage: '',
		mediaPath: '',
		durationSec: 6,
		...overrides,
	};
}

function tracker(options: { chatters?: Chatter[]; rules?: AlertRule[]; live?: boolean } = {}) {
	const state = {
		chatters: options.chatters ?? ([] as Chatter[]),
		rules: options.rules ?? [starRule()],
		live: options.live ?? true,
		now: 1_000_000,
		enabled: true,
		canList: true,
		fetches: 0,
		fail: null as string | null,
	};
	const arrivals: { rule: string; login: string }[] = [];
	const changes: string[][] = [];
	const errors: string[] = [];
	const presence = new PresenceTracker({
		fetchChatters: async () => {
			state.fetches++;
			if (state.fail) throw new Error(state.fail);
			return state.chatters;
		},
		rules: () => state.rules,
		isLive: () => state.live,
		isEnabled: () => state.enabled,
		canListViewers: () => state.canList,
		onArrival: (rule, chatter) => arrivals.push({ rule: rule.id, login: chatter.login }),
		onChange: (present) => changes.push(present.map((chatter) => chatter.login)),
		onError: (message) => errors.push(message),
		now: () => state.now,
	});
	return { presence, state, arrivals, changes, errors };
}

const viewer = (login: string): Chatter => ({ login, displayName: login.toUpperCase() });

describe('normalizeLogin', () => {
	it.each([
		['Pilote_Production', 'pilote_production'],
		['@ZeratoR', 'zerator'],
		['  gotaga ', 'gotaga'],
		['https://www.twitch.tv/Squeezie', 'squeezie'],
		['https://twitch.tv/squeezie/about?x=1', 'squeezie'],
		['http://twitch.tv/inoxtag#top', 'inoxtag'],
	])('%s devient %s', (input, expected) => {
		expect(normalizeLogin(input)).toBe(expected);
	});
});

describe('Star tracker', () => {
	it("déclenche l'alerte quand une personne de la liste arrive, et seulement elle", async () => {
		const { presence, state, arrivals } = tracker({ chatters: [viewer('quelquun')] });
		await presence.poll();
		expect(arrivals).toEqual([]);

		state.chatters = [viewer('quelquun'), viewer('zerator')];
		await presence.poll();
		expect(arrivals).toEqual([{ rule: 'stars', login: 'zerator' }]);
		expect(presence.status().present.map((chatter) => chatter.login)).toEqual(['zerator']);
	});

	it('une présence continue ne redéclenche pas', async () => {
		const { presence, arrivals } = tracker({ chatters: [viewer('zerator')] });
		for (let i = 0; i < 5; i++) await presence.poll();
		expect(arrivals).toHaveLength(1);
	});

	it('respecte le délai quand la personne part et revient', async () => {
		const { presence, state, arrivals } = tracker({ chatters: [viewer('zerator')] });
		await presence.poll();

		state.chatters = [];
		state.now += 10 * MINUTE;
		await presence.poll();
		state.chatters = [viewer('zerator')];
		state.now += 10 * MINUTE;
		await presence.poll();
		expect(arrivals).toHaveLength(1);

		state.chatters = [];
		await presence.poll();
		state.now += 180 * MINUTE;
		state.chatters = [viewer('zerator')];
		await presence.poll();
		expect(arrivals).toHaveLength(2);
	});

	it('hors direct, une règle « pendant le direct » ne fait rien et ne sollicite pas Twitch', async () => {
		const { presence, state, arrivals } = tracker({ chatters: [viewer('zerator')], live: false });
		await presence.poll();
		expect(arrivals).toEqual([]);
		expect(state.fetches).toBe(0);
		expect(presence.status().active).toBe(false);

		state.live = true;
		await presence.poll();
		expect(arrivals).toHaveLength(1);
	});

	it('une règle sans condition de direct fonctionne hors direct', async () => {
		const { presence, arrivals } = tracker({ chatters: [viewer('zerator')], live: false, rules: [starRule({}, ['zerator'], 180, false)] });
		await presence.poll();
		expect(arrivals).toHaveLength(1);
	});

	it('une règle désactivée ne fait rien', async () => {
		const { presence, state, arrivals } = tracker({ chatters: [viewer('zerator')], rules: [starRule({ enabled: false })] });
		await presence.poll();
		presence.noteChatter('zerator', 'ZeratoR');
		expect(arrivals).toEqual([]);
		expect(state.fetches).toBe(0);
	});

	it('plusieurs listes : chacune déclenche sa propre alerte', async () => {
		const { presence, arrivals } = tracker({
			chatters: [viewer('zerator')],
			rules: [starRule({ id: 'a' }, ['zerator']), starRule({ id: 'b' }, ['zerator', 'gotaga'])],
		});
		await presence.poll();
		expect(arrivals.map((arrival) => arrival.rule).sort()).toEqual(['a', 'b']);
	});

	it('un message dans le chat déclenche sans attendre, et une seule fois', async () => {
		const { presence, state, arrivals, changes } = tracker();
		presence.noteChatter('ZeratoR', 'ZeratoR');
		expect(arrivals).toEqual([{ rule: 'stars', login: 'zerator' }]);
		expect(changes.at(-1)).toEqual(['zerator']);

		// Twitch ne l'a pas encore dans sa liste : la personne ne disparaît pas pour autant, et pas de seconde alerte.
		await presence.poll();
		presence.noteChatter('zerator', 'ZeratoR');
		expect(arrivals).toHaveLength(1);
		expect(presence.status().present.map((chatter) => chatter.login)).toEqual(['zerator']);

		state.now += 6 * MINUTE;
		await presence.poll();
		expect(presence.status().present).toEqual([]);
	});

	it('sans autorisation de lire la liste, le chat reste détecté et Twitch n\'est pas sollicité', async () => {
		const { presence, state, arrivals } = tracker({ chatters: [viewer('squeezie')] });
		state.canList = false;
		await presence.poll();
		expect(state.fetches).toBe(0);
		expect(arrivals).toEqual([]);

		presence.noteChatter('zerator', 'ZeratoR');
		expect(arrivals).toEqual([{ rule: 'stars', login: 'zerator' }]);
		await presence.poll();
		expect(presence.status().present.map((chatter) => chatter.login)).toEqual(['zerator']);
	});

	it('bot désactivé : rien ne part, même depuis le chat', async () => {
		const { presence, state, arrivals } = tracker({ chatters: [viewer('zerator')] });
		state.enabled = false;
		await presence.poll();
		presence.noteChatter('zerator', 'ZeratoR');
		expect(arrivals).toEqual([]);
		expect(state.fetches).toBe(0);
	});

	it('un nouveau direct remet les compteurs à zéro', async () => {
		const { presence, arrivals } = tracker({ chatters: [viewer('zerator')] });
		await presence.poll();
		presence.resetSession();
		await presence.poll();
		expect(arrivals).toHaveLength(2);
	});

	it('une panne de Twitch est signalée une fois, sans lever ni perdre les présents', async () => {
		const { presence, state, arrivals, errors } = tracker({ chatters: [viewer('zerator')] });
		await presence.poll();

		state.fail = 'Twitch indisponible';
		await presence.poll();
		await presence.poll();
		expect(errors).toEqual(['Twitch indisponible']);
		expect(presence.status().error).toBe('Twitch indisponible');
		expect(presence.status().present).toHaveLength(1);

		state.fail = null;
		await presence.poll();
		expect(presence.status().error).toBeNull();
		expect(arrivals).toHaveLength(1);
	});

	it('deux relevés simultanés ne déclenchent pas deux alertes', async () => {
		const { presence, arrivals, state } = tracker({ chatters: [viewer('zerator')] });
		await Promise.all([presence.poll(), presence.poll(), presence.poll()]);
		expect(state.fetches).toBe(1);
		expect(arrivals).toHaveLength(1);
	});
});

describe('règles et widgets : enregistrement', () => {
	it('crée une règle, génère son identifiant, nettoie la liste', () => {
		const settings = defaultBotSettings();
		const saved = upsertAlertRule(settings, {
			name: 'Stars',
			trigger: { type: 'viewer_joined', logins: ['@ZeratoR', 'https://www.twitch.tv/zerator', ' squeezie ', ''], onlyWhenLive: true, cooldownMin: 180 },
		});
		expect(saved.id).toBeTruthy();
		expect(saved.trigger).toMatchObject({ logins: ['zerator', 'squeezie'] });
		expect(saved).toMatchObject({ enabled: true, durationSec: 6 });
		expect(settings.alertRules).toEqual([saved]);
	});

	it('une modification partielle garde le reste', () => {
		const settings = defaultBotSettings();
		settings.alertRules = [starRule()];
		const saved = upsertAlertRule(settings, { id: 'stars', enabled: false });
		expect(saved.enabled).toBe(false);
		expect(saved.name).toBe('Stars');
		expect(settings.alertRules).toHaveLength(1);
	});

	it('refuse une règle invalide avec un message lisible, sans rien changer', () => {
		const settings = defaultBotSettings();
		expect(() => upsertAlertRule(settings, { name: '', trigger: { type: 'viewer_joined', logins: [], onlyWhenLive: true, cooldownMin: 1 } })).toThrow(/Règle invalide/);
		expect(() => upsertAlertRule(settings, { name: 'x' })).toThrow(/Règle invalide/);
		expect(settings.alertRules).toEqual([]);
	});

	it('crée et modifie un widget', () => {
		const settings = defaultBotSettings();
		const created = upsertWidget(settings, { name: 'Compteur', html: '<b>0</b>' });
		expect(created).toMatchObject({ width: 600, height: 200, css: '', js: '' });
		const changed = upsertWidget(settings, { id: created.id, width: 320 });
		expect(changed).toMatchObject({ name: 'Compteur', html: '<b>0</b>', width: 320 });
		expect(settings.widgets).toHaveLength(1);
		expect(() => upsertWidget(settings, { name: 'Trop petit', width: 1 })).toThrow(/Widget invalide/);
		expect(settings.widgets).toHaveLength(1);
	});

	it('les modèles de widgets sont tous valides', () => {
		expect(WIDGET_TEMPLATES.length).toBeGreaterThan(2);
		for (const template of WIDGET_TEMPLATES) expect(customWidgetSchema.safeParse(template).success).toBe(true);
	});
});

describe('page de widget', () => {
	it('contient le code du widget et fournit OBSControl avant lui', () => {
		const page = renderWidgetPage({ name: 'Test', html: '<div id="a"></div>', css: '#a{color:red}', js: 'OBSControl.on("alert",()=>{})' });
		expect(page).toContain('<div id="a"></div>');
		expect(page).toContain('#a{color:red}');
		expect(page.indexOf('window.OBSControl=')).toBeLessThan(page.indexOf('OBSControl.on("alert"'));
	});

	it('le code ne peut pas fermer sa balise, ni le nom sortir du titre', () => {
		const page = renderWidgetPage({ name: '</title><script>alert(1)</script>', html: '', css: '</style><script>alert(2)</script>', js: 'var a="</script><script>alert(3)</script>"' });
		expect(page).not.toContain('</title><script>');
		expect(page).not.toContain('</style><script>alert(2)');
		expect(page).not.toContain('"</script><script>alert(3)');
	});
});

describe('moteur : règles personnalisées', () => {
	function engine(rules: AlertRule[]) {
		const alerts: BotAlert[] = [];
		const said: string[] = [];
		const settings = defaultBotSettings();
		settings.alertRules = rules;
		const services = {
			say: async (text: string) => {
				said.push(text);
			},
			alert: (alert: BotAlert) => alerts.push(alert),
			channelName: () => 'Pilote_Production',
			botLogin: () => null,
			botUserId: () => null,
			log: () => {},
			persist: () => {},
		} as unknown as BotServices;
		return { bot: new BotEngine(settings, services), alerts, said };
	}

	const message = (text: string, overrides: Partial<ChatMessage> = {}): ChatMessage => ({
		id: String(Math.random()),
		userId: '1',
		login: 'viewer',
		displayName: 'Viewer',
		text,
		isBroadcaster: false,
		isModerator: false,
		isVip: false,
		isSubscriber: false,
		at: Date.now(),
		...overrides,
	});

	it('produit une alerte complète et écrit dans le chat', async () => {
		const { bot, alerts, said } = engine([]);
		await bot.fireAlertRule(starRule({ message: '$(user) ($(login)) regarde $(channel)', chatMessage: 'Salut $(user) !', mediaPath: 'C:/a.webm' }), { login: 'zerator', displayName: 'ZeratoR', avatarUrl: 'https://x/y.png' });
		expect(alerts[0]).toMatchObject({
			type: 'custom',
			ruleId: 'stars',
			label: 'Une star est là',
			user: 'ZeratoR',
			message: 'ZeratoR (zerator) regarde Pilote_Production',
			durationSec: 6,
			avatarUrl: 'https://x/y.png',
			mediaKey: 'rule:stars',
			media: { mediaPath: 'C:/a.webm', durationSec: 6 },
		});
		expect(said).toEqual(['Salut ZeratoR !']);
	});

	it("un essai n'écrit rien dans le chat", async () => {
		const { bot, alerts, said } = engine([]);
		await bot.fireAlertRule(starRule({ chatMessage: 'Salut !' }), { login: 'a', displayName: 'A' }, { skipChat: true });
		expect(alerts).toHaveLength(1);
		expect(said).toEqual([]);
	});

	const keywordRule = (overrides: Partial<AlertRule> = {}, permission: 'everyone' | 'moderator' = 'everyone', cooldownSec = 60): AlertRule => ({
		...starRule(),
		id: 'mot',
		trigger: { type: 'chat_keyword', keywords: ['Clé magique'], permission, cooldownSec },
		...overrides,
	});

	it('un mot-clé déclenche, sans tenir compte de la casse ni des accents', async () => {
		const { bot, alerts } = engine([keywordRule()]);
		await bot.handleMessage(message('hello'));
		expect(alerts).toHaveLength(0);
		await bot.handleMessage(message('voici la CLE MAGIQUE !'));
		expect(alerts).toHaveLength(1);
		expect(alerts[0]).toMatchObject({ ruleId: 'mot', user: 'Viewer' });
	});

	it('un mot-clé respecte son délai et la permission demandée', async () => {
		const open = engine([keywordRule()]);
		await open.bot.handleMessage(message('clé magique'));
		await open.bot.handleMessage(message('clé magique'));
		expect(open.alerts).toHaveLength(1);

		const closed = engine([keywordRule({}, 'moderator')]);
		await closed.bot.handleMessage(message('clé magique'));
		expect(closed.alerts).toHaveLength(0);
		await closed.bot.handleMessage(message('clé magique', { isModerator: true }));
		expect(closed.alerts).toHaveLength(1);
	});

	it('une règle de mot-clé désactivée ne fait rien', async () => {
		const { bot, alerts } = engine([keywordRule({ enabled: false })]);
		await bot.handleMessage(message('clé magique'));
		expect(alerts).toHaveLength(0);
	});
});
