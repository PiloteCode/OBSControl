import { Bot as BotIcon, Copy, LogIn, LogOut, Pencil, Play, Plus, Send, Sparkles, Square, Trash2 } from 'lucide-react';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { toast } from 'sonner';
import { CLAUDE_MODELS, ConfirmButton, DraftInput, DraftNumber, DraftTextarea, Field, Notice, PageHeader, PERMISSIONS, Section, SimpleSelect, StatusDot, ToggleRow } from '@/components/common';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Switch } from '@/components/ui/switch';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Textarea } from '@/components/ui/textarea';
import { call, useAction, useBotSettings, useBotStatus, useChannel, useRpc, type BotStatus } from '@/lib/rpc';
import { cn } from '@/lib/utils';

interface Accounts {
	clientIdSet: boolean;
	broadcaster: string | null;
	bot: string | null;
}

const permissionLabel = (id: string) => PERMISSIONS.find((permission) => permission.value === id)?.label ?? id;

// --- Connexion des comptes -------------------------------------------------

function ClientIdSetup() {
	const [clientId, setClientId] = useState('');
	const { run, busy } = useAction(['twitch.accounts']);
	return (
		<Section title="Relier le bot à Twitch" aria-label="Application Twitch">
			<ol className="mb-3 list-decimal space-y-1 pl-5 text-[13px] text-muted-foreground">
				<li>
					Ouvre la{' '}
					<a href="https://dev.twitch.tv/console/apps/create" target="_blank" rel="noreferrer" className="text-foreground underline">
						console développeur Twitch
					</a>{' '}
					et crée une application, avec un nom qui ne contient pas le mot Twitch.
				</li>
				<li>
					URL de redirection : <code className="font-mono text-xs text-foreground">https://localhost</code>. Catégorie : <b className="text-foreground">Chat Bot</b>. Type de client : <b className="text-foreground">Public</b>.
				</li>
				<li>Copie l'ID client et colle-le ici. Aucun secret n'est nécessaire.</li>
			</ol>
			<div className="flex gap-2">
				<Input value={clientId} placeholder="ID client" aria-label="ID client Twitch" onChange={(event) => setClientId(event.target.value)} />
				<Button disabled={!clientId.trim() || busy} onClick={() => void run(() => call('settings.update', { twitchClientId: clientId.trim() }))}>
					Enregistrer
				</Button>
			</div>
		</Section>
	);
}

