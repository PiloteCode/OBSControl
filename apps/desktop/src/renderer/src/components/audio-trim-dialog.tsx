// Choix du passage d'une musique : forme d'onde, début et fin, écoute, puis copie gardée par l'application.
import { Loader2, Play, Scissors, Square } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';
import { toast } from 'sonner';
import { DraftNumber, Field } from '@/components/common';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { DEFAULT_CLIP_SEC, decodeAudio, encodeWav, FADE_IN_SEC, fadeOutSeconds, MAX_CLIP_SEC, MIN_CLIP_SEC, peaks } from '@/lib/audio-clip';
import { call, errorText, useAction } from '@/lib/rpc';

const BARS = 200;

const round = (value: number) => Math.round(value * 10) / 10;

function clock(seconds: number): string {
	const minutes = Math.floor(seconds / 60);
	return `${minutes}:${(seconds - minutes * 60).toFixed(1).padStart(4, '0')}`;
}

/** Nom du fichier sans dossier, sans extension, et sans l'identifiant ajouté par la bibliothèque. */
function baseName(path: string): string {
	return (path.split(/[\\/]/).pop() ?? path).replace(/\.[^.]+$/, '').replace(/-[0-9a-f]{8}$/i, '');
}

/** Garde le passage dans le fichier, entre la durée minimale et la durée maximale. */
function fit([start, end]: [number, number], moving: 'start' | 'end', duration: number): [number, number] {
	const minLength = Math.min(MIN_CLIP_SEC, duration);
	let from = Math.min(Math.max(start, 0), duration);
	let to = Math.min(Math.max(end, 0), duration);
	if (moving === 'start') from = Math.min(Math.max(from, to - MAX_CLIP_SEC, 0), Math.max(0, to - minLength));
	else to = Math.max(Math.min(to, from + MAX_CLIP_SEC, duration), Math.min(duration, from + minLength));
	return [from, to];
}

