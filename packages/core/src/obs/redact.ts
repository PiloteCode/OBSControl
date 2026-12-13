// Masque les secrets avant qu'ils ne quittent la machine : tout ce qu'un outil renvoie part dans le contexte de Claude.
export const MASK = '••••••••';

const SECRET_FIELD =
	/^(key|stream_?key|password|passwd|server_?password|bearer_?token|access_?token|refresh_?token|token|secret|client_?secret|api_?key|authentication)$/i;

/** Formes connues de clés de stream, pour le texte libre comme les journaux. */
const SECRET_PATTERNS = [
	/\blive_\d+_[A-Za-z0-9]{10,}\b/g, // Twitch
	/\b[a-z0-9]{4}-[a-z0-9]{4}-[a-z0-9]{4}-[a-z0-9]{4}-[a-z0-9]{4}\b/g, // YouTube
	/\bsk-ant-[A-Za-z0-9_-]{10,}\b/g, // Anthropic
];

export function redactText(text: string): string {
	let result = text;
	for (const pattern of SECRET_PATTERNS) result = result.replace(pattern, MASK);
	return result;
}

/** Copie profonde dont les champs sensibles sont masqués. Un champ sensible vide le reste : son absence n'est pas un secret. */
export function redactSecrets<T>(value: T): T {
	return walk(value) as T;
}

function walk(value: unknown): unknown {
	if (Array.isArray(value)) return value.map(walk);
	if (typeof value === 'string') return redactText(value);
	if (value && typeof value === 'object') {
		const out: Record<string, unknown> = {};
		for (const [name, entry] of Object.entries(value)) {
			if (SECRET_FIELD.test(name) && typeof entry === 'string' && entry.length > 0) out[name] = MASK;
			else out[name] = walk(entry);
		}
		return out;
	}
	return value;
}

/** Vrai si la valeur contient le masque : la réécrire effacerait le vrai secret. */
export function containsMask(value: unknown): boolean {
	if (value === MASK) return true;
	if (Array.isArray(value)) return value.some(containsMask);
	if (value && typeof value === 'object') return Object.values(value).some(containsMask);
	return false;
}

/** Remplace chaque masque de `incoming` par la valeur correspondante de `current`. */
export function restoreMasked(incoming: Record<string, unknown>, current: Record<string, unknown>): Record<string, unknown> {
	const out: Record<string, unknown> = {};
	for (const [name, entry] of Object.entries(incoming)) {
		if (entry === MASK) {
			if (name in current) out[name] = current[name];
		} else if (entry && typeof entry === 'object' && !Array.isArray(entry)) {
			const nested = current[name];
			out[name] = restoreMasked(
				entry as Record<string, unknown>,
				nested && typeof nested === 'object' ? (nested as Record<string, unknown>) : {},
			);
		} else {
			out[name] = entry;
		}
	}
	return out;
}