function AccountsCard({ accounts, status }: { accounts: Accounts; status?: BotStatus }) {
	const [code, setCode] = useState<{ userCode: string; verificationUri: string } | null>(null);
	const { run, busy } = useAction(['twitch.accounts', 'bot.status']);

	useChannel('bot:accounts', () => setCode(null));

	const line = (role: 'broadcaster' | 'bot', title: string, hint: string, name: string | null) => (
		<div className="flex h-11 items-center justify-between gap-3">
			<div className="flex min-w-0 items-center gap-2 text-[13px]">
				<span className="font-medium">{title}</span>
				{name ? <Badge variant="success">{name}</Badge> : <span className="truncate text-xs text-subtle-foreground">{hint}</span>}
			</div>
			{name ? (
				<Button variant="ghost" size="sm" onClick={() => void run(() => call('twitch.logout', { role }))}>
					<LogOut className="size-3.5" /> Déconnecter
				</Button>
			) : (
				<Button variant={role === 'broadcaster' ? 'default' : 'outline'} size="sm" disabled={busy} onClick={() => void run(async () => setCode(await call('twitch.login', { role })))}>
					<LogIn className="size-3.5" /> Connecter
				</Button>
			)}
		</div>
	);

	return (
		<Section aria-label="Comptes Twitch">
			<div className="divide-y divide-border">
				{line('broadcaster', 'Ta chaîne', 'requis', accounts.broadcaster)}
				{line('bot', 'Compte du bot', 'facultatif : sinon le bot écrit en ton nom', accounts.bot)}
			</div>
			{accounts.bot && (
				<p className="mt-1 text-xs text-subtle-foreground">
					Pour la modération, donne-lui le rôle de modérateur : <code className="font-mono">/mod {accounts.bot}</code>
				</p>
			)}

			{accounts.broadcaster && (
				<div className="mt-2 flex items-center justify-between gap-3 border-t border-border pt-3">
					<div className="flex items-center gap-4">
						<StatusDot tone={status?.chatConnected ? 'ok' : status?.running ? 'warn' : 'off'}>Chat</StatusDot>
						<StatusDot tone={status?.eventsConnected ? 'ok' : status?.running ? 'warn' : 'off'}>Événements</StatusDot>
					</div>
					{status?.running ? (
						<Button variant="outline" disabled={busy} onClick={() => void run(() => call('bot.stop'))}>
							<Square className="size-3.5" /> Arrêter le bot
						</Button>
					) : (
						<Button disabled={busy} onClick={() => void run(() => call('bot.start'))}>
							<Play className="size-3.5" /> Démarrer le bot
						</Button>
					)}
				</div>
			)}
			{status?.lastError && (
				<div className="mt-3">
					<Notice kind="danger">{status.lastError}</Notice>
				</div>
			)}

			{code && (
				<Dialog open onOpenChange={(open) => !open && setCode(null)}>
					<DialogContent>
						<DialogHeader>
							<DialogTitle>Connexion à Twitch</DialogTitle>
							<DialogDescription>Ta page d'activation Twitch vient de s'ouvrir. Saisis ce code puis valide : la connexion se termine toute seule.</DialogDescription>
						</DialogHeader>
						<div className="flex items-center justify-center gap-3 rounded-md border border-border bg-surface py-5">
							<span data-testid="device-code" className="font-mono text-3xl font-semibold tracking-[0.2em]">
								{code.userCode}
							</span>
							<Button
								variant="ghost"
								size="icon-sm"
								aria-label="Copier le code"
								onClick={() =>
									void navigator.clipboard.writeText(code.userCode).then(() => {
										toast.success('Code copié.');
									})
								}
							>
								<Copy className="size-3.5" />
							</Button>
						</div>
						<DialogFooter className="sm:justify-between">
							<a href={code.verificationUri} target="_blank" rel="noreferrer" className="self-center font-mono text-xs text-muted-foreground underline">
								{code.verificationUri}
							</a>
							<Button variant="ghost" onClick={() => setCode(null)}>
								Fermer
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			)}
		</Section>
	);
}

// --- Chat en direct --------------------------------------------------------

interface ChatMessage {
	id: string;
	displayName: string;
	text: string;
	color?: string;
}

interface LogEntry {
	at: number;
	level: 'info' | 'warn' | 'error';
	message: string;
}

function LiveChat({ connected }: { connected: boolean }) {
	const [messages, setMessages] = useState<ChatMessage[]>([]);
	const [logs, setLogs] = useState<LogEntry[]>([]);
	const [text, setText] = useState('');
	const { run, busy } = useAction();
	const view = useRef<HTMLDivElement>(null);

	useEffect(() => {
		call('bot.recentChat')
			.then(setMessages)
			.catch(() => {});
	}, []);
	useChannel('bot:chat', (message: ChatMessage) => setMessages((current) => [...current.slice(-199), message]));
	useChannel('bot:log', (entry: LogEntry) => setLogs((current) => [...current.slice(-199), entry]));

	useEffect(() => {
		const element = view.current;
		if (element) element.scrollTop = element.scrollHeight;
	}, [messages]);

	const send = () => {
		const message = text.trim();
		if (message) void run(() => call('bot.say', { message })).then((ok) => ok && setText(''));
	};

	return (
		<div className="flex flex-col gap-3">
			<div ref={view} aria-live="polite" aria-label="Chat Twitch" className="flex h-80 flex-col gap-1 overflow-y-auto rounded-md border border-border bg-surface p-3 text-[13px]">
				{messages.length === 0 && <span className="text-subtle-foreground">{connected ? 'Le chat apparaîtra ici.' : 'Démarre le bot pour voir le chat.'}</span>}
				{messages.map((message) => (
					<div key={message.id} className="wrap-anywhere">
						<b className="mr-1.5 font-semibold" style={{ color: message.color || 'var(--twitch)' }}>
							{message.displayName}
						</b>
						{message.text}
					</div>
				))}
			</div>
			<form
				className="flex gap-2"
				onSubmit={(event) => {
					event.preventDefault();
					send();
				}}
			>
				<Input value={text} maxLength={500} placeholder="Écrire dans le chat..." aria-label="Message à envoyer" disabled={!connected} onChange={(event) => setText(event.target.value)} />
				<Button type="submit" disabled={!connected || !text.trim() || busy}>
					<Send className="size-3.5" /> Envoyer
				</Button>
			</form>
			<div>
				<div className="mb-1.5 text-xs font-medium text-muted-foreground">Journal du bot</div>
				<div aria-label="Journal du bot" className="h-28 overflow-y-auto rounded-md border border-border bg-surface p-2.5 font-mono text-xs">
					{logs.length === 0 && <span className="text-subtle-foreground">Rien à signaler.</span>}
					{logs.map((entry, index) => (
						<div key={index} className={cn('wrap-anywhere text-muted-foreground', entry.level === 'warn' && 'text-warning', entry.level === 'error' && 'text-danger')}>
							<span className="tabular text-subtle-foreground">{new Date(entry.at).toLocaleTimeString('fr-FR')}</span> {entry.message}
						</div>
					))}
				</div>
			</div>
		</div>
	);
}