export function TrimDialog({ path, title, onDone, onCancel }: { path: string; title: string; onDone: (stored: string) => void; onCancel: () => void }) {
	const [buffer, setBuffer] = useState<AudioBuffer | null>(null);
	const [range, setRange] = useState<[number, number]>([0, 0]);
	const [playing, setPlaying] = useState(false);
	const [playhead, setPlayhead] = useState<number | null>(null);
	const [saving, setSaving] = useState(false);
	const wave = useRef<HTMLDivElement>(null);
	const drag = useRef<{ kind: 'start' | 'end' | 'new'; anchor: number; x: number; moved: boolean } | null>(null);
	const player = useRef<{ context: AudioContext; frame: number } | null>(null);
	const duration = buffer?.duration ?? 0;
	const [start, end] = range;

	const stop = useCallback(() => {
		const current = player.current;
		player.current = null;
		if (current) {
			cancelAnimationFrame(current.frame);
			void current.context.close();
		}
		setPlaying(false);
		setPlayhead(null);
	}, []);

	useEffect(() => stop, [stop]);

	useEffect(() => {
		let cancelled = false;
		void (async () => {
			try {
				const bytes: Uint8Array = await call('media.read', { path });
				const decoded = await decodeAudio(bytes.slice().buffer as ArrayBuffer);
				if (cancelled) return;
				setBuffer(decoded);
				setRange([0, Math.min(decoded.duration, DEFAULT_CLIP_SEC)]);
			} catch (error) {
				if (cancelled) return;
				toast.error(`Ce fichier ne peut pas être lu. ${errorText(error)}`);
				onCancel();
			}
		})();
		return () => {
			cancelled = true;
		};
		// eslint-disable-next-line react-hooks/exhaustive-deps
	}, [path]);

	const bars = useMemo(() => (buffer ? peaks(buffer, BARS) : []), [buffer]);
	const percent = (time: number) => (duration ? (time / duration) * 100 : 0);

	const play = () => {
		if (!buffer) return;
		stop();
		const length = end - start;
		const context = new AudioContext();
		const source = context.createBufferSource();
		source.buffer = buffer;
		const gain = context.createGain();
		const at = context.currentTime + 0.05;
		// Les mêmes fondus que dans le fichier enregistré.
		gain.gain.setValueAtTime(0, at);
		gain.gain.linearRampToValueAtTime(1, at + Math.min(FADE_IN_SEC, length / 2));
		gain.gain.setValueAtTime(1, at + length - fadeOutSeconds(length));
		gain.gain.linearRampToValueAtTime(0, at + length);
		source.connect(gain).connect(context.destination);
		source.start(at, start, length);
		source.onended = () => {
			if (player.current?.context === context) stop();
		};
		const tick = () => {
			if (player.current?.context !== context) return;
			setPlayhead(start + Math.max(0, context.currentTime - at));
			player.current.frame = requestAnimationFrame(tick);
		};
		player.current = { context, frame: requestAnimationFrame(tick) };
		setPlaying(true);
	};

	const save = async () => {
		if (!buffer) return;
		stop();
		setSaving(true);
		try {
			onDone(await call('media.saveClip', { bytes: encodeWav(buffer, start, end), name: baseName(path) }));
		} catch (error) {
			toast.error(errorText(error));
			setSaving(false);
		}
	};

	const timeAt = (clientX: number) => {
		const rect = wave.current!.getBoundingClientRect();
		return Math.min(Math.max((clientX - rect.left) / rect.width, 0), 1) * duration;
	};

	const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
		if (!buffer || event.button !== 0) return;
		const handle = (event.target as HTMLElement).closest<HTMLElement>('[data-handle]')?.dataset.handle as 'start' | 'end' | undefined;
		drag.current = { kind: handle ?? 'new', anchor: timeAt(event.clientX), x: event.clientX, moved: false };
		event.currentTarget.setPointerCapture(event.pointerId);
	};

	const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
		const current = drag.current;
		if (!current) return;
		if (!current.moved && Math.abs(event.clientX - current.x) < 3) return;
		current.moved = true;
		const time = timeAt(event.clientX);
		if (current.kind === 'start') setRange((value) => fit([time, value[1]], 'start', duration));
		else if (current.kind === 'end') setRange((value) => fit([value[0], time], 'end', duration));
		else setRange(time < current.anchor ? fit([time, current.anchor], 'start', duration) : fit([current.anchor, time], 'end', duration));
	};

	const onPointerUp = (event: PointerEvent<HTMLDivElement>) => {
		const current = drag.current;
		drag.current = null;
		// Un simple clic déplace la borne la plus proche.
		if (current?.kind === 'new' && !current.moved) {
			const time = timeAt(event.clientX);
			setRange((value) => (Math.abs(time - value[0]) <= Math.abs(time - value[1]) ? fit([time, value[1]], 'start', duration) : fit([value[0], time], 'end', duration)));
		}
	};

	const onHandleKey = (kind: 'start' | 'end') => (event: KeyboardEvent<HTMLDivElement>) => {
		const step = event.key === 'ArrowLeft' ? -1 : event.key === 'ArrowRight' ? 1 : 0;
		if (!step) return;
		event.preventDefault();
		const delta = step * (event.shiftKey ? 1 : 0.1);
		setRange((value) => (kind === 'start' ? fit([value[0] + delta, value[1]], 'start', duration) : fit([value[0], value[1] + delta], 'end', duration)));
	};

	return (
		<Dialog open onOpenChange={(open) => !open && onCancel()}>
			<DialogContent className="max-w-2xl">
				<DialogHeader>
					<DialogTitle>Choisir le passage</DialogTitle>
					<DialogDescription>
						{title} : glisse sur la forme d'onde, ou règle le début et la fin. {MAX_CLIP_SEC} s au plus. L'application garde sa propre copie : tu pourras supprimer le fichier d'origine.
					</DialogDescription>
				</DialogHeader>

				{!buffer ? (
					<div className="flex h-24 items-center justify-center gap-2 rounded-md border border-border bg-surface text-[13px] text-muted-foreground">
						<Loader2 className="size-4 animate-spin" /> Lecture du fichier...
					</div>
				) : (
					<>
						<div
							ref={wave}
							data-testid="waveform"
							className="relative h-24 w-full cursor-crosshair touch-none overflow-hidden rounded-md border border-border bg-surface select-none"
							onPointerDown={onPointerDown}
							onPointerMove={onPointerMove}
							onPointerUp={onPointerUp}
							onPointerCancel={() => (drag.current = null)}
						>
							<svg viewBox={`0 0 ${BARS} 100`} preserveAspectRatio="none" className="absolute inset-0 size-full" aria-hidden>
								{bars.map((peak, index) => {
									const height = Math.max(1.5, peak * 92);
									const time = ((index + 0.5) / BARS) * duration;
									return <rect key={index} x={index + 0.15} y={50 - height / 2} width={0.7} height={height} className={time >= start && time <= end ? 'fill-foreground' : 'fill-subtle-foreground/40'} />;
								})}
							</svg>
							<div className="pointer-events-none absolute inset-y-0 bg-foreground/[0.07]" style={{ left: `${percent(start)}%`, width: `${percent(end) - percent(start)}%` }} />
							{playhead !== null && <div className="pointer-events-none absolute inset-y-0 w-px bg-brand" style={{ left: `${percent(playhead)}%` }} />}
							{(['start', 'end'] as const).map((kind) => {
								const time = kind === 'start' ? start : end;
								return (
									<div
										key={kind}
										data-handle={kind}
										role="slider"
										tabIndex={0}
										aria-label={kind === 'start' ? 'Début du passage' : 'Fin du passage'}
										aria-valuemin={0}
										aria-valuemax={round(duration)}
										aria-valuenow={round(time)}
										aria-valuetext={clock(time)}
										onKeyDown={onHandleKey(kind)}
										className="absolute inset-y-0 z-10 flex w-3 -translate-x-1/2 cursor-ew-resize justify-center rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring"
										style={{ left: `${percent(time)}%` }}
									>
										<span className="h-full w-0.5 bg-foreground" />
										<span className="absolute top-1/2 h-6 w-2 -translate-y-1/2 rounded-sm bg-foreground" />
									</div>
								);
							})}
						</div>
						<div className="flex items-end gap-3">
							<Field label="Début (s)" className="w-28">
								<DraftNumber min={0} max={round(duration)} step={0.1} value={round(start)} onCommit={(value) => setRange((current) => fit([value, current[1]], 'start', duration))} />
							</Field>
							<Field label="Fin (s)" className="w-28">
								<DraftNumber min={0} max={round(duration)} step={0.1} value={round(end)} onCommit={(value) => setRange((current) => fit([current[0], value], 'end', duration))} />
							</Field>
							<p className="tabular pb-2 text-[13px] text-muted-foreground">
								Passage de {(end - start).toFixed(1).replace('.', ',')} s, sur {clock(duration)}
							</p>
						</div>
					</>
				)}

				<DialogFooter className="sm:justify-between">
					<Button variant="outline" disabled={!buffer} onClick={() => (playing ? stop() : play())}>
						{playing ? <Square className="size-3.5" /> : <Play className="size-3.5" />}
						{playing ? 'Arrêter le passage' : 'Écouter le passage'}
					</Button>
					<div className="flex gap-2">
						<Button variant="ghost" onClick={onCancel}>
							Annuler
						</Button>
						<Button disabled={!buffer || saving} onClick={() => void save()}>
							<Scissors className="size-3.5" /> Valider
						</Button>
					</div>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}

/** Choisir une musique ouvre le choix du passage ; seule la copie coupée est gardée. */
export function useMusicPicker() {
	const [state, setState] = useState<{ path: string; title: string; apply: (stored: string) => void } | null>(null);
	const { run } = useAction();

	const choose = useCallback(
		(title: string, apply: (stored: string) => void) =>
			void run(async () => {
				const path = await call('bot.pickAlertSound');
				if (path) setState({ path, title, apply });
			}),
		[run],
	);

	const recut = useCallback((path: string, title: string, apply: (stored: string) => void) => setState({ path, title, apply }), []);

	const dialog: ReactNode = state ? (
		<TrimDialog
			key={state.path}
			path={state.path}
			title={state.title}
			onCancel={() => setState(null)}
			onDone={(stored) => {
				state.apply(stored);
				setState(null);
			}}
		/>
	) : null;

	return { choose, recut, dialog };
}
