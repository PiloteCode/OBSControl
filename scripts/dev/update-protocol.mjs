#!/usr/bin/env node
// Régénère la documentation embarquée du protocole obs-websocket à partir du protocol.json officiel.
//   node scripts/dev/update-protocol.mjs <protocol.json>
// La source se trouve dans le dépôt obsproject/obs-websocket : docs/generated/protocol.json
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const input = process.argv[2];
if (!input) {
	console.error('Usage : node scripts/dev/update-protocol.mjs <protocol.json>');
	process.exit(1);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const protocol = JSON.parse(readFileSync(input, 'utf8'));

const field = (f) => ({
	name: f.valueName,
	type: f.valueType,
	description: f.valueDescription,
	...(f.valueOptional ? { optional: true } : {}),
	...(f.valueRestrictions && f.valueRestrictions !== 'None' ? { restrictions: f.valueRestrictions } : {}),
	...(f.valueOptionalBehavior && f.valueOptionalBehavior !== 'None' ? { whenOmitted: f.valueOptionalBehavior } : {}),
});

const output = {
	requests: protocol.requests
		.filter((r) => !r.deprecated)
		.map((r) => ({
			name: r.requestType,
			category: r.category,
			description: r.description,
			fields: (r.requestFields ?? []).map(field),
			response: (r.responseFields ?? []).map(field),
		})),
	events: protocol.events
		.filter((e) => !e.deprecated)
		.map((e) => ({
			name: e.eventType,
			subscription: e.eventSubscription,
			description: e.description,
			fields: (e.dataFields ?? []).map(field),
		})),
	enums: protocol.enums.map((e) => ({
		name: e.enumType,
		values: e.enumIdentifiers.map((v) => ({ name: v.enumIdentifier, value: v.enumValue, description: v.description })),
	})),
};

const target = join(root, 'packages', 'core', 'src', 'obs', 'protocol-data.json');
writeFileSync(target, `${JSON.stringify(output)}\n`);
console.log(`${output.requests.length} requêtes, ${output.events.length} événements, ${output.enums.length} énumérations -> ${target}`);
