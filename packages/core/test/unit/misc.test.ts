import { describe, expect, it } from 'vitest';
import { extractLinkDomains } from '../../src/bot/moderation.js';
import { toChatMessage } from '../../src/bot/runtime.js';
import { formatDuration, formatSince, randomBetween, renderTemplate, sanitizeOutgoing } from '../../src/bot/template.js';
import { hasPermission } from '../../src/bot/types.js';
import { containsMask, MASK, redactSecrets, redactText, restoreMasked } from '../../src/obs/redact.js';
import { searchProtocol } from '../../src/obs/protocol.js';
import { computePlacement } from '../../src/tools/scenes.js';
import { allTools } from '../../src/tools/index.js';

describe('masquage des secrets', () => {
	it('masque les champs sensibles à toute profondeur', () => {
		const result = redactSecrets({ streamServiceSettings: { server: 'rtmp://x', key: 'secret', nested: [{ password: 'p' }] } });
		expect(result).toEqual({ streamServiceSettings: { server: 'rtmp://x', key: MASK, nested: [{ password: MASK }] } });
	});

	it('laisse les valeurs vides et les noms proches', () => {
		expect(redactSecrets({ key: '', use_auth: true, key_color: 5, keyint: 2 })).toEqual({ key: '', use_auth: true, key_color: 5, keyint: 2 });
	});

	it('repère les clés Twitch et YouTube dans du texte libre', () => {
		const text = 'clé live_123456789_abcDEF123456 et abcd-efgh-ijkl-mnop-qrst fin';
		const result = redactText(text);
		expect(result).not.toContain('live_123');
		expect(result).not.toContain('abcd-efgh');
		expect(result).toContain('fin');
	});

	it('masque aussi le texte libre à l\'intérieur des objets', () => {
		expect(redactSecrets({ log: 'x live_123456789_abcDEF123456' })).toEqual({ log: `x ${MASK}` });
	});

	it('détecte le masque', () => {
		expect(containsMask({ a: [{ b: MASK }] })).toBe(true);
		expect(containsMask({ a: 'x' })).toBe(false);
	});

	it('restaure la vraie valeur à la place du masque', () => {
		const result = restoreMasked(
			{ streamServiceSettings: { key: MASK, server: 'nouveau' }, autre: 1 },
			{ streamServiceSettings: { key: 'vrai', server: 'ancien' } },
		);
		expect(result).toEqual({ streamServiceSettings: { key: 'vrai', server: 'nouveau' }, autre: 1 });
	});

	it('supprime un masque sans valeur connue plutôt que de l\'écrire', () => {
		expect(restoreMasked({ key: MASK }, {})).toEqual({});
	});
});

