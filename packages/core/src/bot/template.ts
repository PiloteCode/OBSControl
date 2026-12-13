// Variables des réponses : $(user), $(random 1 100)... Remplacement de texte uniquement, jamais d'exécution de code.

export type TemplateResolver = (name: string, argument: string) => string | Promise<string> | undefined;

const VARIABLE = /\$\((\w+)(?:\s+([^)]*))?\)/g;

/** Remplace les variables connues. Une variable inconnue reste telle quelle, pour que l'erreur se voie. */
export async function renderTemplate(template: string, resolve: TemplateResolver): Promise<string> {
	const matches = [...template.matchAll(VARIABLE)];
	const values = await Promise.all(matches.map((match) => resolve((match[1] ?? '').toLowerCase(), match[2]?.trim() ?? '')));

	let result = '';
	let last = 0;
	matches.forEach((match, index) => {
		const start = match.index ?? 0;
		result += template.slice(last, start);
		result += values[index] ?? match[0];
		last = start + match[0].length;
	});
	return result + template.slice(last);
}

/** Tirage borné, utilisé par $(random a b). */
export function randomBetween(argument: string, random: () => number = Math.random): string | undefined {
	const parts = argument.split(/\s+/).map(Number);
	const low = parts[0];
	const high = parts[1];
	if (low === undefined || high === undefined || !Number.isFinite(low) || !Number.isFinite(high) || high < low) return undefined;
	return String(Math.floor(random() * (high - low + 1)) + Math.ceil(low));
}

export function formatDuration(ms: number): string {
	const totalMinutes = Math.floor(ms / 60_000);
	const hours = Math.floor(totalMinutes / 60);
	const minutes = totalMinutes % 60;
	if (hours === 0) return `${minutes} min`;
	return `${hours} h ${String(minutes).padStart(2, '0')}`;
}

export function formatSince(from: Date, to: Date): string {
	let months = (to.getFullYear() - from.getFullYear()) * 12 + to.getMonth() - from.getMonth();
	if (to.getDate() < from.getDate()) months--;
	if (months >= 12) {
		const years = Math.floor(months / 12);
		const rest = months % 12;
		return `${years} an${years > 1 ? 's' : ''}${rest ? ` et ${rest} mois` : ''}`;
	}
	if (months >= 1) return `${months} mois`;
	const days = Math.floor((to.getTime() - from.getTime()) / 86_400_000);
	return days >= 1 ? `${days} jour${days > 1 ? 's' : ''}` : "aujourd'hui";
}

/**
 * Nettoie un message avant envoi. Une réponse peut contenir du texte de spectateur ou d'IA :
 * elle ne doit pas pouvoir passer pour une commande de chat.
 */
export function sanitizeOutgoing(text: string, maxLength = 500): string {
	const flattened = text.replace(/\s*[\r\n]+\s*/g, ' ').trim();
	const safe = flattened.replace(/^[/.!]+\s*/, '');
	if (safe.length <= maxLength) return safe;
	return `${safe.slice(0, maxLength - 1).trimEnd()}…`;
}
