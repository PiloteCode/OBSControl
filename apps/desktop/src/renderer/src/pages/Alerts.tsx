import { Bell, FileCode2, ImagePlay, Keyboard, LayoutTemplate, Music, Pencil, Play, Plus, RefreshCw, Save, Scissors, Square, Star, Trash2, UserPlus, Users, X, Zap } from 'lucide-react';
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ConfirmButton, CopyButton, DraftInput, EmptyState, Field, FieldGroup, Notice, PageHeader, PERMISSIONS, ScenePicker, Section, SimpleSelect, StatusDot, ToggleRow } from '@/components/common';
import { Avatar, AvatarFallback, AvatarImage, initials } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Textarea } from '@/components/ui/textarea';
import { call, useAction, useBotSettings, useBotStatus, useRpc, type BotStatus, type PresentStar } from '@/lib/rpc';
import { useSoundPreview, type SoundPreview } from '@/lib/sound-preview';
import { useMusicPicker } from '@/components/audio-trim-dialog';
import { cn } from '@/lib/utils';

interface TwitchUser {
	id: string;
	login: string;
	displayName: string;
	avatarUrl: string;
}

type Trigger = { type: 'viewer_joined'; logins: string[]; onlyWhenLive: boolean; cooldownMin: number } | { type: 'chat_keyword'; keywords: string[]; permission: string; cooldownSec: number };

interface PersonalSound {
	path: string;
	volume?: number;
}

interface AlertRule {
	id: string;
	name: string;
	enabled: boolean;
	trigger: Trigger;
	label: string;
	message: string;
	chatMessage: string;
	mediaPath: string;
	durationSec: number;
	soundPath?: string;
	soundVolume?: number;
	personalSounds?: Record<string, PersonalSound>;
	soundMaxSec?: number;
}

const COOLDOWNS = [
	{ value: '30', label: '30 minutes' },
	{ value: '60', label: '1 heure' },
	{ value: '180', label: '3 heures' },
	{ value: '360', label: '6 heures' },
	{ value: '720', label: '12 heures' },
	{ value: '1440', label: '24 heures' },
];

const NEW_STAR_RULE: Omit<AlertRule, 'id'> = {
	name: 'Stars',
	enabled: true,
	trigger: { type: 'viewer_joined', logins: [], onlyWhenLive: true, cooldownMin: 180 },
	label: 'Une star est là',
	message: '$(user) regarde le stream !',
	chatMessage: '',
	mediaPath: '',
	durationSec: 6,
};

const NEW_KEYWORD_RULE: Omit<AlertRule, 'id'> = {
	name: 'Mot-clé',
	enabled: true,
	trigger: { type: 'chat_keyword', keywords: [], permission: 'everyone', cooldownSec: 30 },
	label: '',
	message: '$(user) a dit le mot magique',
	chatMessage: '',
	mediaPath: '',
	durationSec: 6,
};