describe('placement', () => {
	const canvas = { width: 1920, height: 1080 };
	const source = { width: 1000, height: 500 };
	const current = { scaleX: 1, scaleY: 1 };

	it('largeur en pourcentage, proportions conservées', () => {
		const result = computePlacement({ widthPct: 50 }, canvas, source, current);
		expect(result.scaleX).toBeCloseTo(0.96);
		expect(result.scaleY).toBeCloseTo(0.96);
	});

	it('coin bas droit avec marge', () => {
		const result = computePlacement({ anchor: 'bottom_right', margin: 20 }, canvas, source, current);
		expect(result.positionX).toBe(900);
		expect(result.positionY).toBe(560);
	});

	it('centre', () => {
		const result = computePlacement({ anchor: 'center' }, canvas, source, current);
		expect(result.positionX).toBe(460);
		expect(result.positionY).toBe(290);
	});

	it('bords centraux', () => {
		expect(computePlacement({ anchor: 'top_center' }, canvas, source, current)).toMatchObject({ positionX: 460, positionY: 0 });
		expect(computePlacement({ anchor: 'center_left' }, canvas, source, current)).toMatchObject({ positionX: 0, positionY: 290 });
		expect(computePlacement({ anchor: 'bottom_center' }, canvas, source, current)).toMatchObject({ positionX: 460, positionY: 580 });
		expect(computePlacement({ anchor: 'center_right' }, canvas, source, current)).toMatchObject({ positionX: 920, positionY: 290 });
	});

	it('cover remplit et centre', () => {
		const result = computePlacement({ fit: 'cover' }, canvas, { width: 1000, height: 1000 }, current);
		expect(result.scaleX).toBeCloseTo(1.92);
		expect(result.positionX).toBeCloseTo(0);
		expect(result.positionY).toBeCloseTo((1080 - 1920) / 2);
	});

	it('contain tient entier', () => {
		const result = computePlacement({ fit: 'contain' }, canvas, { width: 1000, height: 1000 }, current);
		expect(result.scaleX).toBeCloseTo(1.08);
		expect(result.positionY).toBeCloseTo(0);
	});

	it('stretch déforme pour remplir', () => {
		const result = computePlacement({ fit: 'stretch' }, canvas, source, current);
		expect(result.scaleX).toBeCloseTo(1.92);
		expect(result.scaleY).toBeCloseTo(2.16);
	});

	it('refuse une source sans taille', () => {
		expect(() => computePlacement({ widthPct: 10 }, canvas, { width: 0, height: 0 }, current)).toThrow(/pas de taille/);
	});

	it('garde l\'échelle actuelle si seul l\'ancrage change', () => {
		const result = computePlacement({ anchor: 'top_left' }, canvas, source, { scaleX: 0.5, scaleY: 0.5 });
		expect(result.scaleX).toBe(0.5);
	});
});

describe('modèles de messages', () => {
	it('résout plusieurs variables, y compris asynchrones', async () => {
		const result = await renderTemplate('$(a) et $(b x y)', async (name, arg) => (name === 'a' ? 'A' : `B:${arg}`));
		expect(result).toBe('A et B:x y');
	});

	it('ne ré-interprète pas une valeur fournie par un spectateur', async () => {
		const result = await renderTemplate('$(args)', () => '$(secret)');
		expect(result).toBe('$(secret)');
	});

	it('tirage dans les bornes', () => {
		expect(randomBetween('1 6', () => 0)).toBe('1');
		expect(randomBetween('1 6', () => 0.999)).toBe('6');
		expect(randomBetween('6 1')).toBeUndefined();
		expect(randomBetween('abc')).toBeUndefined();
	});

	it('durées', () => {
		expect(formatDuration(5 * 60_000)).toBe('5 min');
		expect(formatDuration(65 * 60_000)).toBe('1 h 05');
		expect(formatSince(new Date('2024-01-15'), new Date('2026-03-20'))).toBe('2 ans et 2 mois');
		expect(formatSince(new Date('2026-01-15'), new Date('2026-03-20'))).toBe('2 mois');
		expect(formatSince(new Date('2026-03-01'), new Date('2026-03-20'))).toBe('19 jours');
		expect(formatSince(new Date('2026-03-20T10:00:00Z'), new Date('2026-03-20T12:00:00Z'))).toBe("aujourd'hui");
	});

	it('nettoie les messages sortants', () => {
		expect(sanitizeOutgoing('/ban toto')).toBe('ban toto');
		expect(sanitizeOutgoing('.timeout toto')).toBe('timeout toto');
		expect(sanitizeOutgoing('!autrebot')).toBe('autrebot');
		expect(sanitizeOutgoing('ligne\nsuivante')).toBe('ligne suivante');
		expect(sanitizeOutgoing('a'.repeat(600))).toHaveLength(500);
	});
});

describe('détection de liens', () => {
	it.each([
		['va sur https://exemple.com/page', ['exemple.com']],
		['site.fr, et discord.gg/abc', ['site.fr', 'discord.gg']],
		['WWW.EXEMPLE.COM', ['exemple.com']],
	])('%s', (text, expected) => {
		expect(extractLinkDomains(text)).toEqual(expected);
	});

	it.each(['bonjour tout le monde', 'ok...super', 'version 1.2.3', 'a.b', 'fin. Puis autre'])('pas de lien dans : %s', (text) => {
		expect(extractLinkDomains(text)).toEqual([]);
	});
});

