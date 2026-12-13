import { Cast, Download, KeyRound, Pencil, Play, Plus, Square, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { ConfirmButton, EmptyState, Field, NONE, Notice, PageHeader, PlatformBadge, Section, SimpleSelect, StreamState, ToggleRow } from '@/components/common';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, DialogDescription } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { call, useAction, useRpc } from '@/lib/rpc';
import { cn, formatBitrate, formatUptime } from '@/lib/utils';

interface Destination {
	id: string;
	name: string;
	platform: string;
	server: string;
	hasKey: boolean;
	enabled: boolean;
	encoderMode: 'shared' | 'dedicated';
	videoEncoder: string;
	videoBitrate: number;
	audioBitrate: number;
	keyintSec: number;
	preset: string;
	width: number;
	height: number;
	state: string;
	lastError: string;
	warning: string;
	kbps: number;
	framesDropped: number;
	uptimeSec: number;
}

interface MultistreamData {
	pluginLoaded: boolean;
	destinations: Destination[];
	main: { active: boolean; kbps: number; serviceName?: string; server?: string; hasKey?: boolean; videoCodec?: string; keyintSec?: number; framesDropped?: number } | null;
}

interface FormValue {
	id?: string;
	name: string;
	platform: string;
	server: string;
	key: string;
	enabled: boolean;
	encoderMode: 'shared' | 'dedicated';
	videoEncoder: string;
	videoBitrate: number;
	audioBitrate: number;
	keyintSec: number;
	preset: string;
	width: number;
	height: number;
}

const NEW_DESTINATION: FormValue = {
	name: 'YouTube',
	platform: 'youtube',
	server: '',
	key: '',
	enabled: true,
	encoderMode: 'shared',
	videoEncoder: '',
	videoBitrate: 6000,
	audioBitrate: 160,
	keyintSec: 2,
	preset: '',
	width: 0,
	height: 0,
};

const PLATFORM_NAMES: Record<string, string> = { twitch: 'Twitch', youtube: 'YouTube', custom: 'Autre' };
const PLATFORMS = [
	{ value: 'youtube', label: 'YouTube' },
	{ value: 'twitch', label: 'Twitch' },
	{ value: 'custom', label: 'Autre (RTMP)' },
];

