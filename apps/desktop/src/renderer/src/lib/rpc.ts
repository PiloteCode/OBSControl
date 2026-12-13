// Accès au processus principal depuis l'interface.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useRef } from 'react';
import { toast } from 'sonner';

declare global {
	interface Window {
		obscontrol: {
			call(method: string, params?: unknown): Promise<any>;
			on(channel: string, listener: (payload: any) => void): () => void;
		};
	}
}

/** Retire le préfixe technique ajouté par Electron aux erreurs. */
export function errorText(error: unknown): string {
	const message = error instanceof Error ? error.message : String(error);
	return message.replace(/^Error invoking remote method 'rpc': (Error: )?/, '');
}

export const call = (method: string, params?: unknown): Promise<any> => window.obscontrol.call(method, params);

export function useChannel(channel: string, listener: (payload: any) => void): void {
	const latest = useRef(listener);
	latest.current = listener;
	useEffect(() => window.obscontrol.on(channel, (payload) => latest.current(payload)), [channel]);
}

/** Lit une méthode. Avec `interval`, la valeur se rafraîchit tant que la fenêtre est visible. */
export function useRpc<T>(method: string, options: { interval?: number; enabled?: boolean; params?: unknown } = {}) {
	return useQuery<T, Error>({
		queryKey: options.params === undefined ? [method] : [method, options.params],
		queryFn: () => call(method, options.params),
		refetchInterval: options.interval ?? false,
		enabled: options.enabled ?? true,
		retry: false,
		// Quand les paramètres changent, l'ancienne valeur reste affichée le temps de la réponse.
		placeholderData: (previous) => previous,
	});
}

export interface PresentStar {
	login: string;
	displayName: string;
	avatarUrl?: string;
}

export interface BotStatus {
	running: boolean;
	chatConnected: boolean;
	eventsConnected: boolean;
	lastError: string | null;
	presence: { active: boolean; lastPollAt: number | null; present: PresentStar[]; error: string | null; missingScope: boolean };
}

/** État du bot, tenu à jour par ses événements et, si besoin, par un relevé régulier. */
export function useBotStatus(interval?: number) {
	const query = useRpc<BotStatus>('bot.status', { interval });
	const refresh = () => void query.refetch();
	useChannel('bot:status', refresh);
	useChannel('bot:presence', refresh);
	return query;
}

/** Réglages du bot : l'affichage change tout de suite, le processus principal valide ensuite. */
export function useBotSettings() {
	const queryClient = useQueryClient();
	const { data: settings } = useRpc<any>('bot.settings');
	const update = useCallback(
		(change: Record<string, unknown>) => {
			const previous = queryClient.getQueryData(['bot.settings']);
			queryClient.setQueryData(['bot.settings'], (current: any) => ({ ...current, ...change }));
			call('bot.settings', { settings: change })
				.then((next) => queryClient.setQueryData(['bot.settings'], next))
				.catch((error) => {
					queryClient.setQueryData(['bot.settings'], previous);
					toast.error(errorText(error));
				});
		},
		[queryClient],
	);
	return { settings, update };
}

/**
 * Lance une action. Une erreur s'affiche en notification, un succès peut en afficher une aussi,
 * et les données indiquées sont relues. Rend vrai si l'action a réussi.
 */
export function useAction(invalidate: string[] = []) {
	const queryClient = useQueryClient();
	const mutation = useMutation({ mutationFn: (action: () => Promise<unknown>) => action() });
	const run = useCallback(
		async (action: () => Promise<any>, success?: string | ((result: any) => string)): Promise<boolean> => {
			try {
				const result = await mutation.mutateAsync(action);
				if (success) toast.success(typeof success === 'function' ? success(result) : success);
				for (const key of invalidate) void queryClient.invalidateQueries({ queryKey: [key] });
				return true;
			} catch (error) {
				toast.error(errorText(error));
				return false;
			}
		},
		// `invalidate` est une liste littérale recréée à chaque rendu : sa valeur compte, pas son identité.
		// eslint-disable-next-line react-hooks/exhaustive-deps
		[mutation.mutateAsync, queryClient, invalidate.join()],
	);
	return { run, busy: mutation.isPending };
}