/** Accepte « @Pseudo » ou un lien vers la chaîne, comme le processus principal. */
function normalizeLogin(value: string): string {
	return value
		.trim()
		.toLowerCase()
		.replace(/^https?:\/\/(www\.)?twitch\.tv\//, '')
		.replace(/^@/, '')
		.replace(/[/?#].*$/, '');
}

function fileName(path: string): string {
	return (path.split(/[\\/]/).pop() ?? path).replace(/-[0-9a-f]{8}(\.\w+)$/i, '$1');
}

/** Profils Twitch d'une liste de pseudos. Sans chaîne connectée, on garde les pseudos seuls. */
function useTwitchUsers(logins: string[]) {
	const { data: accounts } = useRpc<{ broadcaster: string | null }>('twitch.accounts');
	const { data, isSuccess } = useRpc<TwitchUser[]>('twitch.lookupUsers', { params: { logins }, enabled: !!accounts?.broadcaster && logins.length > 0 });
	const users = useMemo(() => new Map((data ?? []).map((user) => [user.login, user])), [data]);
	return { users, checked: isSuccess };
}

function StarAvatar({ name, url, className }: { name: string; url?: string; className?: string }) {
	return (
		<Avatar className={cn('size-6 rounded-full', className)}>
			{url && <AvatarImage src={url} alt="" />}
			<AvatarFallback className="rounded-full text-[9px]">{initials(name)}</AvatarFallback>
		</Avatar>
	);
}

/** Page d'overlay réduite pour tenir dans l'interface. Sa page reste transparente, sur un damier. */
function OverlayFrame({ src, stageWidth, stageHeight, title }: { src: string; stageWidth: number; stageHeight: number; title: string }) {
	const box = useRef<HTMLDivElement>(null);
	const [scale, setScale] = useState(0);

	useEffect(() => {
		const element = box.current;
		if (!element) return;
		const observer = new ResizeObserver(() => setScale(Math.min(element.clientWidth / stageWidth, 1)));
		observer.observe(element);
		return () => observer.disconnect();
	}, [stageWidth]);

	return (
		<div ref={box} className="transparency-grid relative w-full overflow-hidden rounded-md border border-border" style={{ aspectRatio: `${stageWidth} / ${stageHeight}`, maxHeight: scale === 1 ? stageHeight : undefined, maxWidth: stageWidth }}>
			{scale > 0 && (
				// Le schéma de couleurs de l'iframe doit correspondre à celui de sa page : sinon Chromium peint un fond opaque.
				<iframe
					title={title}
					src={src}
					sandbox="allow-scripts allow-same-origin"
					className="absolute top-0 left-0 origin-top-left border-0"
					style={{ width: stageWidth, height: stageHeight, transform: `scale(${scale})`, colorScheme: 'light', background: 'transparent' }}
				/>
			)}
		</div>
	);
}

// --- Star tracker ------------------------------------------------------------

function ListenButton({ path, volume, label, preview }: { path: string; volume?: number; label: string; preview: SoundPreview }) {
	const active = preview.playing === path;
	return (
		<Button
			variant="ghost"
			size="icon-sm"
			aria-pressed={active}
			aria-label={active ? `Arrêter l'écoute : ${label}` : `Écouter : ${label}`}
			onClick={(event) => {
				event.preventDefault();
				void preview.toggle(path, volume);
			}}
		>
			{active ? <Square className="size-3" /> : <Play className="size-3" />}
		</Button>
	);
}

function PeopleEditor({
	logins,
	sounds,
	hasListSound,
	preview,
	onLogins,
	onSounds,
	onChoose,
	onRecut,
}: {
	logins: string[];
	sounds: Record<string, PersonalSound>;
	hasListSound: boolean;
	preview: SoundPreview;
	onLogins: (logins: string[]) => void;
	onSounds: (sounds: Record<string, PersonalSound>) => void;
	onChoose: (login: string, name: string) => void;
	onRecut: (login: string, name: string) => void;
}) {
	const [text, setText] = useState('');
	const { users, checked } = useTwitchUsers(logins);

	const add = () => {
		const added = text.split(/[\s,;]+/).map(normalizeLogin).filter(Boolean);
		if (added.length === 0) return;
		onLogins([...new Set([...logins, ...added])]);
		setText('');
	};

	const without = (login: string) => {
		const { [login]: _removed, ...rest } = sounds;
		return rest;
	};

	return (
		<div className="flex flex-col gap-2">
			<div className="flex gap-2">
				<Input
					value={text}
					aria-label="Ajouter des personnes"
					placeholder="Pseudos Twitch ou liens, séparés par des espaces"
					onChange={(event) => setText(event.target.value)}
					onKeyDown={(event) => {
						if (event.key === 'Enter') {
							event.preventDefault();
							add();
						}
					}}
				/>
				<Button
					variant="outline"
					disabled={!text.trim()}
					onClick={(event) => {
						event.preventDefault();
						add();
					}}
				>
					<UserPlus className="size-3.5" /> Ajouter
				</Button>
			</div>
			{logins.length > 0 && (
				<div className="max-h-52 divide-y divide-border overflow-y-auto rounded-md border border-border bg-surface" data-testid="people">
					{logins.map((login) => {
						const user = users.get(login);
						const name = user?.displayName ?? login;
						const unknown = checked && !user;
						const sound = sounds[login];
						return (
							<div key={login} data-login={login} title={unknown ? 'Introuvable sur Twitch : vérifie le pseudo' : undefined} className="flex h-10 items-center gap-2 pr-1 pl-2.5">
								<StarAvatar name={name} url={user?.avatarUrl} className="size-5" />
								<span data-star-name className={cn('w-32 shrink-0 truncate text-[13px]', unknown && 'text-warning')}>
									{name}
								</span>
								{sound ? (
									<>
										<span className="flex min-w-0 flex-1 items-center gap-1.5 text-xs text-muted-foreground" title={sound.path}>
											<Music className="size-3 shrink-0" />
											<span className="truncate font-mono">{fileName(sound.path)}</span>
										</span>
										<ListenButton path={sound.path} volume={sound.volume} label={name} preview={preview} />
										<Slider
											className="w-16 shrink-0"
											min={0}
											max={100}
											step={5}
											value={[sound.volume ?? 100]}
											aria-label={`Volume de la musique de ${name}`}
											onValueChange={([volume = 100]) => {
												onSounds({ ...sounds, [login]: { ...sound, volume } });
												preview.setVolume(sound.path, volume);
											}}
										/>
										<Button
											variant="ghost"
											size="icon-sm"
											aria-label={`Recouper la musique de ${name}`}
											title="Choisir un autre passage"
											onClick={(event) => {
												event.preventDefault();
												onRecut(login, name);
											}}
										>
											<Scissors className="size-3" />
										</Button>
										<Button
											variant="ghost"
											size="icon-sm"
											aria-label={`Retirer la musique de ${name}`}
											onClick={(event) => {
												event.preventDefault();
												onSounds(without(login));
											}}
										>
											<X className="size-3" />
										</Button>
									</>
								) : (
									<>
										<span className="min-w-0 flex-1 truncate text-xs text-subtle-foreground">{hasListSound ? 'Musique de la liste' : 'Pas de musique'}</span>
										<Button
											variant="ghost"
											size="sm"
											aria-label={`Choisir la musique de ${name}`}
											onClick={(event) => {
												event.preventDefault();
												onChoose(login, name);
											}}
										>
											<Music className="size-3" /> Sa musique
										</Button>
									</>
								)}
								<Button
									variant="ghost"
									size="icon-sm"
									aria-label={`Retirer ${login}`}
									onClick={(event) => {
										event.preventDefault();
										onLogins(logins.filter((entry) => entry !== login));
										onSounds(without(login));
									}}
								>
									<Trash2 className="size-3" />
								</Button>
							</div>
						);
					})}
				</div>
			)}
		</div>
	);
}

function SoundField({
	label,
	hint,
	value,
	volume,
	preview,
	onChoose,
	onRecut,
	onClear,
	onVolume,
}: {
	label: string;
	hint: string;
	value: string;
	volume: number;
	preview: SoundPreview;
	onChoose: () => void;
	onRecut: () => void;
	onClear: () => void;
	onVolume: (volume: number) => void;
}) {
	return (
		<FieldGroup label={label} hint={hint}>
			<div className="flex items-center gap-2">
				<Button
					variant="outline"
					onClick={(event) => {
						event.preventDefault();
						onChoose();
					}}
				>
					<Music className="size-3.5" /> {value ? 'Changer' : 'Choisir une musique'}
				</Button>
				{value && (
					<>
						<span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground" title={value}>
							{fileName(value)}
						</span>
						<ListenButton path={value} volume={volume} label={label} preview={preview} />
						<Slider
							className="w-20 shrink-0"
							min={0}
							max={100}
							step={5}
							value={[volume]}
							aria-label={`Volume : ${label}`}
							onValueChange={([next = 100]) => {
								onVolume(next);
								preview.setVolume(value, next);
							}}
						/>
						<Button
							variant="ghost"
							size="icon-sm"
							aria-label={`Recouper : ${label}`}
							title="Choisir un autre passage"
							onClick={(event) => {
								event.preventDefault();
								onRecut();
							}}
						>
							<Scissors className="size-3" />
						</Button>
						<Button
							variant="ghost"
							onClick={(event) => {
								event.preventDefault();
								onClear();
							}}
						>
							Retirer
						</Button>
					</>
				)}
			</div>
		</FieldGroup>
	);
}

function MediaField({ value, onChange, label }: { value: string; onChange: (path: string) => void; label: string }) {
	const { run } = useAction();
	return (
		<FieldGroup label={label} hint="Vidéo (webm transparent conseillé, mp4, mov) ou image. Sans média, seule la carte s'affiche. Une vidéo garde son son, sauf si l'alerte a une musique.">
			<div className="flex items-center gap-2">
				<Button
					variant="outline"
					onClick={(event) => {
						event.preventDefault();
						void run(async () => {
							const path = await call('bot.pickAlertMedia');
							if (path) onChange(path);
						});
					}}
				>
					<ImagePlay className="size-3.5" /> {value ? 'Changer' : 'Choisir un fichier'}
				</Button>
				{value && (
					<>
						<span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground" title={value}>
							{fileName(value)}
						</span>
						<Button
							variant="ghost"
							onClick={(event) => {
								event.preventDefault();
								onChange('');
							}}
						>
							Retirer
						</Button>
					</>
				)}
			</div>
		</FieldGroup>
	);
}

function RuleDialog({ initial, onClose }: { initial: Partial<AlertRule> & Omit<AlertRule, 'id'>; onClose: () => void }) {
	const [rule, setRule] = useState(initial);
	const [keywords, setKeywords] = useState(initial.trigger.type === 'chat_keyword' ? initial.trigger.keywords.join('\n') : '');
	const { run, busy } = useAction(['bot.alertRules', 'bot.status']);
	const preview = useSoundPreview();
	const music = useMusicPicker();
	const { trigger } = rule;
	const personalSounds = rule.personalSounds ?? {};
	const listLabel = trigger.type === 'viewer_joined' ? 'Musique de la liste' : 'Musique';
	const setPersonalPath = (login: string) => (path: string) =>
		setRule((current) => ({ ...current, personalSounds: { ...current.personalSounds, [login]: { volume: 100, ...current.personalSounds?.[login], path } } }));
	const set = (change: Partial<AlertRule>) => setRule((current) => ({ ...current, ...change }));
	const setTrigger = (change: Partial<Trigger>) => setRule((current) => ({ ...current, trigger: { ...current.trigger, ...change } as Trigger }));

	const cooldowns = trigger.type === 'viewer_joined' && !COOLDOWNS.some((option) => option.value === String(trigger.cooldownMin)) ? [...COOLDOWNS, { value: String(trigger.cooldownMin), label: `${trigger.cooldownMin} minutes` }] : COOLDOWNS;
	const missingTarget = trigger.type === 'viewer_joined' ? trigger.logins.length === 0 : keywords.trim() === '';

	const save = () => {
		const final: Partial<AlertRule> = trigger.type === 'chat_keyword' ? { ...rule, trigger: { ...trigger, keywords: keywords.split('\n').map((word) => word.trim()).filter(Boolean) } } : rule;
		void run(() => call('bot.alertRules', { action: 'set', rule: final }), 'Règle enregistrée.').then((ok) => {
			if (ok) onClose();
		});
	};

	return (
		<Dialog open onOpenChange={(open) => !open && onClose()}>
			<DialogContent className="max-w-2xl">
				{music.dialog}
				<DialogHeader>
					<DialogTitle>{initial.id ? `Modifier ${initial.name}` : trigger.type === 'viewer_joined' ? 'Nouvelle liste' : 'Nouvelle alerte par mot-clé'}</DialogTitle>
					<DialogDescription>{trigger.type === 'viewer_joined' ? "L'alerte part quand une personne de la liste arrive sur le stream." : "L'alerte part quand un message du chat contient un de ces mots."}</DialogDescription>
				</DialogHeader>

				<div className="flex flex-col gap-3.5">
					<Field label="Nom de la règle">
						<Input value={rule.name} maxLength={80} onChange={(event) => set({ name: event.target.value })} />
					</Field>

					{trigger.type === 'viewer_joined' ? (
						<>
							<div className="flex flex-col gap-1.5">
								<span className="text-xs font-medium text-muted-foreground">Personnes surveillées</span>
								<PeopleEditor
									logins={trigger.logins}
									sounds={personalSounds}
									hasListSound={!!rule.soundPath}
									preview={preview}
									onLogins={(logins) => setTrigger({ logins })}
									onSounds={(next) => set({ personalSounds: next })}
									onChoose={(login, name) => music.choose(name, setPersonalPath(login))}
									onRecut={(login, name) => personalSounds[login] && music.recut(personalSounds[login].path, name, setPersonalPath(login))}
								/>
							</div>
							<div className="grid grid-cols-2 items-end gap-3">
								<Field label="Nouvelle alerte pour la même personne après">
									<SimpleSelect label="Délai" value={String(trigger.cooldownMin)} options={cooldowns} onChange={(value) => setTrigger({ cooldownMin: Number(value) })} />
								</Field>
								<div className="pb-1.5">
									<ToggleRow checked={trigger.onlyWhenLive} onChange={(onlyWhenLive) => setTrigger({ onlyWhenLive })} label="Seulement pendant le direct" />
								</div>
							</div>
						</>
					) : (
						<>
							<Field label="Mots-clés" hint="Un par ligne. Sans tenir compte de la casse ni des accents.">
								<Textarea rows={3} value={keywords} onChange={(event) => setKeywords(event.target.value)} />
							</Field>
							<div className="grid grid-cols-2 gap-3">
								<Field label="Qui peut la déclencher">
									<SimpleSelect label="Permission" value={trigger.permission} options={PERMISSIONS} onChange={(permission) => setTrigger({ permission })} />
								</Field>
								<Field label="Délai entre deux alertes (s)">
									<Input type="number" min={0} value={trigger.cooldownSec} onChange={(event) => setTrigger({ cooldownSec: Number(event.target.value) })} />
								</Field>
							</div>
						</>
					)}

					<div className="flex flex-col gap-3.5 border-t border-border pt-3.5">
						<div className="grid grid-cols-[minmax(0,1fr)_120px] gap-3">
							<Field label="Titre de l'alerte">
								<Input value={rule.label} maxLength={60} placeholder="Une star est là" onChange={(event) => set({ label: event.target.value })} />
							</Field>
							<Field label="Durée (s)">
								<Input type="number" min={1} max={120} value={rule.durationSec} onChange={(event) => set({ durationSec: Number(event.target.value) })} />
							</Field>
						</div>
						<Field label="Message sous le pseudo" hint="Variables : $(user) $(login) $(channel)">
							<Input value={rule.message} maxLength={200} onChange={(event) => set({ message: event.target.value })} />
						</Field>
						<Field label="Message dans le chat" hint="Facultatif. Mêmes variables. Laisse vide pour rester discret.">
							<Input value={rule.chatMessage} maxLength={500} onChange={(event) => set({ chatMessage: event.target.value })} />
						</Field>
						<MediaField label="Média" value={rule.mediaPath} onChange={(mediaPath) => set({ mediaPath })} />
						<SoundField
							label={listLabel}
							hint={trigger.type === 'viewer_joined' ? "Pour les personnes qui n'ont pas de musique à elles. Facultatif." : 'Jouée à chaque alerte. Facultatif.'}
							value={rule.soundPath ?? ''}
							volume={rule.soundVolume ?? 100}
							preview={preview}
							onChoose={() => music.choose(listLabel, (soundPath) => set({ soundPath }))}
							onRecut={() => rule.soundPath && music.recut(rule.soundPath, listLabel, (soundPath) => set({ soundPath }))}
							onClear={() => set({ soundPath: '' })}
							onVolume={(soundVolume) => set({ soundVolume })}
						/>
					</div>
				</div>

				<DialogFooter>
					<Button variant="ghost" onClick={onClose}>
						Annuler
					</Button>
					<Button disabled={busy || !rule.name.trim() || missingTarget || !(rule.durationSec > 0)} onClick={save}>
						Enregistrer
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}

function RuleCard({ rule, present, onEdit }: { rule: AlertRule; present: PresentStar[]; onEdit: () => void }) {
	const { run, busy } = useAction(['bot.alertRules', 'bot.status']);
	const logins = rule.trigger.type === 'viewer_joined' ? rule.trigger.logins : [];
	const { users } = useTwitchUsers(logins);
	const here = present.filter((star) => logins.includes(star.login)).length;
	const musics = Object.keys(rule.personalSounds ?? {}).length + (rule.soundPath ? 1 : 0);

	const summary =
		rule.trigger.type === 'viewer_joined'
			? `${rule.trigger.logins.length} personne${rule.trigger.logins.length > 1 ? 's' : ''}, ${COOLDOWNS.find((option) => option.value === String((rule.trigger as { cooldownMin: number }).cooldownMin))?.label ?? `${rule.trigger.cooldownMin} minutes`} entre deux alertes${rule.trigger.onlyWhenLive ? ', pendant le direct' : ''}`
			: `${rule.trigger.keywords.join(', ')}`;

	return (
		<Section aria-label={`Règle ${rule.name}`}>
			<div className="flex items-start gap-3">
				<span className="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-md border border-border bg-surface">{rule.trigger.type === 'viewer_joined' ? <Star className="size-4" strokeWidth={1.75} /> : <Keyboard className="size-4" strokeWidth={1.75} />}</span>
				<div className="min-w-0 flex-1">
					<div className="flex items-center gap-2">
						<span className="truncate text-[13px] font-medium">{rule.name}</span>
						{here > 0 && <Badge variant="success">{here} sur le stream</Badge>}
						{rule.mediaPath && (
							<Badge variant="outline">
								<ImagePlay /> Média
							</Badge>
						)}
						{musics > 0 && (
							<Badge variant="outline">
								<Music /> {musics} musique{musics > 1 ? 's' : ''}
							</Badge>
						)}
					</div>
					<p className="mt-0.5 truncate text-xs text-muted-foreground" title={summary}>
						{summary}
					</p>
				</div>
				<Switch aria-label={`Activer ${rule.name}`} checked={rule.enabled} onCheckedChange={(enabled) => void run(() => call('bot.alertRules', { action: 'set', rule: { id: rule.id, enabled } }))} />
			</div>

			{logins.length > 0 && (
				<div className="mt-3 flex items-center gap-1.5">
					{logins.slice(0, 12).map((login) => {
						const user = users.get(login);
						const name = user?.displayName ?? login;
						return (
							<button
								key={login}
								type="button"
								disabled={busy}
								title={`Tester l'alerte de ${name}`}
								aria-label={`Tester l'alerte de ${name}`}
								onClick={() => void run(() => call('bot.alertRules', { action: 'test', id: rule.id, login }))}
								className="relative rounded-full outline-none transition-transform hover:-translate-y-0.5 focus-visible:ring-2 focus-visible:ring-ring"
							>
								<StarAvatar name={name} url={user?.avatarUrl} />
								{rule.personalSounds?.[login] && (
									<span className="absolute -right-0.5 -bottom-0.5 flex size-3 items-center justify-center rounded-full bg-foreground text-background">
										<Music className="size-2" strokeWidth={3} />
									</span>
								)}
							</button>
						);
					})}
					{logins.length > 12 && <span className="ml-1 text-xs text-subtle-foreground">et {logins.length - 12} de plus</span>}
				</div>
			)}

			<div className="mt-3 flex items-center justify-end gap-1.5 border-t border-border pt-3">
				<ConfirmButton variant="ghost" size="sm" aria-label={`Supprimer ${rule.name}`} confirmLabel="Supprimer ?" onConfirm={() => void run(() => call('bot.alertRules', { action: 'remove', id: rule.id }))}>
					<Trash2 className="size-3.5" />
				</ConfirmButton>
				<Button variant="ghost" size="sm" onClick={onEdit}>
					<Pencil className="size-3.5" /> Modifier
				</Button>
				<Button variant="outline" size="sm" disabled={busy} onClick={() => void run(() => call('bot.alertRules', { action: 'test', id: rule.id }))}>
					<Play className="size-3" /> Tester
				</Button>
			</div>
		</Section>
	);
}

function PresenceNotice({ status, onNavigate }: { status?: BotStatus; onNavigate: (page: string) => void }) {
	const link = (text: string) => (
		<button type="button" className="underline" onClick={() => onNavigate('bot')}>
			{text}
		</button>
	);
	if (!status) return null;
	if (!status.running) return <Notice kind="warning">Le bot est arrêté : personne n'est surveillé. {link('Démarrer le bot')}</Notice>;
	if (status.presence.missingScope) return <Notice kind="warning">Ta chaîne a été connectée avant l'ajout du Star tracker : seuls les messages dans le chat sont détectés. Pour voir aussi les spectateurs silencieux, {link('reconnecte ta chaîne')}.</Notice>;
	if (status.presence.error) return <Notice kind="danger">{status.presence.error}</Notice>;
	return (
		<StatusDot tone="ok">
			Surveillance active
			{status.presence.lastPollAt ? `, dernier relevé à ${new Date(status.presence.lastPollAt).toLocaleTimeString('fr-FR')}` : ''}
		</StatusDot>
	);
}

function StarTracker({ alertsUrl, onNavigate }: { alertsUrl?: string; onNavigate: (page: string) => void }) {
	const { data: rules } = useRpc<AlertRule[]>('bot.alertRules');
	const { data: status } = useBotStatus(5000);
	const [editing, setEditing] = useState<(Partial<AlertRule> & Omit<AlertRule, 'id'>) | null>(null);
	const present = status?.presence.present ?? [];

	return (
		<div className="grid grid-cols-[minmax(0,1fr)_340px] items-start gap-4">
			<div className="flex flex-col gap-3">
				<div className="flex items-center justify-between gap-3">
					<div className="min-w-0">
						<PresenceNotice status={status} onNavigate={onNavigate} />
					</div>
					<div className="flex shrink-0 gap-2">
						<Button variant="outline" onClick={() => setEditing(structuredClone(NEW_KEYWORD_RULE))}>
							<Keyboard className="size-3.5" /> Mot-clé
						</Button>
						<Button onClick={() => setEditing(structuredClone(NEW_STAR_RULE))}>
							<Plus className="size-3.5" /> Nouvelle liste
						</Button>
					</div>
				</div>

				{rules?.length === 0 && (
					<EmptyState
						icon={Star}
						title="Aucune liste pour l'instant"
						description="Crée une liste de personnes à repérer : quand l'une d'elles arrive sur ton stream, l'alerte s'affiche comme pour un follow."
						action={<Button onClick={() => setEditing(structuredClone(NEW_STAR_RULE))}>Créer ma liste de stars</Button>}
					/>
				)}
				{rules?.map((rule) => <RuleCard key={rule.id} rule={rule} present={present} onEdit={() => setEditing(rule)} />)}
			</div>

			<div className="flex flex-col gap-4">
				<Section title="Aperçu" description="Tester, ou cliquer sur un avatar, affiche l'alerte ici et dans OBS sans rien écrire dans le chat. Le son ne part que dans OBS.">
					{alertsUrl && <OverlayFrame src={`${alertsUrl}?apercu=1`} stageWidth={800} stageHeight={450} title="Aperçu des alertes" />}
				</Section>

				<Section title="Sur le stream en ce moment" aria-label="Présents">
					{present.length === 0 ? (
						<p className="text-[13px] text-subtle-foreground">Personne de tes listes pour l'instant.</p>
					) : (
						<div className="flex flex-col gap-2" data-testid="present">
							{present.map((star) => (
								<div key={star.login} className="flex items-center gap-2.5">
									<StarAvatar name={star.displayName} url={star.avatarUrl} />
									<span className="truncate text-[13px]">{star.displayName}</span>
								</div>
							))}
						</div>
					)}
				</Section>

				<p className="px-1 text-xs text-subtle-foreground">
					Twitch ne voit que les spectateurs connectés à leur compte, avec le chat ouvert, et la liste a quelques minutes de retard. Un message dans le chat déclenche l'alerte tout de suite. L'application doit rester ouverte.
				</p>
			</div>

			{editing && <RuleDialog initial={editing} onClose={() => setEditing(null)} />}
		</div>
	);
}

// --- Événements et overlays ---------------------------------------------------

const EVENT_LABELS: Record<string, string> = {
	follow: 'Follow',
	subscribe: 'Abonnement',
	resub: 'Réabonnement',
	gift: 'Abonnements offerts',
	cheer: 'Bits',
	raid: 'Raid',
};

function OverlayRow({ title, url, onAdd }: { title: string; url?: string; onAdd: (scene: string) => void }) {
	return (
		<div className="flex items-center gap-3 py-2.5">
			<div className="min-w-0 flex-1">
				<div className="text-[13px] font-medium">{title}</div>
				<div className="truncate font-mono text-xs text-subtle-foreground">{url}</div>
			</div>
			{url && <CopyButton value={url} label={`Copier l'adresse : ${title}`} />}
			<ScenePicker label={`Ajouter ${title} à une scène`} onPick={onAdd} />
		</div>
	);
}

function EventsTab() {
	const { settings, update } = useBotSettings();
	const { data: urls } = useRpc<{ alerts: string; chat: string }>('overlay.urls');
	const { run } = useAction();
	const preview = useSoundPreview();
	const music = useMusicPicker();
	if (!settings) return null;

	const setEvent = (type: string, change: any) => update({ events: { ...settings.events, [type]: { ...settings.events[type], ...change } } });
	const setAlert = (type: string, change: { mediaPath?: string; soundPath?: string }) => {
		const alerts = { ...settings.alerts };
		const next = { mediaPath: '', durationSec: 6, ...alerts[type], ...change };
		if (next.mediaPath || next.soundPath) alerts[type] = next;
		else delete alerts[type];
		update({ alerts });
	};
	const added = (scene: string) => (result: { audio: string | null } | undefined) => {
		if (result?.audio === 'obs') return `Ajouté à ${scene}. Le son part dans le stream et dans ton casque.`;
		if (result?.audio === 'desktop') return `Ajouté à ${scene}. Le son passe par ta capture de l'audio du bureau.`;
		return `Ajouté à ${scene}.`;
	};

	return (
		<div className="flex flex-col gap-4">
			<Section title="Overlays pour OBS" description="Ajoute-les comme sources navigateur : les alertes et le chat s'affichent ensuite à l'écran. L'application doit rester ouverte.">
				<div className="divide-y divide-border">
					<OverlayRow title="Alertes" url={urls?.alerts} onAdd={(scene) => void run(() => call('overlay.add', { scene, kind: 'alerts' }), added(scene))} />
					<OverlayRow title="Chat" url={urls?.chat} onAdd={(scene) => void run(() => call('overlay.add', { scene, kind: 'chat' }), added(scene))} />
				</div>
			</Section>

			{music.dialog}
			<Section title="Réactions aux événements">
				<div className="flex flex-col gap-3">
					<ToggleRow checked={settings.autoShoutoutOnRaid} onChange={(autoShoutoutOnRaid) => update({ autoShoutoutOnRaid })} label="Dédicace automatique lors d'un raid" />
					{Object.keys(EVENT_LABELS).map((type) => {
						const media = settings.alerts[type];
						return (
							<div key={type} role="group" aria-label={EVENT_LABELS[type]} className="flex flex-col gap-2 border-t border-border pt-3">
								<div className="flex items-center justify-between gap-3">
									<ToggleRow checked={settings.events[type].enabled} onChange={(enabled) => setEvent(type, { enabled })} label={<span className="font-medium">{EVENT_LABELS[type]}</span>} />
									<div className="flex items-center gap-1.5">
										{media?.mediaPath && (
											<>
												<span className="max-w-28 truncate font-mono text-xs text-muted-foreground" title={media.mediaPath}>
													{fileName(media.mediaPath)}
												</span>
												<Button variant="ghost" size="icon-sm" aria-label={`Retirer le média : ${EVENT_LABELS[type]}`} onClick={() => setAlert(type, { mediaPath: '' })}>
													<X className="size-3" />
												</Button>
											</>
										)}
										<Button
											variant="outline"
											size="sm"
											onClick={() =>
												void run(async () => {
													const path = await call('bot.pickAlertMedia');
													if (path) setAlert(type, { mediaPath: path });
												})
											}
										>
											<ImagePlay className="size-3.5" /> {media?.mediaPath ? 'Changer' : 'Média'}
										</Button>
										{media?.soundPath && (
											<>
												<span className="max-w-28 truncate font-mono text-xs text-muted-foreground" title={media.soundPath}>
													{fileName(media.soundPath)}
												</span>
												<ListenButton path={media.soundPath} label={EVENT_LABELS[type] ?? type} preview={preview} />
												<Button variant="ghost" size="icon-sm" aria-label={`Retirer la musique : ${EVENT_LABELS[type]}`} onClick={() => setAlert(type, { soundPath: '' })}>
													<X className="size-3" />
												</Button>
											</>
										)}
										<Button
											variant="outline"
											size="sm"
											onClick={() => music.choose(EVENT_LABELS[type] ?? type, (soundPath) => setAlert(type, { soundPath }))}
										>
											<Music className="size-3.5" /> {media?.soundPath ? 'Changer' : 'Musique'}
										</Button>
										<Button variant="outline" size="sm" onClick={() => void run(() => call('bot.testAlert', { type, user: 'Spectateur', amount: type === 'raid' ? 42 : type === 'cheer' ? 100 : 3 }))}>
											<Play className="size-3" /> Tester
										</Button>
									</div>
								</div>
								<DraftInput value={settings.events[type].message} aria-label={`Message : ${EVENT_LABELS[type]}`} disabled={!settings.events[type].enabled} onCommit={(message) => setEvent(type, { message })} />
							</div>
						);
					})}
				</div>
			</Section>
		</div>
	);
}

// --- Widgets -------------------------------------------------------------------

interface Widget {
	id: string;
	name: string;
	html: string;
	css: string;
	js: string;
	width: number;
	height: number;
	url: string;
}

interface WidgetTemplate extends Omit<Widget, 'url'> {
	description: string;
}

function TemplateGrid({ onCreated }: { onCreated: (id: string) => void }) {
	const { data: templates } = useRpc<WidgetTemplate[]>('bot.widgets', { params: { action: 'templates' } });
	const { run, busy } = useAction(['bot.widgets']);

	const create = ({ id: _id, description: _description, ...template }: WidgetTemplate) =>
		void run(async () => {
			const saved = await call('bot.widgets', { action: 'set', widget: template });
			onCreated(saved.id);
		});

	return (
		<div className="grid grid-cols-2 gap-3">
			{templates?.map((template) => (
				<button key={template.id} type="button" disabled={busy} onClick={() => create(template)} className="flex flex-col gap-1 rounded-lg border border-border bg-card p-4 text-left outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring">
					<span className="text-[13px] font-medium">{template.name}</span>
					<span className="text-xs text-muted-foreground">{template.description}</span>
				</button>
			))}
		</div>
	);
}

const CODE_FIELDS = [
	{ key: 'html', label: 'HTML' },
	{ key: 'css', label: 'CSS' },
	{ key: 'js', label: 'JavaScript' },
] as const;

function WidgetEditor({ widget, onDeleted }: { widget: Widget; onDeleted: () => void }) {
	const [draft, setDraft] = useState(widget);
	const [version, setVersion] = useState(0);
	const { run, busy } = useAction(['bot.widgets']);
	const { run: runTest } = useAction();

	const dirty = draft.name !== widget.name || draft.html !== widget.html || draft.css !== widget.css || draft.js !== widget.js || draft.width !== widget.width || draft.height !== widget.height;
	const valid = !!draft.name.trim() && draft.width >= 16 && draft.height >= 16;

	const save = () => {
		const { url: _url, ...values } = draft;
		void run(() => call('bot.widgets', { action: 'set', widget: values }), 'Widget enregistré.').then((ok) => {
			if (ok) setVersion((current) => current + 1);
		});
	};

	return (
		<div className="grid min-w-0 grid-cols-[minmax(0,1fr)_340px] items-start gap-4">
			<Section aria-label={`Widget ${widget.name}`}>
				<div className="flex flex-col gap-3.5">
					<div className="grid grid-cols-[minmax(0,1fr)_90px_90px] gap-3">
						<Field label="Nom">
							<Input value={draft.name} maxLength={80} onChange={(event) => setDraft({ ...draft, name: event.target.value })} />
						</Field>
						<Field label="Largeur">
							<Input type="number" min={16} value={draft.width} onChange={(event) => setDraft({ ...draft, width: Number(event.target.value) })} />
						</Field>
						<Field label="Hauteur">
							<Input type="number" min={16} value={draft.height} onChange={(event) => setDraft({ ...draft, height: Number(event.target.value) })} />
						</Field>
					</div>

					<Tabs defaultValue="html">
						<TabsList>
							{CODE_FIELDS.map(({ key, label }) => (
								<TabsTrigger key={key} value={key}>
									{label}
								</TabsTrigger>
							))}
						</TabsList>
						{CODE_FIELDS.map(({ key, label }) => (
							<TabsContent key={key} value={key} className="pt-3">
								<Textarea aria-label={`Code ${label}`} spellCheck={false} rows={12} className="font-mono text-xs leading-relaxed" value={draft[key]} onChange={(event) => setDraft({ ...draft, [key]: event.target.value })} />
							</TabsContent>
						))}
					</Tabs>

					<p className="text-xs text-subtle-foreground">
						Le code reçoit les événements avec <code className="font-mono text-muted-foreground">OBSControl.on('alert' | 'chat' | 'presence', fonction)</code>. Passe le texte des spectateurs dans <code className="font-mono text-muted-foreground">OBSControl.esc(texte)</code>. Tu peux aussi demander à Claude de l'écrire.
					</p>

					<div className="flex items-center justify-between gap-3 border-t border-border pt-3">
						<ConfirmButton
							variant="ghost"
							size="sm"
							confirmLabel="Supprimer ?"
							onConfirm={() =>
								void run(() => call('bot.widgets', { action: 'remove', id: widget.id })).then((ok) => {
									if (ok) onDeleted();
								})
							}
						>
							<Trash2 className="size-3.5" /> Supprimer
						</ConfirmButton>
						<Button disabled={!dirty || !valid || busy} onClick={save}>
							<Save className="size-3.5" /> Enregistrer
						</Button>
					</div>
				</div>
			</Section>

			<Section title="Aperçu" description={dirty ? 'Enregistre pour voir tes changements.' : "Le widget, tel qu'OBS le recevra."}>
				<OverlayFrame key={version} src={widget.url} stageWidth={widget.width} stageHeight={widget.height} title={`Aperçu de ${widget.name}`} />
				<div className="mt-3 flex items-center justify-between gap-2">
					<Button variant="ghost" size="sm" onClick={() => setVersion((current) => current + 1)}>
						<RefreshCw className="size-3.5" /> Recharger
					</Button>
					<Button variant="outline" size="sm" onClick={() => void runTest(() => call('bot.testAlert', { type: 'follow', user: 'Spectateur' }))}>
						<Zap className="size-3.5" /> Follow d'essai
					</Button>
				</div>
				<div className="mt-3 flex flex-col gap-2 border-t border-border pt-3">
					<div className="flex items-center gap-2">
						<span className="min-w-0 flex-1 truncate font-mono text-xs text-subtle-foreground" title={widget.url}>
							{widget.url}
						</span>
						<CopyButton value={widget.url} label="Copier l'adresse du widget" />
					</div>
					<ScenePicker className="w-full" label="Ajouter ce widget à une scène" onPick={(scene) => void run(() => call('bot.widgets', { action: 'add_to_scene', id: widget.id, scene }), `Ajouté à ${scene}.`)} />
				</div>
			</Section>
		</div>
	);
}

function WidgetsTab() {
	const { data: widgets } = useRpc<Widget[]>('bot.widgets', { params: { action: 'list' } });
	const [selected, setSelected] = useState<string | null>(null);
	const [creating, setCreating] = useState(false);
	const current = widgets?.find((widget) => widget.id === selected) ?? widgets?.[0];

	if (!widgets) return null;

	if (widgets.length === 0) {
		return (
			<div className="mx-auto flex max-w-2xl flex-col gap-3">
				<div>
					<h2 className="text-[13px] font-semibold">Crée ton premier widget</h2>
					<p className="mt-0.5 text-xs text-muted-foreground">Une petite page affichée dans OBS, en direct avec le bot. Pars d'un modèle : tu pourras tout modifier ensuite.</p>
				</div>
				<TemplateGrid onCreated={setSelected} />
			</div>
		);
	}

	return (
		<div className="grid grid-cols-[200px_minmax(0,1fr)] items-start gap-4">
			<nav aria-label="Widgets" className="flex flex-col gap-0.5">
				{widgets.map((widget) => (
					<button
						key={widget.id}
						type="button"
						aria-current={current?.id === widget.id ? 'true' : undefined}
						onClick={() => setSelected(widget.id)}
						className={cn('flex h-8 items-center gap-2 rounded-md px-2 text-left text-[13px] outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring', current?.id === widget.id && 'bg-accent font-medium')}
					>
						<FileCode2 className="size-3.5 shrink-0 text-muted-foreground" strokeWidth={1.75} />
						<span className="truncate">{widget.name}</span>
					</button>
				))}
				<Button variant="outline" size="sm" className="mt-2" onClick={() => setCreating(true)}>
					<Plus className="size-3.5" /> Nouveau widget
				</Button>
			</nav>

			{current && <WidgetEditor key={current.id} widget={current} onDeleted={() => setSelected(null)} />}

			{creating && (
				<Dialog open onOpenChange={(open) => !open && setCreating(false)}>
					<DialogContent className="max-w-2xl">
						<DialogHeader>
							<DialogTitle>Nouveau widget</DialogTitle>
							<DialogDescription>Pars d'un modèle : tu pourras tout modifier ensuite.</DialogDescription>
						</DialogHeader>
						<TemplateGrid
							onCreated={(id) => {
								setSelected(id);
								setCreating(false);
							}}
						/>
					</DialogContent>
				</Dialog>
			)}
		</div>
	);
}

// --- Page ----------------------------------------------------------------------

function TabLabel({ icon: Icon, children }: { icon: typeof Bell; children: ReactNode }) {
	return (
		<>
			<Icon strokeWidth={1.75} /> {children}
		</>
	);
}

export function AlertsPage({ onNavigate }: { onNavigate: (page: string) => void }) {
	const { data: urls } = useRpc<{ alerts: string; chat: string }>('overlay.urls');
	return (
		<div className="h-full overflow-y-auto px-7 pt-11 pb-8">
			<div className="mx-auto max-w-6xl">
				<PageHeader icon={Bell} title="Alertes et widgets" description="Ce qui s'affiche sur ton stream, et à quel moment." />
				<Tabs defaultValue="stars">
					<TabsList>
						<TabsTrigger value="stars">
							<TabLabel icon={Users}>Star tracker</TabLabel>
						</TabsTrigger>
						<TabsTrigger value="events">
							<TabLabel icon={Bell}>Événements</TabLabel>
						</TabsTrigger>
						<TabsTrigger value="widgets">
							<TabLabel icon={LayoutTemplate}>Widgets</TabLabel>
						</TabsTrigger>
					</TabsList>
					<TabsContent value="stars">
						<StarTracker alertsUrl={urls?.alerts} onNavigate={onNavigate} />
					</TabsContent>
					<TabsContent value="events">
						<EventsTab />
					</TabsContent>
					<TabsContent value="widgets">
						<WidgetsTab />
					</TabsContent>
				</Tabs>
			</div>
		</div>
	);
}
