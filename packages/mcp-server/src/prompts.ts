// Prompts prêts à l'emploi : dans Claude Code, ils apparaissent comme /mcp__obscontrol__<nom>.
import type { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { z } from 'zod';

function userPrompt(text: string) {
	return { messages: [{ role: 'user' as const, content: { type: 'text' as const, text } }] };
}

export function registerPrompts(server: McpServer): void {
	server.registerPrompt(
		'go_live',
		{
			title: 'Préparer et lancer le direct',
			description: 'Vérifie tout avant de lancer le direct sur Twitch et YouTube, puis attend ton feu vert.',
			argsSchema: { title: z.string().optional().describe('Titre du direct') },
		},
		({ title }) =>
			userPrompt(`Prépare mon direct, étape par étape.
1. obs_status : scène en cours, encodeur, performances.
2. multistream_status : chaque destination a-t-elle une clé ? Signale ce qui manque.
3. obs_audio_levels : le micro capte-t-il ? Une source sature-t-elle ?
4. obs_screenshot : montre-moi ce que les spectateurs vont voir et signale tout souci visuel.
5. twitch_channel_get${title ? ` puis propose de mettre le titre « ${title} » sur Twitch et YouTube` : ' : le titre et la catégorie sont-ils à jour ?'}.
Fais-moi un résumé court, avec les points bloquants en premier. Ne lance le direct qu'après ma confirmation explicite.`),
	);

	server.registerPrompt(
		'diagnostic',
		{
			title: 'Diagnostiquer un problème',
			description: 'Analyse les performances, les journaux et le réseau pour trouver la cause d\'un problème.',
			argsSchema: { symptom: z.string().optional().describe('Ce que tu constates : saccades, son coupé, images perdues...') },
		},
		({ symptom }) =>
			userPrompt(`Diagnostique mon OBS${symptom ? ` : ${symptom}` : ''}.
Consulte obs_status (images perdues au rendu, à l'encodage, sur le réseau), multistream_status (par destination) et obs_logs (filtre sur les erreurs si besoin).
Distingue bien surcharge du rendu, de l'encodeur, et problème réseau. Donne la cause la plus probable, ce qui l'indique dans les données, et la correction à faire. Ne change rien sans me demander.`),
	);

	server.registerPrompt(
		'setup_scenes',
		{
			title: 'Construire mes scènes de stream',
			description: 'Crée les scènes habituelles (le live arrive, jeu, pause, fin du live) à partir de tes fichiers.',
			argsSchema: { assetsFolder: z.string().optional().describe('Dossier contenant tes visuels et vidéos') },
		},
		({ assetsFolder }) =>
			userPrompt(`Aide-moi à construire mes scènes de stream${assetsFolder ? ` avec les fichiers du dossier ${assetsFolder}` : ''}.
1. Regarde ce qui existe déjà (obs_scenes avec includeItems) et ne supprime rien.
2. Propose-moi un plan : scènes, sources, ordre, audio. Attends mon accord avant de créer quoi que ce soit.
3. Une fois d'accord, crée tout en consultant obs_describe_properties pour chaque type de source.
4. Vérifie chaque scène avec obs_screenshot et corrige les placements.`),
	);
}