describe('permissions', () => {
	const none = { isBroadcaster: false, isModerator: false, isVip: false, isSubscriber: false };
	it('hiérarchie', () => {
		expect(hasPermission(none, 'everyone')).toBe(true);
		expect(hasPermission(none, 'subscriber')).toBe(false);
		expect(hasPermission({ ...none, isSubscriber: true }, 'subscriber')).toBe(true);
		expect(hasPermission({ ...none, isVip: true }, 'subscriber')).toBe(true);
		expect(hasPermission({ ...none, isSubscriber: true }, 'vip')).toBe(false);
		expect(hasPermission({ ...none, isModerator: true }, 'vip')).toBe(true);
		expect(hasPermission({ ...none, isModerator: true }, 'broadcaster')).toBe(false);
		expect(hasPermission({ ...none, isBroadcaster: true }, 'broadcaster')).toBe(true);
	});
});

describe('conversion des messages EventSub', () => {
	it('lit les badges', () => {
		const message = toChatMessage({
			message_id: 'm',
			chatter_user_id: '1',
			chatter_user_login: 'bob',
			chatter_user_name: 'Bob',
			broadcaster_user_id: '9',
			message: { text: 'salut' },
			badges: [{ set_id: 'moderator' }, { set_id: 'subscriber' }],
			color: '#fff',
		});
		expect(message).toMatchObject({ id: 'm', userId: '1', login: 'bob', displayName: 'Bob', text: 'salut', isModerator: true, isSubscriber: true, isVip: false, isBroadcaster: false });
	});

	it('reconnaît le streamer même sans badge', () => {
		const message = toChatMessage({ chatter_user_id: '9', broadcaster_user_id: '9', message: { text: 'x' } });
		expect(message.isBroadcaster).toBe(true);
	});
});

describe('documentation du protocole', () => {
	it('trouve une requête et ses paramètres', () => {
		const text = searchProtocol({ query: 'SetSceneItemTransform' });
		expect(text).toContain('REQUÊTE SetSceneItemTransform');
		expect(text).toContain('sceneItemTransform');
	});

	it('exige tous les termes', () => {
		expect(searchProtocol({ query: 'transform xyzabc' })).toContain('Aucun résultat');
	});

	it('filtre par type', () => {
		expect(searchProtocol({ query: 'StreamStateChanged', kind: 'event' })).toContain('ÉVÉNEMENT StreamStateChanged');
		expect(searchProtocol({ query: 'StreamStateChanged', kind: 'request' })).toContain('Aucun résultat');
	});
});

describe('registre des outils', () => {
	it('des noms uniques et valides pour MCP', () => {
		const names = allTools.map((tool) => tool.name);
		expect(new Set(names).size).toBe(names.length);
		for (const name of names) expect(name).toMatch(/^[a-z][a-z0-9_]{1,63}$/);
	});

	it('chaque outil a un titre et une description', () => {
		for (const tool of allTools) {
			expect(tool.title.length).toBeGreaterThan(2);
			expect(tool.description.length).toBeGreaterThan(10);
		}
	});

	it("aucun outil n'accepte de clé de stream en paramètre", () => {
		for (const tool of allTools) {
			expect(Object.keys(tool.schema.shape), tool.name).not.toContain('key');
			expect(Object.keys(tool.schema.shape), tool.name).not.toContain('streamKey');
		}
	});

	it('les actions publiques sont marquées sensibles', () => {
		for (const name of ['obs_stream_start', 'obs_stream_stop', 'bot_say', 'twitch_channel_update', 'twitch_action', 'multistream_toggle', 'obs_request', 'obs_batch']) {
			expect(allTools.find((tool) => tool.name === name)?.risk, name).toBe('sensitive');
		}
	});

	it('les lectures sont marquées en lecture seule', () => {
		for (const name of ['obs_status', 'obs_screenshot', 'obs_protocol_search', 'multistream_status', 'bot_status']) {
			expect(allTools.find((tool) => tool.name === name)?.risk, name).toBe('read');
		}
	});
});
