// Recherche dans la documentation officielle du protocole obs-websocket (embarquée).
import protocol from './protocol-data.json' with { type: 'json' };

interface Field {
	name: string;
	type: string;
	description: string;
	optional?: boolean;
	restrictions?: string;
	whenOmitted?: string;
}

function fieldLine(field: Field): string {
	const flags = [field.optional ? 'optionnel' : null, field.restrictions, field.whenOmitted ? `si omis : ${field.whenOmitted}` : null]
		.filter(Boolean)
		.join(' ; ');
	return `  ${field.name}: ${field.type}${flags ? ` (${flags})` : ''} : ${field.description}`;
}

function score(name: string, description: string, terms: string[]): number {
	const lowerName = name.toLowerCase();
	const lowerDescription = description.toLowerCase();
	let total = 0;
	for (const term of terms) {
		if (lowerName === term) total += 10;
		else if (lowerName.includes(term)) total += 4;
		else if (lowerDescription.includes(term)) total += 1;
		else return 0; // tous les termes doivent apparaître
	}
	return total;
}

export interface ProtocolSearchOptions {
	query?: string;
	category?: string;
	kind?: 'request' | 'event' | 'enum';
	limit?: number;
}

/** Rend une documentation lisible des requêtes et événements correspondant à la recherche. */
export function searchProtocol({ query = '', category, kind, limit = 15 }: ProtocolSearchOptions): string {
	const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
	const blocks: { score: number; text: string }[] = [];

	if (!kind || kind === 'request') {
		for (const request of protocol.requests) {
			if (category && request.category !== category.toLowerCase()) continue;
			const value = terms.length ? score(request.name, request.description, terms) : 1;
			if (value === 0) continue;
			const parts = [`REQUÊTE ${request.name} [${request.category}]`, request.description];
			if (request.fields.length) parts.push('Paramètres :', ...request.fields.map(fieldLine));
			if (request.response.length) parts.push('Réponse :', ...request.response.map(fieldLine));
			blocks.push({ score: value, text: parts.join('\n') });
		}
	}
	if (!kind || kind === 'event') {
		for (const event of protocol.events) {
			if (category && event.subscription.toLowerCase() !== category.toLowerCase()) continue;
			const value = terms.length ? score(event.name, event.description, terms) : 1;
			if (value === 0) continue;
			const parts = [`ÉVÉNEMENT ${event.name} [${event.subscription}]`, event.description];
			if (event.fields.length) parts.push('Données :', ...event.fields.map(fieldLine));
			blocks.push({ score: value, text: parts.join('\n') });
		}
	}
	if (!kind || kind === 'enum') {
		for (const entry of protocol.enums) {
			const value = terms.length ? score(entry.name, entry.values.map((v) => v.name).join(' '), terms) : 1;
			if (value === 0) continue;
			blocks.push({
				score: value,
				text: [`ÉNUMÉRATION ${entry.name}`, ...entry.values.map((v) => `  ${v.name} = ${v.value} : ${v.description}`)].join('\n'),
			});
		}
	}

	if (blocks.length === 0) {
		return `Aucun résultat. Catégories de requêtes : ${[...new Set(protocol.requests.map((r) => r.category))].join(', ')}.`;
	}
	const sorted = blocks.sort((a, b) => b.score - a.score);
	const shown = sorted.slice(0, limit).map((block) => block.text);
	if (sorted.length > limit) shown.push(`... ${sorted.length - limit} autre(s) résultat(s) : affine la recherche.`);
	return shown.join('\n\n');
}

export function listRequestNames(): string[] {
	return protocol.requests.map((request) => request.name);
}
