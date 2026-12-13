import { Check, Minus, Settings, TriangleAlert } from 'lucide-react';
import { useState, type ReactNode } from 'react';
import type { AppSettings, SecretFlags, SetupStatus } from '../../../shared/types';
import { CLAUDE_MODELS, DraftInput, Field, PageHeader, Section, SimpleSelect, ToggleRow } from '@/components/common';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { call, useAction, useRpc } from '@/lib/rpc';
import { cn } from '@/lib/utils';

function CheckLine({ state, title, detail, children }: { state: 'ok' | 'warn' | 'off'; title: string; detail?: ReactNode; children?: ReactNode }) {
	return (
		<div className="flex items-center gap-3 py-2.5">
			<span
				aria-label={state === 'ok' ? 'Prêt' : state === 'warn' ? 'À faire' : 'Facultatif'}
				className={cn('flex size-6 shrink-0 items-center justify-center rounded-md border border-border bg-surface', state === 'ok' && 'text-success', state === 'warn' && 'text-warning', state === 'off' && 'text-subtle-foreground')}
			>
				{state === 'ok' ? <Check className="size-3.5" /> : state === 'warn' ? <TriangleAlert className="size-3.5" /> : <Minus className="size-3.5" />}
			</span>
			<div className="min-w-0 flex-1">
				<div className="text-[13px] font-medium">{title}</div>
				{detail && <div className="text-xs text-muted-foreground">{detail}</div>}
			</div>
			{children}
		</div>
	);
}

/** Enregistre une valeur secrète : le champ ne réaffiche jamais ce qui est stocké. */
function SecretField({ label, isSet, placeholder, method, param, hint }: { label: string; isSet: boolean; placeholder?: string; method: string; param: string; hint?: ReactNode }) {
	const [value, setValue] = useState('');
	const { run, busy } = useAction(['settings.get']);
	return (
		<Field label={label} hint={hint}>
			<div className="flex gap-2">
				<Input type="password" autoComplete="off" value={value} placeholder={isSet ? 'Enregistrée : saisis-en une autre pour la remplacer' : placeholder} onChange={(event) => setValue(event.target.value)} />
				<Button
					disabled={!value.trim() || busy}
					onClick={(event) => {
						event.preventDefault();
						void run(() => call(method, { [param]: value }), 'Enregistré.').then((ok) => ok && setValue(''));
					}}
				>
					Enregistrer
				</Button>
				{isSet && (
					<Button
						variant="ghost"
						disabled={busy}
						onClick={(event) => {
							event.preventDefault();
							void run(() => call(method, { [param]: '' }), 'Effacé.');
						}}
					>
						Effacer
					</Button>
				)}
			</div>
		</Field>
	);
}

