// Star tracker : détecte l'arrivée sur le stream de personnes d'une liste, et déclenche leur alerte.
//
// Twitch ne signale pas les arrivées en temps réel : on compare à intervalle régulier la liste des
// spectateurs connectés au chat. Un message dans le chat prouve aussi la présence, sans attendre.
// Limite de Twitch : un spectateur déconnecté de son compte ou sans chat reste invisible.
import type { AlertRule } from './types.js';

/** La liste de Twitch a du retard : quelqu'un qui vient d'écrire reste considéré présent ce temps-là. */
const SPOKE_TTL_MS = 5 * 60_000;

export interface Chatter {
	login: string;
	displayName: string;
}

export interface PresenceDeps {
	fetchChatters(): Promise<Chatter[]>;
	rules(): AlertRule[];
	isLive(): boolean;
	isEnabled(): boolean;
	/** Faux si le compte n'autorise pas la lecture de la liste : seuls les messages du chat sont alors détectés. */
	canListViewers?(): boolean;
	onArrival(rule: AlertRule, chatter: Chatter): void;
	onChange?(present: Chatter[]): void;
	onError?(message: string): void;
	now?(): number;
}

export interface PresenceStatus {
	active: boolean;
	lastPollAt: number | null;
	present: Chatter[];
	error: string | null;
}

/** Normalise une saisie : « @Pseudo » ou un lien vers la chaîne deviennent « pseudo ». */
export function normalizeLogin(value: string): string {
	return value
		.trim()
		.toLowerCase()
		.replace(/^https?:\/\/(www\.)?twitch\.tv\//, '')
		.replace(/^@/, '')
		.replace(/[/?#].*$/, '');
}

function viewerRules(rules: AlertRule[]): (AlertRule & { trigger: Extract<AlertRule['trigger'], { type: 'viewer_joined' }> })[] {
	return rules.filter((rule) => rule.enabled && rule.trigger.type === 'viewer_joined') as never;
}

export class PresenceTracker {
	/** Personnes des listes actuellement présentes : login vers informations. */
	private present = new Map<string, Chatter>();
	/** Dernière alerte par règle et par personne. */
	private lastAlert = new Map<string, number>();
	/** Personnes des listes qui ont écrit récemment. */
	private spoke = new Map<string, { chatter: Chatter; at: number }>();
	private lastPollAt: number | null = null;
	private error: string | null = null;
	private polling = false;

	constructor(private readonly deps: PresenceDeps) {}

	private now(): number {
		return this.deps.now?.() ?? Date.now();
	}

	status(): PresenceStatus {
		return { active: this.isActive(), lastPollAt: this.lastPollAt, present: [...this.present.values()], error: this.error };
	}

	private applies(rule: ReturnType<typeof viewerRules>[number]): boolean {
		return !rule.trigger.onlyWhenLive || this.deps.isLive();
	}

	/** Vrai s'il y a lieu de demander la liste des spectateurs à Twitch. */
	private isActive(): boolean {
		if (!this.deps.isEnabled() || this.deps.canListViewers?.() === false) return false;
		return viewerRules(this.deps.rules()).some((rule) => this.applies(rule));
	}

	/** Nouveau direct : tout le monde peut de nouveau déclencher son alerte. */
	resetSession(): void {
		this.lastAlert.clear();
		this.spoke.clear();
		this.setPresent(new Map());
	}

	/** Compare la liste des spectateurs aux listes de stars. Ne lève jamais. */
	async poll(): Promise<void> {
		if (this.polling) return;
		if (!this.deps.isEnabled()) {
			this.setPresent(new Map());
			return;
		}

		this.polling = true;
		try {
			const byLogin = new Map<string, Chatter>();
			if (this.isActive()) {
				for (const chatter of await this.deps.fetchChatters()) byLogin.set(chatter.login.toLowerCase(), chatter);
				this.lastPollAt = this.now();
				this.setError(null);
			}

			const next = new Map<string, Chatter>();
			for (const rule of viewerRules(this.deps.rules())) {
				if (!this.applies(rule)) continue;
				for (const login of rule.trigger.logins) {
					const listed = byLogin.get(login);
					if (listed) {
						next.set(login, listed);
						this.fireIfDue(rule, login, listed);
						continue;
					}
					const spoke = this.spoke.get(login);
					if (spoke && this.now() - spoke.at < SPOKE_TTL_MS) next.set(login, spoke.chatter);
				}
			}
			this.setPresent(next);
		} catch (error) {
			this.setError(error instanceof Error ? error.message : String(error));
		} finally {
			this.polling = false;
		}
	}

	/** Un message dans le chat prouve la présence : l'alerte part sans attendre le prochain relevé. */
	noteChatter(login: string, displayName: string): void {
		if (!this.deps.isEnabled()) return;
		const normalized = login.toLowerCase();
		const chatter = { login: normalized, displayName };
		let matched = false;
		for (const rule of viewerRules(this.deps.rules())) {
			if (!this.applies(rule) || !rule.trigger.logins.includes(normalized)) continue;
			matched = true;
			this.fireIfDue(rule, normalized, chatter);
		}
		if (!matched) return;
		this.spoke.set(normalized, { chatter, at: this.now() });
		if (!this.present.has(normalized)) this.setPresent(new Map(this.present).set(normalized, chatter));
	}

	private fireIfDue(rule: ReturnType<typeof viewerRules>[number], login: string, chatter: Chatter): void {
		const key = `${rule.id}:${login}`;
		const last = this.lastAlert.get(key);
		if (last !== undefined && this.now() - last < rule.trigger.cooldownMin * 60_000) return;
		this.lastAlert.set(key, this.now());
		this.deps.onArrival(rule, chatter);
	}

	private setPresent(next: Map<string, Chatter>): void {
		const changed = next.size !== this.present.size || [...next.keys()].some((login) => !this.present.has(login));
		this.present = next;
		if (changed) this.deps.onChange?.([...next.values()]);
	}

	private setError(message: string | null): void {
		if (message && message !== this.error) this.deps.onError?.(message);
		this.error = message;
	}
}
