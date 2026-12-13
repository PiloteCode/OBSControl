import { Circle, LayoutDashboard, Mic, MicOff, PlugZap, Play, Square, Star } from 'lucide-react';
import { useState } from 'react';
import { ConfirmButton, EmptyState, Notice, PageHeader, PlatformBadge, Section, StreamState } from '@/components/common';
import { Avatar, AvatarFallback, AvatarImage } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { Slider } from '@/components/ui/slider';
import { call, useAction, useBotStatus, useRpc } from '@/lib/rpc';
import { cn, formatBitrate, formatUptime } from '@/lib/utils';

interface Destination {
	id: string;
	name: string;
	platform: string;
	state: string;
	kbps: number;
	lastError: string;
	hasKey: boolean;
	enabled: boolean;
}

interface Snapshot {
	stats: {
		cpuUsage: number;
		memoryUsage: number;
		activeFps: number;
		renderSkippedFrames: number;
		renderTotalFrames: number;
		outputSkippedFrames: number;
		outputTotalFrames: number;
	};
	stream: { outputActive: boolean; outputDuration: number; outputSkippedFrames: number; outputTotalFrames: number };
	record: { outputActive: boolean; outputDuration: number };
	currentScene: string;
	scenes: string[];
	multistream: {
		pluginLoaded: boolean;
		destinations: Destination[];
		main: { active: boolean; kbps: number; serviceName?: string } | null;
	};
}

function percent(part: number, total: number): string {
	return total > 0 ? `${((part / total) * 100).toFixed(1)} %` : '0 %';
}

function Stat({ label, value, bad }: { label: string; value: string; bad?: boolean }) {
	return (
		<div>
			<div className={cn('tabular text-base font-semibold tracking-tight', bad && 'text-danger')}>{value}</div>
			<div className="text-xs text-subtle-foreground">{label}</div>
		</div>
	);
}

function AudioMixer() {
	const { data, refetch } = useRpc<{ name: string; volumeDb: number; muted: boolean }[]>('obs.audio', { interval: 3000 });
	const [drag, setDrag] = useState<Record<string, number>>({});

	if (!data?.length) return <p className="text-[13px] text-subtle-foreground">Aucune source audio.</p>;
	return (
		<div className="flex flex-col gap-3">
			{data.map((input) => {
				const value = drag[input.name] ?? Math.max(input.volumeDb, -60);
				return (
					<div key={input.name} className="flex items-center gap-2">
						<div className="min-w-0 flex-1">
							<div className="mb-1 flex items-baseline justify-between gap-2">
								<span className="truncate text-[13px]" title={input.name}>
									{input.name}
								</span>
								<span className="tabular shrink-0 font-mono text-[11px] text-subtle-foreground">{value <= -60 ? '-∞' : value.toFixed(1)} dB</span>
							</div>
							<Slider
								min={-60}
								max={0}
								step={0.5}
								value={[value]}
								aria-label={`Volume de ${input.name}`}
								onValueChange={([next = value]) => {
									setDrag((current) => ({ ...current, [input.name]: next }));
									void call('obs.setVolume', { input: input.name, volumeDb: next <= -60 ? -100 : next });
								}}
								onValueCommit={() => {
									setDrag((current) => {
										const { [input.name]: _removed, ...rest } = current;
										return rest;
									});
									void refetch();
								}}
							/>
						</div>
						<Button
							variant="ghost"
							size="icon-sm"
							className={cn(input.muted && 'text-danger hover:text-danger')}
							aria-label={input.muted ? `Réactiver ${input.name}` : `Couper ${input.name}`}
							aria-pressed={input.muted}
							onClick={() => void call('obs.setMute', { input: input.name, muted: !input.muted }).then(() => refetch())}
						>
							{input.muted ? <MicOff className="size-4" /> : <Mic className="size-4" />}
						</Button>
					</div>
				);
			})}
		</div>
	);
}