export function SettingsPage() {
	const { data: setup } = useRpc<SetupStatus>('setup.status', { interval: 4000 });
	const { data: current, refetch } = useRpc<{ settings: AppSettings; secrets: SecretFlags }>('settings.get', { interval: 4000 });
	const { run, busy } = useAction(['setup.status', 'settings.get']);

	if (!setup || !current) return <div className="h-full" />;
	const { settings, secrets } = current;

	const update = (change: Partial<AppSettings>) => void call('settings.update', change).then(() => refetch());

	const pluginDetail = setup.plugin.loaded
		? 'Chargé dans OBS : multistream et fonctions avancées disponibles.'
		: setup.plugin.installed
			? setup.obs.running
				? 'Installé, mais pas encore chargé : redémarre OBS.'
				: "Installé : il sera chargé au prochain lancement d'OBS."
			: setup.obs.running
				? "Ferme OBS pour pouvoir l'installer."
				: 'À installer pour le multistream et les fonctions avancées.';

	return (
		<div className="h-full overflow-y-auto px-7 pt-11 pb-8">
			<div className="mx-auto max-w-3xl">
				<PageHeader icon={Settings} title="Réglages" description="Installation, clés et comptes." />

				<div className="flex flex-col gap-4">
					<Section title="Installation">
						<div className="divide-y divide-border">
							<CheckLine state={setup.obs.installed ? 'ok' : 'warn'} title="OBS Studio" detail={setup.obs.installed ? `Version ${setup.obs.version ?? 'inconnue'}, ${setup.obs.running ? 'ouvert' : 'fermé'}` : 'Introuvable : installe OBS Studio.'} />
							<CheckLine state={setup.plugin.loaded ? 'ok' : 'warn'} title="Plugin natif OBSControl" detail={pluginDetail}>
								{!setup.plugin.loaded && (
									<Button disabled={busy || setup.obs.running || !setup.plugin.available} onClick={() => void run(() => call('setup.installPlugin'), 'Plugin installé. Lance OBS pour le charger.')}>
										{setup.plugin.installed ? 'Réinstaller' : 'Installer'}
									</Button>
								)}
							</CheckLine>
							<CheckLine
								state={setup.webSocket.enabled ? 'ok' : 'warn'}
								title="Serveur WebSocket d'OBS"
								detail={
									setup.webSocket.enabled ? (
										`Actif sur le port ${setup.webSocket.port}. Mot de passe lu automatiquement.`
									) : (
										<>
											Dans OBS : <b>Outils, Paramètres du serveur WebSocket, Activer le serveur WebSocket</b>.
										</>
									)
								}
							>
								{!setup.webSocket.enabled && !setup.obs.running && (
									<Button disabled={busy} onClick={() => void run(() => call('setup.enableWebSocket'), 'Serveur activé. Lance OBS.')}>
										Activer
									</Button>
								)}
							</CheckLine>
							<CheckLine
								state={setup.mcp.claudeCode ? 'ok' : setup.mcp.claudeCliFound ? 'warn' : 'off'}
								title="Claude Code"
								detail={setup.mcp.claudeCode ? 'Serveur MCP enregistré : Claude Code pilote OBS dans tous tes projets.' : setup.mcp.claudeCliFound ? 'Enregistre le serveur MCP pour piloter OBS depuis Claude Code.' : 'Claude Code non détecté.'}
							>
								{setup.mcp.claudeCliFound && (
									<Button variant={setup.mcp.claudeCode ? 'outline' : 'default'} disabled={busy} onClick={() => void run(() => call('setup.registerClaudeCode'), 'Enregistré dans Claude Code.')}>
										{setup.mcp.claudeCode ? 'Réenregistrer' : 'Enregistrer'}
									</Button>
								)}
							</CheckLine>
							<CheckLine state={setup.mcp.claudeDesktop ? 'ok' : 'off'} title="Claude Desktop" detail={setup.mcp.claudeDesktop ? 'Serveur MCP enregistré. Redémarre Claude Desktop si besoin.' : 'Facultatif : pour piloter OBS depuis Claude Desktop.'}>
								<Button variant="outline" disabled={busy} onClick={() => void run(() => call('setup.registerClaudeDesktop'), 'Enregistré dans Claude Desktop : redémarre-le.')}>
									{setup.mcp.claudeDesktop ? 'Réenregistrer' : 'Enregistrer'}
								</Button>
							</CheckLine>
						</div>
					</Section>

					<Section title="Claude" description="Le chat de l'application et les réponses du bot passent par l'API Anthropic, facturée à l'usage.">
						<div className="flex flex-col gap-3.5">
							<SecretField label="Clé API Anthropic" isSet={secrets.anthropicKey} placeholder="sk-ant-..." method="settings.setAnthropicKey" param="key" hint="Chiffrée par Windows, jamais réaffichée." />
							<Field label="Modèle du chat">
								<SimpleSelect label="Modèle du chat" value={settings.chat.model} options={CLAUDE_MODELS} onChange={(model) => update({ chat: { ...settings.chat, model } })} />
							</Field>
						</div>
					</Section>

					<Section title="Plateformes">
						<div className="flex flex-col gap-3.5">
							<Field label="ID client Twitch" hint="Application publique créée sur dev.twitch.tv. Les comptes se connectent dans la page Bot Twitch.">
								<DraftInput value={settings.twitchClientId} onCommit={(twitchClientId) => update({ twitchClientId: twitchClientId.trim() })} />
							</Field>

							<div className="flex flex-col gap-3.5 border-t border-border pt-3.5">
								<p className="text-xs text-muted-foreground">
									YouTube est facultatif : le multistream n'a besoin que de la clé de stream. Ces réglages servent à changer le titre du direct depuis ici ou via Claude. Il faut un identifiant OAuth « Application de bureau » sur la{' '}
									<a href="https://console.cloud.google.com/apis/credentials" target="_blank" rel="noreferrer" className="text-foreground underline">
										console Google Cloud
									</a>
									, avec l'API YouTube Data v3 activée.
								</p>
								<Field label="ID client Google">
									<DraftInput value={settings.youtubeClientId} onCommit={(youtubeClientId) => update({ youtubeClientId: youtubeClientId.trim() })} />
								</Field>
								<SecretField label="Secret client Google" isSet={secrets.youtubeSecret} method="settings.setYoutubeSecret" param="secret" />
								<div className="flex items-center gap-2">
									{secrets.youtubeConnected ? (
										<>
											<Badge variant="success">Compte YouTube connecté</Badge>
											<Button variant="ghost" onClick={() => void run(() => call('youtube.disconnect'))}>
												Déconnecter
											</Button>
										</>
									) : (
										<Button variant="outline" disabled={!settings.youtubeClientId || !secrets.youtubeSecret || busy} onClick={() => void run(() => call('youtube.connect'), 'Compte YouTube connecté.')}>
											Connecter mon compte YouTube
										</Button>
									)}
								</div>
							</div>
						</div>
					</Section>

					<Section aria-label="Lancement">
						<ToggleRow checked={settings.launchWithObs} onChange={(launchWithObs) => update({ launchWithObs })} label="Lancer OBSControl automatiquement avec OBS" hint="Passe par le plugin, qui ouvre l'application au démarrage d'OBS." />
					</Section>
				</div>
			</div>
		</div>
	);
}