function DestinationDialog({ initial, onClose }: { initial: FormValue; onClose: () => void }) {
	const [value, setValue] = useState(initial);
	const { data: servers = {} } = useRpc<Record<string, string>>('multistream.servers');
	const { data: encoders } = useRpc<{ video: { id: string; displayName: string; deprecated: boolean }[] }>('multistream.encoders');
	const { run, busy } = useAction(['multistream.list', 'dashboard.snapshot']);
	const editing = !!initial.id;
	const set = <K extends keyof FormValue>(key: K, next: FormValue[K]) => setValue((current) => ({ ...current, [key]: next }));

	const submit = async () => {
		const ok = await run(async () => {
			const { id, key, server, ...rest } = value;
			const payload = { ...rest, server: server || servers[value.platform] };
			if (id) {
				await call('multistream.update', { id, ...payload });
				if (key) await call('multistream.setKey', { id, key });
			} else {
				await call('multistream.add', { ...payload, ...(key ? { key } : {}) });
			}
		});
		if (ok) onClose();
	};

	return (
		<Dialog open onOpenChange={(open) => !open && onClose()}>
			<DialogContent className="max-w-xl">
				<DialogHeader>
					<DialogTitle>{editing ? `Modifier ${initial.name}` : 'Nouvelle destination'}</DialogTitle>
					<DialogDescription>Elle partira avec le stream principal quand tu lanceras le direct.</DialogDescription>
				</DialogHeader>

				<div className="flex flex-col gap-3.5">
					<div className="grid grid-cols-2 gap-3">
						<Field label="Plateforme">
							<SimpleSelect
								label="Plateforme"
								value={value.platform}
								options={PLATFORMS}
								onChange={(platform) =>
									setValue((current) => ({
										...current,
										platform,
										name: !editing && Object.values(PLATFORM_NAMES).includes(current.name) ? (PLATFORM_NAMES[platform] ?? current.name) : current.name,
										server: '',
									}))
								}
							/>
						</Field>
						<Field label="Nom">
							<Input value={value.name} onChange={(event) => set('name', event.target.value)} />
						</Field>
					</div>
					<Field label="Serveur" hint={value.platform === 'custom' ? undefined : 'Laisse vide pour le serveur recommandé.'}>
						<Input value={value.server} placeholder={servers[value.platform] ?? 'rtmp://serveur/app'} onChange={(event) => set('server', event.target.value)} />
					</Field>
					<Field label="Clé de stream" hint="Chiffrée sur cette machine. Jamais affichée, jamais envoyée à Claude.">
						<Input type="password" autoComplete="off" value={value.key} placeholder={editing ? 'Laisse vide pour garder la clé actuelle' : ''} onChange={(event) => set('key', event.target.value)} />
					</Field>
					<Field label="Encodeur">
						<SimpleSelect
							label="Encodeur"
							value={value.encoderMode}
							options={[
								{ value: 'shared', label: 'Partagé avec le stream principal (recommandé)' },
								{ value: 'dedicated', label: 'Dédié (autre débit ou résolution)' },
							]}
							onChange={(mode) => set('encoderMode', mode as FormValue['encoderMode'])}
						/>
					</Field>

					{value.encoderMode === 'dedicated' && (
						<>
							<Field label="Encodeur vidéo">
								<SimpleSelect
									label="Encodeur vidéo"
									value={value.videoEncoder || NONE}
									options={[{ value: NONE, label: 'Le même que le stream principal' }, ...(encoders?.video ?? []).filter((encoder) => !encoder.deprecated).map((encoder) => ({ value: encoder.id, label: encoder.displayName }))]}
									onChange={(encoder) => set('videoEncoder', encoder === NONE ? '' : encoder)}
								/>
							</Field>
							<div className="grid grid-cols-3 gap-3">
								<Field label="Débit vidéo (kb/s)">
									<Input type="number" min={100} value={value.videoBitrate} onChange={(event) => set('videoBitrate', Number(event.target.value))} />
								</Field>
								<Field label="Débit audio (kb/s)">
									<Input type="number" min={32} value={value.audioBitrate} onChange={(event) => set('audioBitrate', Number(event.target.value))} />
								</Field>
								<Field label="Images clés (s)">
									<Input type="number" min={1} max={20} value={value.keyintSec} onChange={(event) => set('keyintSec', Number(event.target.value))} />
								</Field>
								<Field label="Largeur" hint="0 : pleine résolution">
									<Input type="number" min={0} value={value.width} onChange={(event) => set('width', Number(event.target.value))} />
								</Field>
								<Field label="Hauteur">
									<Input type="number" min={0} value={value.height} onChange={(event) => set('height', Number(event.target.value))} />
								</Field>
								<Field label="Préréglage" hint="ex. veryfast, p5">
									<Input value={value.preset} onChange={(event) => set('preset', event.target.value)} />
								</Field>
							</div>
						</>
					)}

					<ToggleRow checked={value.enabled} onChange={(checked) => set('enabled', checked)} label="Démarre et s'arrête avec le stream principal" />
				</div>

				<DialogFooter>
					<Button variant="ghost" onClick={onClose}>
						Annuler
					</Button>
					<Button disabled={busy || !value.name.trim()} onClick={() => void submit()}>
						{editing ? 'Enregistrer' : 'Ajouter'}
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}

function MainStreamDialog({ onClose }: { onClose: () => void }) {
	const [platform, setPlatform] = useState('twitch');
	const [key, setKey] = useState('');
	const [server, setServer] = useState('');
	const { run, busy } = useAction(['multistream.list', 'dashboard.snapshot']);

	const finish = async (action: () => Promise<unknown>) => {
		if (await run(action, 'Stream principal enregistré.')) onClose();
	};

	return (
		<Dialog open onOpenChange={(open) => !open && onClose()}>
			<DialogContent>
				<DialogHeader>
					<DialogTitle>Stream principal</DialogTitle>
					<DialogDescription>Remplace la clé enregistrée dans OBS (Paramètres, Stream). L'ancienne n'est pas conservée.</DialogDescription>
				</DialogHeader>
				<div className="flex flex-col gap-3.5">
					<Field label="Plateforme">
						<SimpleSelect
							label="Plateforme"
							value={platform}
							options={[
								{ value: 'twitch', label: 'Twitch' },
								{ value: 'youtube', label: 'YouTube' },
								{ value: 'custom', label: 'Autre (RTMP)' },
							]}
							onChange={setPlatform}
						/>
					</Field>
					{platform === 'custom' && (
						<Field label="Serveur">
							<Input value={server} placeholder="rtmp://serveur/app" onChange={(event) => setServer(event.target.value)} />
						</Field>
					)}
					<Field label="Clé de stream">
						<Input type="password" autoComplete="off" value={key} onChange={(event) => setKey(event.target.value)} />
					</Field>
				</div>
				<DialogFooter className="sm:justify-between">
					{platform !== 'custom' ? (
						<Button variant="outline" disabled={busy} onClick={() => void finish(() => call('multistream.importMainKey', { platform }))}>
							<Download className="size-3.5" /> Récupérer depuis mon compte
						</Button>
					) : (
						<span />
					)}
					<div className="flex gap-2">
						<Button variant="ghost" onClick={onClose}>
							Annuler
						</Button>
						<Button disabled={busy || !key} onClick={() => void finish(() => call('multistream.setMain', { platform, key, server }))}>
							Enregistrer
						</Button>
					</div>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}

function DestinationCard({ destination: d, onEdit }: { destination: Destination; onEdit: () => void }) {
	const { run, busy } = useAction(['multistream.list', 'dashboard.snapshot']);
	const running = ['starting', 'live', 'reconnecting', 'stopping'].includes(d.state);
	const canImport = d.platform === 'twitch' || d.platform === 'youtube';

	return (
		<Section aria-label={`Destination ${d.name}`} className={cn(d.state === 'live' && 'border-danger/30')}>
			<div className="flex items-center justify-between gap-3">
				<div className="flex min-w-0 items-center gap-2">
					<PlatformBadge platform={d.platform} />
					<span className="truncate text-[13px] font-medium">{d.name}</span>
				</div>
				<StreamState state={d.state} />
			</div>
			<p className="mt-1.5 truncate font-mono text-xs text-subtle-foreground" title={d.server}>
				{d.server}
			</p>

			<div className="mt-3">
				{running ? (
					<div className="tabular flex flex-wrap gap-5 text-[13px]">
						<span className="font-medium">{formatBitrate(d.kbps)}</span>
						<span className="font-medium">{formatUptime(d.uptimeSec * 1000)}</span>
						<span>
							<span className="font-medium">{d.framesDropped}</span> <span className="text-subtle-foreground">images perdues</span>
						</span>
					</div>
				) : (
					<div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
						<span className={cn('inline-flex items-center gap-1.5', !d.hasKey && 'text-warning')}>
							<KeyRound className="size-3" /> {d.hasKey ? 'Clé enregistrée' : 'Clé manquante'}
						</span>
						<span className="text-subtle-foreground">·</span>
						<span>{d.encoderMode === 'shared' ? 'Encodeur partagé' : `Encodeur dédié, ${d.videoBitrate} kb/s`}</span>
					</div>
				)}
			</div>

			{(d.warning || d.lastError) && (
				<div className="mt-3 flex flex-col gap-2">
					{d.warning && <Notice kind="warning">{d.warning}</Notice>}
					{d.lastError && <Notice kind="danger">{d.lastError}</Notice>}
				</div>
			)}

			<div className="mt-3 flex items-center justify-between gap-3 border-t border-border pt-3">
				<ToggleRow checked={d.enabled} onChange={(enabled) => void run(() => call('multistream.update', { id: d.id, enabled }))} label={<span className="text-xs text-muted-foreground">Suit le principal</span>} />
				<div className="flex items-center gap-1.5">
					{canImport && !d.hasKey && (
						<Button variant="outline" size="sm" disabled={busy} onClick={() => void run(() => call('multistream.importKey', { id: d.id, platform: d.platform }))}>
							<Download className="size-3.5" /> Récupérer la clé
						</Button>
					)}
					<Button variant="ghost" size="icon-sm" aria-label={`Modifier ${d.name}`} onClick={onEdit}>
						<Pencil className="size-3.5" />
					</Button>
					<ConfirmButton variant="ghost" size="sm" aria-label={`Supprimer ${d.name}`} confirmLabel="Supprimer ?" onConfirm={() => void run(() => call('multistream.remove', { id: d.id }))}>
						<Trash2 className="size-3.5" />
					</ConfirmButton>
					<ConfirmButton variant={running ? 'destructive' : 'outline'} size="sm" disabled={busy || (!d.hasKey && !running)} confirmLabel={running ? 'Couper ?' : 'Démarrer ?'} onConfirm={() => void run(() => call('multistream.toggle', { id: d.id, start: !running }))}>
						{running ? <Square className="size-3" /> : <Play className="size-3" />}
						{running ? 'Couper' : 'Démarrer'}
					</ConfirmButton>
				</div>
			</div>
		</Section>
	);
}

export function Multistream({ connection, onNavigate }: { connection: { state: string; error: string | null }; onNavigate: (page: string) => void }) {
	const connected = connection.state === 'connected';
	const { data } = useRpc<MultistreamData>('multistream.list', { interval: 1000, enabled: connected });
	const [editing, setEditing] = useState<FormValue | null>(null);
	const [editMain, setEditMain] = useState(false);
	const main = data?.main;

	useEffect(() => {
		if (!connected) setEditMain(false);
	}, [connected]);

	return (
		<div className="h-full overflow-y-auto px-7 pt-11 pb-8">
			<div className="mx-auto max-w-4xl">
				<PageHeader
					icon={Cast}
					title="Multistream"
					description="Un seul direct, sur toutes tes plateformes."
					actions={
						<Button disabled={!connected || data?.pluginLoaded === false} onClick={() => setEditing({ ...NEW_DESTINATION })}>
							<Plus className="size-3.5" /> Ajouter une destination
						</Button>
					}
				/>

				<div className="flex flex-col gap-3">
					{!connected && (
						<Notice kind="warning">
							OBS n'est pas connecté. {connection.error}{' '}
							<button type="button" className="underline" onClick={() => onNavigate('settings')}>
								Vérifier
							</button>
						</Notice>
					)}
					{data?.pluginLoaded === false && (
						<Notice kind="warning">
							Le plugin natif n'est pas chargé dans OBS. Installe-le depuis les{' '}
							<button type="button" className="underline" onClick={() => onNavigate('settings')}>
								réglages
							</button>
							, puis redémarre OBS.
						</Notice>
					)}

					<Section aria-label="Stream principal" className={cn(main?.active && 'border-danger/30')}>
						<div className="flex items-center justify-between gap-3">
							<div className="flex items-center gap-2">
								<Badge>Principal</Badge>
								<span className="text-[13px] font-medium">{main?.serviceName || 'Stream OBS'}</span>
							</div>
							<StreamState state={main?.active ? 'live' : 'offline'} />
						</div>
						<p className="mt-1.5 truncate font-mono text-xs text-subtle-foreground">{main?.server ?? 'Serveur inconnu'}</p>
						{main?.active ? (
							<div className="tabular mt-3 flex flex-wrap gap-5 text-[13px]">
								<span className="font-medium">{formatBitrate(main.kbps)}</span>
								<span className="font-medium">{main.videoCodec?.toUpperCase()}</span>
								<span>
									<span className="font-medium">{main.framesDropped ?? 0}</span> <span className="text-subtle-foreground">images perdues</span>
								</span>
							</div>
						) : (
							<div className="mt-3 flex items-center justify-between gap-3">
								<span className={cn('inline-flex items-center gap-1.5 text-xs text-muted-foreground', !main?.hasKey && 'text-warning')}>
									<KeyRound className="size-3" /> {main?.hasKey ? 'Clé enregistrée dans OBS' : 'Aucune clé dans OBS'}
								</span>
								<Button variant="outline" size="sm" disabled={!connected} onClick={() => setEditMain(true)}>
									Configurer
								</Button>
							</div>
						)}
					</Section>

					{main?.active && main.keyintSec !== undefined && main.keyintSec !== 2 && (
						<Notice kind="warning">
							Intervalle d'images clés : {main.keyintSec === 0 ? 'automatique' : `${main.keyintSec} s`}. Twitch et YouTube demandent 2 s : règle-le dans OBS (Paramètres, Sortie), sinon ils peuvent refuser le flux ou le dégrader.
						</Notice>
					)}

					{data?.destinations.map((destination) => (
						<DestinationCard
							key={destination.id}
							destination={destination}
							onEdit={() =>
								setEditing({
									id: destination.id,
									name: destination.name,
									platform: destination.platform,
									server: destination.server,
									key: '',
									enabled: destination.enabled,
									encoderMode: destination.encoderMode,
									videoEncoder: destination.videoEncoder,
									videoBitrate: destination.videoBitrate,
									audioBitrate: destination.audioBitrate,
									keyintSec: destination.keyintSec,
									preset: destination.preset,
									width: destination.width,
									height: destination.height,
								})
							}
						/>
					))}

					{connected && data?.pluginLoaded && data.destinations.length === 0 && (
						<EmptyState icon={Cast} title="Aucune destination supplémentaire" description="Si ton stream principal va sur Twitch, ajoute YouTube ici. Les deux partiront ensemble, avec un seul encodage." />
					)}
				</div>
			</div>

			{editing && <DestinationDialog initial={editing} onClose={() => setEditing(null)} />}
			{editMain && <MainStreamDialog onClose={() => setEditMain(false)} />}
		</div>
	);
}
