#!/usr/bin/env node
// Serveur MCP OBSControl (stdio) : expose OBS, le multistream et le bot à Claude.
// Rien ne doit être écrit sur stdout en dehors du protocole MCP : les journaux vont sur stderr.
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { allTools, createHttpBridge, ObsConnection, runTool, SERVER_INSTRUCTIONS, type Tool, type ToolContext } from '@obscontrol/core';
import { z } from 'zod';
import { registerPrompts } from './prompts.js';

const server = new McpServer({ name: 'obscontrol', version: '1.0.0' }, { instructions: SERVER_INSTRUCTIONS });

const ctx: ToolContext = {
	obs: new ObsConnection(),
	app: createHttpBridge(),
};

// Annotations reprises par les clients MCP pour leurs demandes de permission.
function annotations(tool: Tool) {
	return {
		title: tool.title,
		readOnlyHint: tool.risk === 'read',
		destructiveHint: tool.risk === 'sensitive',
		idempotentHint: tool.risk === 'read',
		openWorldHint: tool.name.startsWith('twitch_') || tool.name.startsWith('youtube_') || tool.name === 'bot_say',
	};
}

for (const tool of allTools) {
	server.registerTool(
		tool.name,
		{
			title: tool.title,
			description: tool.description,
			inputSchema: tool.schema as z.ZodObject<z.ZodRawShape>,
			annotations: annotations(tool),
		},
		async (args: unknown) => (await runTool(tool, args, ctx)) as never,
	);
}

registerPrompts(server);

async function shutdown(): Promise<void> {
	await ctx.obs.disconnect().catch(() => {});
	process.exit(0);
}
process.on('SIGINT', shutdown);
process.on('SIGTERM', shutdown);
process.stdin.on('close', shutdown);

server
	.connect(new StdioServerTransport())
	.then(() => console.error(`[obscontrol] serveur MCP prêt, ${allTools.length} outils`))
	.catch((error) => {
		console.error('[obscontrol] démarrage impossible :', error);
		process.exit(1);
	});