function PresentStars() {
	const { data } = useBotStatus(5000);
	const present = data?.presence.present ?? [];
	if (present.length === 0) return null;
	return (
		<Section title="Sur le stream en ce moment">
			<div className="flex flex-col gap-2">
				{present.map((star) => (
					<div key={star.login} className="flex items-center gap-2.5">
						<Avatar className="size-6">
							{star.avatarUrl && <AvatarImage src={star.avatarUrl} alt="" />}
							<AvatarFallback>
								<Star className="size-3" />
							</AvatarFallback>
						</Avatar>
						<span className="truncate text-[13px]">{star.displayName}</span>
					</div>
				))}
			</div>
		</Section>
	);
}

export function Dashboard({ connection, onNavigate }: { connection: { state: string; error: string | null }; onNavigate: (page: string) => void }) {
	const connected = connection.state === 'connected';
	const { data: snapshot, error: pollError } = useRpc<Snapshot | null>('dashboard.snapshot', { interval: 1000, enabled: connected });
	const { run, busy } = useAction(['dashboard.snapshot']);

	if (!connected || !snapshot) {
		return (
			<div className="h-full overflow-y-auto px-7 pt-11 pb-8">
				<PageHeader icon={LayoutDashboard} title="Direct" />
				<div className="mx-auto max-w-2xl">
					<EmptyState
						icon={PlugZap}
						title={connection.state === 'connecting' ? 'Connexion à OBS' : "OBS n'est pas connecté"}
						description={
							<>
								{connection.error ?? 'Dans OBS, active le serveur WebSocket.'} La connexion se fait ensuite toute seule : le mot de passe est lu automatiquement.
							</>
						}
						action={
							<Button variant="outline" onClick={() => onNavigate('settings')}>
								Vérifier l'installation
							</Button>
						}
					/>
				</div>
			</div>
		);
	}

	const { stats, stream, record, multistream } = snapshot;
	const live = stream.outputActive;
	const missingKeys = multistream.destinations.filter((d) => d.enabled && !d.hasKey);
	const renderDrop = stats.renderTotalFrames ? stats.renderSkippedFrames / stats.renderTotalFrames : 0;
	const encodeDrop = stats.outputTotalFrames ? stats.outputSkippedFrames / stats.outputTotalFrames : 0;
	const networkDrop = stream.outputTotalFrames ? stream.outputSkippedFrames / stream.outputTotalFrames : 0;

	return (
		<div className="h-full overflow-y-auto px-7 pt-11 pb-8">
			<div className="mx-auto max-w-6xl">
			<PageHeader icon={LayoutDashboard} title="Direct" status={<StreamState state={live ? 'live' : 'offline'} />} description={`Scène en cours : ${snapshot.currentScene}`} />

			<div className="grid grid-cols-[minmax(0,1fr)_320px] items-start gap-4">
				<div className="flex flex-col gap-4">
					<Section aria-label="Contrôle du direct" className="gap-3">
						<div className="flex items-center justify-between gap-4">
							<div>
								<div className={cn('tabular text-3xl font-semibold tracking-tight', !live && 'text-subtle-foreground')}>{formatUptime(live ? stream.outputDuration : 0)}</div>
								<div className="mt-0.5 text-[13px] text-muted-foreground">{live ? 'Tu es en direct' : 'Prêt à partir en live'}</div>
							</div>
							<div className="flex items-center gap-2">
								<Button variant="outline" size="lg" disabled={busy} onClick={() => void run(() => call('record.toggle'))}>
									<Circle className={cn('size-3.5', record.outputActive && 'fill-danger text-danger')} />
									{record.outputActive ? formatUptime(record.outputDuration) : 'Enregistrer'}
								</Button>
								{live ? (
									<ConfirmButton variant="destructive" size="lg" disabled={busy} confirmLabel="Confirmer : tout arrêter" onConfirm={() => void run(() => call('stream.stop'))}>
										<Square className="size-3.5" /> Arrêter le direct
									</ConfirmButton>
								) : (
									<ConfirmButton size="lg" className="bg-brand text-brand-foreground hover:bg-brand/90" disabled={busy} confirmLabel="Confirmer : passer en direct" onConfirm={() => void run(() => call('stream.start'))}>
										<Play className="size-3.5 fill-current" /> Lancer le direct
									</ConfirmButton>
								)}
							</div>
						</div>

						<div className="mt-3 flex flex-col gap-2">
							{pollError && <Notice kind="danger">{pollError.message}</Notice>}
							{!live && missingKeys.length > 0 && (
								<Notice kind="warning">
									Clé manquante : {missingKeys.map((d) => d.name).join(', ')}.{' '}
									<button type="button" className="underline" onClick={() => onNavigate('multistream')}>
										Renseigner
									</button>
								</Notice>
							)}
							{!multistream.pluginLoaded && <Notice kind="warning">Plugin natif non chargé : stream principal seul.</Notice>}
						</div>

						<div className="mt-3 divide-y divide-border border-t border-border" data-testid="outputs">
							<div className="flex h-9 items-center gap-2.5">
								<span className="flex-1 truncate text-[13px] font-medium">
									Principal <span className="font-normal text-subtle-foreground">{multistream.main?.serviceName || 'OBS'}</span>
								</span>
								{multistream.main?.active && <span className="tabular font-mono text-xs text-muted-foreground">{formatBitrate(multistream.main.kbps)}</span>}
								<StreamState state={multistream.main?.active ? 'live' : 'offline'} />
							</div>
							{multistream.destinations.map((d) => (
								<div key={d.id} className="flex h-9 items-center gap-2.5" title={d.lastError || undefined}>
									<PlatformBadge platform={d.platform} />
									<span className="flex-1 truncate text-[13px]">{d.name}</span>
									{d.state === 'live' && <span className="tabular font-mono text-xs text-muted-foreground">{formatBitrate(d.kbps)}</span>}
									<StreamState state={d.state} />
								</div>
							))}
						</div>
					</Section>

					<Section title="Scènes">
						<div className="grid grid-cols-[repeat(auto-fill,minmax(170px,1fr))] gap-2">
							{snapshot.scenes.map((scene) => (
								<button
									key={scene}
									type="button"
									title={scene}
									aria-pressed={scene === snapshot.currentScene}
									onClick={() => void run(() => call('obs.setScene', { scene }))}
									className={cn(
										'h-11 truncate rounded-md border border-border px-3 text-left text-[13px] font-medium outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring',
										scene === snapshot.currentScene ? 'border-transparent bg-primary text-primary-foreground' : 'bg-surface hover:bg-accent',
									)}
								>
									{scene}
								</button>
							))}
						</div>
					</Section>
				</div>

				<div className="flex flex-col gap-4">
					<PresentStars />
					<Section title="Performances">
						<div className="grid grid-cols-3 gap-x-3">
							<Stat label="Processeur" value={`${stats.cpuUsage.toFixed(1)} %`} />
							<Stat label="Images/s" value={String(Math.round(stats.activeFps))} />
							<Stat label="Mémoire" value={`${(stats.memoryUsage / 1024).toFixed(1)} Go`} />
						</div>
						<div className="mt-3 border-t border-border pt-3">
							<div className="mb-2 text-xs font-medium text-muted-foreground">Images perdues</div>
							<div className="grid grid-cols-3 gap-x-3">
								<Stat label="Rendu" value={percent(stats.renderSkippedFrames, stats.renderTotalFrames)} bad={renderDrop > 0.01} />
								<Stat label="Encodage" value={percent(stats.outputSkippedFrames, stats.outputTotalFrames)} bad={encodeDrop > 0.01} />
								<Stat label="Réseau" value={percent(stream.outputSkippedFrames, stream.outputTotalFrames)} bad={networkDrop > 0.01} />
							</div>
						</div>
					</Section>
					<Section title="Audio">
						<AudioMixer />
					</Section>
				</div>
			</div>
			</div>
		</div>
	);
}