// --- Commandes ---------------------------------------------------------------

interface Command {
	name: string;
	response: string;
	permission: string;
	cooldownGlobalSec: number;
	cooldownUserSec: number;
	enabled: boolean;
	count: number;
	aliases: string[];
	actions: { type: string }[];
}

function CommandDialog({ initial, onClose }: { initial: Partial<Command>; onClose: () => void }) {
	const [value, setValue] = useState({
		name: initial.name ?? '',
		response: initial.response ?? '',
		permission: initial.permission ?? 'everyone',
		cooldownGlobalSec: initial.cooldownGlobalSec ?? 5,
		cooldownUserSec: initial.cooldownUserSec ?? 0,
		aliases: (initial.aliases ?? []).join(' '),
	});
	const { run, busy } = useAction(['bot.listCommands']);
	const save = () =>
		void run(() => call('bot.setCommand', { ...value, aliases: value.aliases.split(/\s+/).filter(Boolean).map((alias) => alias.toLowerCase()) })).then((ok) => {
			if (ok) onClose();
		});

	return (
		<Dialog open onOpenChange={(open) => !open && onClose()}>
			<DialogContent className="max-w-xl">
				<DialogHeader>
					<DialogTitle>{initial.name ? `Commande ${initial.name}` : 'Nouvelle commande'}</DialogTitle>
				</DialogHeader>
				<div className="flex flex-col gap-3.5">
					<div className="grid grid-cols-2 gap-3">
						<Field label="Nom">
							<Input value={value.name} disabled={!!initial.name} placeholder="discord" onChange={(event) => setValue({ ...value, name: event.target.value })} />
						</Field>
						<Field label="Autres noms" hint="Séparés par des espaces">
							<Input value={value.aliases} onChange={(event) => setValue({ ...value, aliases: event.target.value })} />
						</Field>
					</div>
					<Field label="Réponse" hint="Variables : $(user) $(touser) $(args) $(1) $(count) $(random 1 100) $(uptime) $(game) $(title) $(viewers) $(followage)">
						<Textarea maxLength={500} value={value.response} onChange={(event) => setValue({ ...value, response: event.target.value })} />
					</Field>
					<div className="grid grid-cols-3 gap-3">
						<Field label="Permission">
							<SimpleSelect label="Permission" value={value.permission} options={PERMISSIONS} onChange={(permission) => setValue({ ...value, permission })} />
						</Field>
						<Field label="Délai global (s)">
							<Input type="number" min={0} value={value.cooldownGlobalSec} onChange={(event) => setValue({ ...value, cooldownGlobalSec: Number(event.target.value) })} />
						</Field>
						<Field label="Délai par personne (s)">
							<Input type="number" min={0} value={value.cooldownUserSec} onChange={(event) => setValue({ ...value, cooldownUserSec: Number(event.target.value) })} />
						</Field>
					</div>
				</div>
				<DialogFooter>
					<Button variant="ghost" onClick={onClose}>
						Annuler
					</Button>
					<Button disabled={!value.name.trim() || busy} onClick={save}>
						Enregistrer
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}

function Commands() {
	const { data } = useRpc<{ prefix: string; custom: Command[]; builtin: { name: string; description: string; permission: string; enabled: boolean }[] }>('bot.listCommands');
	const [editing, setEditing] = useState<Partial<Command> | null>(null);
	const { run } = useAction(['bot.listCommands']);
	if (!data) return null;

	const setBuiltin = (name: string, enabled: boolean) =>
		void run(async () => {
			const settings = await call('bot.settings');
			const disabled = new Set<string>(settings.disabledBuiltins);
			if (enabled) disabled.delete(name);
			else disabled.add(name);
			await call('bot.settings', { settings: { disabledBuiltins: [...disabled] } });
		});

	return (
		<div className="flex flex-col gap-4">
			<Section
				title="Commandes personnalisées"
				actions={
					<Button size="sm" onClick={() => setEditing({})}>
						<Plus className="size-3.5" /> Nouvelle
					</Button>
				}
			>
				{data.custom.length === 0 ? (
					<p className="text-[13px] text-subtle-foreground">Aucune commande. Tes modérateurs peuvent aussi en créer depuis le chat avec {data.prefix}addcom.</p>
				) : (
					<Table>
						<TableHeader>
							<TableRow>
								<TableHead>Commande</TableHead>
								<TableHead>Réponse</TableHead>
								<TableHead>Permission</TableHead>
								<TableHead>Utilisée</TableHead>
								<TableHead>Active</TableHead>
								<TableHead aria-label="Actions" />
							</TableRow>
						</TableHeader>
						<TableBody>
							{data.custom.map((command) => (
								<TableRow key={command.name}>
									<TableCell className="font-mono text-xs">
										{data.prefix}
										{command.name}
									</TableCell>
									<TableCell className="max-w-64 truncate" title={command.response}>
										{command.response || (command.actions.length > 0 && <span className="text-subtle-foreground">{command.actions.length} action(s) OBS</span>)}
									</TableCell>
									<TableCell className="text-muted-foreground">{permissionLabel(command.permission)}</TableCell>
									<TableCell className="tabular text-muted-foreground">{command.count}</TableCell>
									<TableCell>
										<Switch aria-label={`Activer ${command.name}`} checked={command.enabled} onCheckedChange={(enabled) => void run(() => call('bot.setCommand', { name: command.name, enabled }))} />
									</TableCell>
									<TableCell>
										<div className="flex justify-end gap-1">
											<Button variant="ghost" size="icon-sm" aria-label={`Modifier ${command.name}`} onClick={() => setEditing(command)}>
												<Pencil className="size-3.5" />
											</Button>
											<ConfirmButton variant="ghost" size="sm" aria-label={`Supprimer ${command.name}`} confirmLabel="Supprimer ?" onConfirm={() => void run(() => call('bot.removeCommand', { name: command.name }))}>
												<Trash2 className="size-3.5" />
											</ConfirmButton>
										</div>
									</TableCell>
								</TableRow>
							))}
						</TableBody>
					</Table>
				)}
			</Section>

			<Section title="Commandes intégrées">
				<Table>
					<TableBody>
						{data.builtin.map((command) => (
							<TableRow key={command.name}>
								<TableCell className="font-mono text-xs">
									{data.prefix}
									{command.name}
								</TableCell>
								<TableCell className="text-muted-foreground">{command.description}</TableCell>
								<TableCell className="text-muted-foreground">{permissionLabel(command.permission)}</TableCell>
								<TableCell className="w-10">
									<Switch aria-label={`Activer ${command.name}`} checked={command.enabled} onCheckedChange={(enabled) => setBuiltin(command.name, enabled)} />
								</TableCell>
							</TableRow>
						))}
					</TableBody>
				</Table>
			</Section>

			{editing && <CommandDialog initial={editing} onClose={() => setEditing(null)} />}
		</div>
	);
}

// --- Messages automatiques ---------------------------------------------------

function Timers() {
	const { data: timers = [] } = useRpc<{ id: string; message: string; intervalMin: number; minChatLines: number; enabled: boolean; onlyWhenLive: boolean }[]>('bot.timers', { params: { action: 'list' } });
	const [draft, setDraft] = useState({ message: '', intervalMin: 15, minChatLines: 5 });
	const { run, busy } = useAction(['bot.timers']);

	return (
		<Section title="Messages automatiques" description="Rappels envoyés dans le chat à intervalle régulier.">
			<div className="flex flex-col gap-3.5">
				{timers.length > 0 && (
					<div className="divide-y divide-border">
						{timers.map((timer) => (
							<div key={timer.id} className="flex items-center gap-3 py-2.5">
								<div className="min-w-0 flex-1">
									<div className="text-[13px] wrap-anywhere">{timer.message}</div>
									<div className="text-xs text-subtle-foreground">
										Toutes les {timer.intervalMin} min, après {timer.minChatLines} messages du chat{timer.onlyWhenLive ? ', pendant le direct' : ''}
									</div>
								</div>
								<Switch aria-label="Activer ce message" checked={timer.enabled} onCheckedChange={(enabled) => void run(() => call('bot.timers', { action: 'set', id: timer.id, enabled }))} />
								<ConfirmButton variant="ghost" size="sm" aria-label="Supprimer ce message" confirmLabel="Supprimer ?" onConfirm={() => void run(() => call('bot.timers', { action: 'remove', id: timer.id }))}>
									<Trash2 className="size-3.5" />
								</ConfirmButton>
							</div>
						))}
					</div>
				)}
				<Field label="Nouveau message">
					<Textarea maxLength={500} value={draft.message} placeholder="Rejoins le Discord : ..." onChange={(event) => setDraft({ ...draft, message: event.target.value })} />
				</Field>
				<div className="flex items-end gap-3">
					<Field label="Intervalle (min)">
						<Input type="number" min={1} value={draft.intervalMin} onChange={(event) => setDraft({ ...draft, intervalMin: Number(event.target.value) })} />
					</Field>
					<Field label="Messages du chat requis">
						<Input type="number" min={0} value={draft.minChatLines} onChange={(event) => setDraft({ ...draft, minChatLines: Number(event.target.value) })} />
					</Field>
					<Button
						disabled={!draft.message.trim() || busy}
						onClick={() =>
							void run(() => call('bot.timers', { action: 'set', ...draft })).then((ok) => {
								if (ok) setDraft({ message: '', intervalMin: 15, minChatLines: 5 });
							})
						}
					>
						<Plus className="size-3.5" /> Ajouter
					</Button>
				</div>
			</div>
		</Section>
	);
}

// --- Modération --------------------------------------------------------------

const SANCTIONS = [
	{ value: 'delete', label: 'Effacer le message' },
	{ value: 'timeout', label: 'Exclure temporairement' },
];

function ModerationRule({ title, rule, onChange, children }: { title: string; rule: any; onChange: (change: any) => void; children?: ReactNode }) {
	return (
		<div className="flex flex-col gap-3 border-t border-border pt-3">
			<div className="flex items-center justify-between gap-3">
				<ToggleRow checked={rule.enabled} onChange={(enabled) => onChange({ enabled })} label={<span className="font-medium">{title}</span>} />
				<SimpleSelect label={`Sanction : ${title}`} className="w-52" value={rule.action} options={SANCTIONS} onChange={(action) => onChange({ action })} />
			</div>
			{rule.enabled && children}
		</div>
	);
}

function Moderation() {
	const { settings, update } = useBotSettings();
	if (!settings) return null;
	const moderation = settings.moderation;
	const change = (next: any) => update({ moderation: { ...moderation, ...next } });
	const rule = (name: string) => (next: any) => change({ [name]: { ...moderation[name], ...next } });

	return (
		<Section aria-label="Modération">
			<div className="flex flex-col gap-3.5">
				<div className="flex items-center justify-between gap-3">
					<ToggleRow checked={moderation.enabled} onChange={(enabled) => change({ enabled })} label={<span className="font-medium">Modération automatique</span>} />
					<span className="text-xs text-subtle-foreground">Streamer et modérateurs ne sont jamais sanctionnés</span>
				</div>
				{moderation.enabled && (
					<>
						<div className="grid grid-cols-2 gap-2.5">
							<ToggleRow checked={moderation.exemptVip} onChange={(exemptVip) => change({ exemptVip })} label="Exempter les VIP" />
							<ToggleRow checked={moderation.exemptSubscribers} onChange={(exemptSubscribers) => change({ exemptSubscribers })} label="Exempter les abonnés" />
							<ToggleRow checked={moderation.escalate} onChange={(escalate) => change({ escalate })} label="Sanctions croissantes en cas de récidive" />
							<ToggleRow checked={moderation.warnInChat} onChange={(warnInChat) => change({ warnInChat })} label="Prévenir dans le chat" />
						</div>
						<Field label="Durée d'exclusion (s)" className="max-w-60">
							<DraftNumber min={1} value={moderation.timeoutSec} onCommit={(timeoutSec) => change({ timeoutSec })} />
						</Field>
						<ModerationRule title="Liens" rule={moderation.links} onChange={rule('links')}>
							<Field label="Domaines autorisés" hint="Séparés par des espaces. !permit pseudo autorise un lien ponctuel.">
								<DraftInput value={moderation.links.allowDomains.join(' ')} onCommit={(value) => rule('links')({ allowDomains: value.split(/\s+/).filter(Boolean) })} />
							</Field>
						</ModerationRule>
						<ModerationRule title="Mots interdits" rule={moderation.bannedWords} onChange={rule('bannedWords')}>
							<Field label="Mots" hint="Un par ligne. Sans tenir compte de la casse ni des accents. Mots entiers.">
								<DraftTextarea value={moderation.bannedWords.words.join('\n')} onCommit={(value) => rule('bannedWords')({ words: value.split('\n').map((word) => word.trim()).filter(Boolean) })} />
							</Field>
						</ModerationRule>
						<ModerationRule title="Majuscules excessives" rule={moderation.caps} onChange={rule('caps')}>
							<div className="grid grid-cols-2 gap-3">
								<Field label="À partir de (lettres)">
									<DraftNumber min={1} value={moderation.caps.minLength} onCommit={(minLength) => rule('caps')({ minLength })} />
								</Field>
								<Field label="Seuil (%)">
									<DraftNumber min={1} max={100} value={moderation.caps.percent} onCommit={(percent) => rule('caps')({ percent })} />
								</Field>
							</div>
						</ModerationRule>
						<ModerationRule title="Symboles excessifs" rule={moderation.symbols} onChange={rule('symbols')}>
							<div className="grid grid-cols-2 gap-3">
								<Field label="À partir de (caractères)">
									<DraftNumber min={1} value={moderation.symbols.minLength} onCommit={(minLength) => rule('symbols')({ minLength })} />
								</Field>
								<Field label="Seuil (%)">
									<DraftNumber min={1} max={100} value={moderation.symbols.percent} onCommit={(percent) => rule('symbols')({ percent })} />
								</Field>
							</div>
						</ModerationRule>
						<ModerationRule title="Répétitions" rule={moderation.repetition} onChange={rule('repetition')}>
							<div className="grid grid-cols-2 gap-3">
								<Field label="Répétitions tolérées">
									<DraftNumber min={2} value={moderation.repetition.maxRepeats} onCommit={(maxRepeats) => rule('repetition')({ maxRepeats })} />
								</Field>
								<Field label="Sur une durée de (s)">
									<DraftNumber min={1} value={moderation.repetition.windowSec} onCommit={(windowSec) => rule('repetition')({ windowSec })} />
								</Field>
							</div>
						</ModerationRule>
					</>
				)}
			</div>
		</Section>
	);
}

// --- IA ----------------------------------------------------------------------

function AiSettings() {
	const { settings, update } = useBotSettings();
	const { data: current } = useRpc<{ secrets: { anthropicKey: boolean } }>('settings.get');
	if (!settings) return null;
	const ai = settings.ai;
	const change = (next: any) => update({ ai: { ...ai, ...next } });

	return (
		<Section aria-label="Réponses IA">
			<div className="flex flex-col gap-3.5">
				<div className="flex items-center justify-between gap-3">
					<ToggleRow checked={ai.enabled} onChange={(enabled) => change({ enabled })} label={<span className="font-medium">Réponses IA dans le chat</span>} />
					<Sparkles className="size-4 text-subtle-foreground" strokeWidth={1.75} />
				</div>
				<p className="text-[13px] text-muted-foreground">
					Le bot répond à <code className="font-mono text-xs text-foreground">!ask</code> et aux mentions. Il n'a accès à rien d'autre qu'au texte du chat : quoi qu'un spectateur écrive, il ne peut ni toucher à OBS ni agir sur la chaîne, et ses réponses passent par les filtres (liens, mots interdits).
				</p>
				{current?.secrets.anthropicKey === false && <Notice kind="warning">Il faut une clé API Anthropic (Réglages). Les réponses du bot sont facturées à l'usage ; le plafond ci-dessous limite la dépense.</Notice>}
				{ai.enabled && (
					<>
						<Field label="Modèle" hint="Pour de courtes réponses de chat, Haiku coûte bien moins cher qu'Opus.">
							<SimpleSelect label="Modèle" value={ai.model} options={CLAUDE_MODELS} onChange={(model) => change({ model })} />
						</Field>
						<Field label="Personnalité">
							<DraftTextarea rows={4} value={ai.persona} onCommit={(persona) => change({ persona })} />
						</Field>
						<div className="grid grid-cols-3 gap-3">
							<Field label="Délai par personne (s)">
								<DraftNumber min={0} value={ai.cooldownUserSec} onCommit={(cooldownUserSec) => change({ cooldownUserSec })} />
							</Field>
							<Field label="Délai global (s)">
								<DraftNumber min={0} value={ai.cooldownGlobalSec} onCommit={(cooldownGlobalSec) => change({ cooldownGlobalSec })} />
							</Field>
							<Field label="Plafond par heure">
								<DraftNumber min={1} value={ai.maxPerHour} onCommit={(maxPerHour) => change({ maxPerHour })} />
							</Field>
							<Field label="Permission">
								<SimpleSelect label="Permission" value={ai.permission} options={PERMISSIONS} onChange={(permission) => change({ permission })} />
							</Field>
							<Field label="Messages de contexte">
								<DraftNumber min={0} max={50} value={ai.contextMessages} onCommit={(contextMessages) => change({ contextMessages })} />
							</Field>
						</div>
						<ToggleRow checked={ai.respondToMentions} onChange={(respondToMentions) => change({ respondToMentions })} label="Répondre quand on mentionne le bot" />
					</>
				)}
			</div>
		</Section>
	);
}

// --- Page ----------------------------------------------------------------------

export function BotPage() {
	const { data: accounts, refetch } = useRpc<Accounts>('twitch.accounts');
	const { data: status } = useBotStatus();
	useChannel('bot:accounts', () => void refetch());

	return (
		<div className="h-full overflow-y-auto px-7 pt-11 pb-8">
			<div className="mx-auto max-w-4xl">
				<PageHeader icon={BotIcon} title="Bot Twitch" description="Chat, commandes, messages automatiques, modération et réponses IA." />

				<div className="flex flex-col gap-4">
					{accounts && !accounts.clientIdSet ? <ClientIdSetup /> : accounts && <AccountsCard accounts={accounts} status={status} />}

					<Tabs defaultValue="chat">
						<TabsList>
							<TabsTrigger value="chat">Chat</TabsTrigger>
							<TabsTrigger value="commands">Commandes</TabsTrigger>
							<TabsTrigger value="timers">Messages auto</TabsTrigger>
							<TabsTrigger value="moderation">Modération</TabsTrigger>
							<TabsTrigger value="ai">IA</TabsTrigger>
						</TabsList>
						<TabsContent value="chat" forceMount className="data-[state=inactive]:hidden">
							<LiveChat connected={!!status?.chatConnected} />
						</TabsContent>
						<TabsContent value="commands">
							<Commands />
						</TabsContent>
						<TabsContent value="timers">
							<Timers />
						</TabsContent>
						<TabsContent value="moderation">
							<Moderation />
						</TabsContent>
						<TabsContent value="ai">
							<AiSettings />
						</TabsContent>
					</Tabs>
				</div>
			</div>
		</div>
	);
}
