// Éléments partagés par les pages.
import { AlertTriangle, Check, Copy, Info, type LucideIcon } from 'lucide-react';
import { useEffect, useState, type ComponentProps, type ReactNode } from 'react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';
import { Textarea } from '@/components/ui/textarea';
import { useRpc } from '@/lib/rpc';
import { cn } from '@/lib/utils';

export function PageHeader({ icon: Icon, title, description, status, actions }: { icon: LucideIcon; title: ReactNode; description?: ReactNode; status?: ReactNode; actions?: ReactNode }) {
	return (
		<div className="mb-5 flex items-start justify-between gap-3">
			<div className="flex min-w-0 items-start gap-3">
				<span className="mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-lg border border-border bg-surface">
					<Icon className="size-[18px]" strokeWidth={1.75} />
				</span>
				<div className="min-w-0">
					<div className="flex flex-wrap items-center gap-2.5">
						<h1 className="truncate text-xl font-semibold tracking-tight">{title}</h1>
						{status}
					</div>
					{description && <p className="mt-1 text-[13px] text-muted-foreground">{description}</p>}
				</div>
			</div>
			{actions && <div className="window-no-drag flex shrink-0 flex-wrap items-center gap-2">{actions}</div>}
		</div>
	);
}

/** Bloc de page : un titre, éventuellement des actions, et son contenu. */
export function Section({ title, description, actions, children, className, 'aria-label': ariaLabel }: { title?: ReactNode; description?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string; 'aria-label'?: string }) {
	return (
		<Card className={cn('gap-0 p-4', className)} role="region" aria-label={ariaLabel ?? (typeof title === 'string' ? title : undefined)}>
			{(title || actions) && (
				<div className="mb-3 flex items-start justify-between gap-3">
					<div className="min-w-0">
						{title && <h2 className="text-[13px] font-semibold">{title}</h2>}
						{description && <p className="mt-0.5 text-xs text-muted-foreground">{description}</p>}
					</div>
					{actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
				</div>
			)}
			{children}
		</Card>
	);
}

export function Field({ label, hint, children, className }: { label: string; hint?: ReactNode; children: ReactNode; className?: string }) {
	return (
		<label className={cn('flex min-w-0 flex-col gap-1.5', className)}>
			<span className="text-xs font-medium text-muted-foreground">{label}</span>
			{children}
			{hint && <small className="text-xs text-subtle-foreground">{hint}</small>}
		</label>
	);
}

/** Comme Field, pour un groupe de boutons : un label donnerait son texte au premier bouton à la place du sien. */
export function FieldGroup({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
	return (
		<div role="group" aria-label={label} className="flex min-w-0 flex-col gap-1.5">
			<span className="text-xs font-medium text-muted-foreground">{label}</span>
			{children}
			{hint && <small className="text-xs text-subtle-foreground">{hint}</small>}
		</div>
	);
}

export function ToggleRow({ checked, onChange, label, hint, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: ReactNode; hint?: ReactNode; disabled?: boolean }) {
	return (
		<label className="flex cursor-pointer items-center gap-2.5 select-none">
			<Switch checked={checked} disabled={disabled} onCheckedChange={onChange} />
			<span className="min-w-0">
				<span className="block text-[13px]">{label}</span>
				{hint && <span className="block text-xs text-subtle-foreground">{hint}</span>}
			</span>
		</label>
	);
}

export function Notice({ kind = 'info', children }: { kind?: 'info' | 'warning' | 'danger'; children: ReactNode }) {
	const Icon = kind === 'info' ? Info : AlertTriangle;
	return (
		<div
			role={kind === 'danger' ? 'alert' : undefined}
			className={cn(
				'flex gap-2 rounded-md border px-3 py-2 text-[13px]',
				kind === 'info' && 'border-border bg-surface text-muted-foreground',
				kind === 'warning' && 'border-warning/25 bg-warning/10 text-warning',
				kind === 'danger' && 'border-danger/25 bg-danger/10 text-danger',
			)}
		>
			<Icon className="mt-0.5 size-3.5 shrink-0" />
			<div className="min-w-0">{children}</div>
		</div>
	);
}

const STATES: Record<string, { label: string; dot: string; pulse?: boolean }> = {
	offline: { label: 'Hors ligne', dot: 'bg-subtle-foreground' },
	starting: { label: 'Connexion', dot: 'bg-warning' },
	live: { label: 'En direct', dot: 'bg-danger', pulse: true },
	reconnecting: { label: 'Reconnexion', dot: 'bg-warning', pulse: true },
	stopping: { label: 'Arrêt', dot: 'bg-warning' },
	error: { label: 'Erreur', dot: 'bg-danger' },
};

export function StreamState({ state }: { state: string }) {
	const info = STATES[state] ?? STATES.offline!;
	return (
		<span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground" data-state={state}>
			<span className={cn('status-dot', info.dot, info.pulse && 'animate-pulse')} />
			{info.label}
		</span>
	);
}

export function StatusDot({ tone, children }: { tone: 'ok' | 'warn' | 'off' | 'danger'; children: ReactNode }) {
	return (
		<span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
			<span className={cn('status-dot', tone === 'ok' && 'bg-success', tone === 'warn' && 'bg-warning', tone === 'off' && 'bg-subtle-foreground', tone === 'danger' && 'bg-danger')} />
			{children}
		</span>
	);
}

export function PlatformBadge({ platform }: { platform: string }) {
	const label = platform === 'twitch' ? 'Twitch' : platform === 'youtube' ? 'YouTube' : 'RTMP';
	return (
		<Badge variant="outline" className={cn(platform === 'twitch' && 'border-twitch/25 text-twitch', platform === 'youtube' && 'border-youtube/25 text-youtube')}>
			{label}
		</Badge>
	);
}

/** Action importante : un premier clic arme le bouton, le second confirme. */
export function ConfirmButton({ confirmLabel, onConfirm, children, onClick: _onClick, ...props }: ComponentProps<typeof Button> & { confirmLabel: string; onConfirm: () => void }) {
	const [armed, setArmed] = useState(false);
	return (
		<Button
			{...props}
			onBlur={() => setArmed(false)}
			onClick={() => {
				if (armed) {
					setArmed(false);
					onConfirm();
				} else {
					setArmed(true);
					setTimeout(() => setArmed(false), 4000);
				}
			}}
		>
			{armed ? confirmLabel : children}
		</Button>
	);
}

export function EmptyState({ icon: Icon, title, description, action }: { icon: LucideIcon; title: string; description?: ReactNode; action?: ReactNode }) {
	return (
		<Card className="flex flex-col items-center gap-2 p-10 text-center">
			<Icon className="size-5 text-subtle-foreground" strokeWidth={1.75} />
			<p className="text-[13px] font-medium">{title}</p>
			{description && <p className="max-w-md text-[13px] text-muted-foreground">{description}</p>}
			{action && <div className="mt-2">{action}</div>}
		</Card>
	);
}

/** Radix réserve la valeur vide : une option « aucune » utilise cette valeur à la place. */
export const NONE = '__none__';

export function SimpleSelect({ value, onChange, options, placeholder, label, className }: { value: string; onChange: (value: string) => void; options: { value: string; label: string }[]; placeholder?: string; label?: string; className?: string }) {
	return (
		<Select value={value || undefined} onValueChange={onChange}>
			<SelectTrigger aria-label={label} className={cn('w-full', className)}>
				<SelectValue placeholder={placeholder} />
			</SelectTrigger>
			<SelectContent>
				{options.map((option) => (
					<SelectItem key={option.value} value={option.value}>
						{option.label}
					</SelectItem>
				))}
			</SelectContent>
		</Select>
	);
}

/** Champ appliqué en le quittant ou avec Entrée, pour ne pas enregistrer à chaque frappe. */
export function DraftInput({ value, onCommit, ...props }: Omit<ComponentProps<typeof Input>, 'value' | 'onChange' | 'onBlur' | 'onKeyDown'> & { value: string; onCommit: (value: string) => void }) {
	const [draft, setDraft] = useState(value);
	useEffect(() => setDraft(value), [value]);
	return (
		<Input
			{...props}
			value={draft}
			onChange={(event) => setDraft(event.target.value)}
			onBlur={() => {
				if (draft !== value) onCommit(draft);
			}}
			onKeyDown={(event) => {
				if (event.key === 'Enter') event.currentTarget.blur();
			}}
		/>
	);
}

/** Nombre appliqué en quittant le champ. Une saisie hors limites revient à la dernière valeur valable. */
export function DraftNumber({ value, onCommit, min, max, ...props }: Omit<ComponentProps<typeof Input>, 'value' | 'onChange' | 'onBlur' | 'onKeyDown' | 'min' | 'max' | 'type'> & { value: number; min?: number; max?: number; onCommit: (value: number) => void }) {
	const [draft, setDraft] = useState(String(value));
	useEffect(() => setDraft(String(value)), [value]);
	return (
		<Input
			{...props}
			type="number"
			min={min}
			max={max}
			value={draft}
			onChange={(event) => setDraft(event.target.value)}
			onBlur={() => {
				const next = Number(draft);
				const invalid = draft.trim() === '' || !Number.isFinite(next) || (min !== undefined && next < min) || (max !== undefined && next > max);
				if (invalid) setDraft(String(value));
				else if (next !== value) onCommit(next);
			}}
			onKeyDown={(event) => {
				if (event.key === 'Enter') event.currentTarget.blur();
			}}
		/>
	);
}

export function DraftTextarea({ value, onCommit, ...props }: Omit<ComponentProps<typeof Textarea>, 'value' | 'onChange' | 'onBlur'> & { value: string; onCommit: (value: string) => void }) {
	const [draft, setDraft] = useState(value);
	useEffect(() => setDraft(value), [value]);
	return (
		<Textarea
			{...props}
			value={draft}
			onChange={(event) => setDraft(event.target.value)}
			onBlur={() => {
				if (draft !== value) onCommit(draft);
			}}
		/>
	);
}

export function CopyButton({ value, label }: { value: string; label: string }) {
	const [copied, setCopied] = useState(false);
	return (
		<Button
			variant="ghost"
			size="icon-sm"
			aria-label={label}
			onClick={() =>
				void navigator.clipboard.writeText(value).then(() => {
					setCopied(true);
					setTimeout(() => setCopied(false), 1500);
				})
			}
		>
			{copied ? <Check className="size-3.5 text-success" /> : <Copy className="size-3.5" />}
		</Button>
	);
}

/** Liste des scènes : choisir une scène lance l'action, et la liste revient à son libellé. */
export function ScenePicker({ label, onPick, className = 'w-48' }: { label: string; onPick: (scene: string) => void; className?: string }) {
	const { data } = useRpc<{ scenes: string[] } | null>('dashboard.snapshot');
	const [resetKey, setResetKey] = useState(0);
	if (!data?.scenes.length) return null;
	return (
		<SimpleSelect
			key={resetKey}
			label={label}
			className={className}
			value=""
			placeholder="Ajouter à une scène"
			options={data.scenes.map((scene) => ({ value: scene, label: scene }))}
			onChange={(scene) => {
				setResetKey((current) => current + 1);
				onPick(scene);
			}}
		/>
	);
}

/** Modèles Claude proposés dans les réglages. */
export const CLAUDE_MODELS = [
	{ value: 'claude-opus-5-5', label: 'Claude Opus 5.5 (par défaut)' },
	{ value: 'claude-sonnet-5-5', label: 'Claude Sonnet 5.5' },
	{ value: 'claude-haiku-5-5', label: 'Claude Haiku 5.5 (le plus économique)' },
	{ value: 'claude-fable-5-1', label: 'Claude Fable 5.1 (le plus puissant)' },
];

export const PERMISSIONS = [
	{ value: 'everyone', label: 'Tout le monde' },
	{ value: 'subscriber', label: 'Abonnés' },
	{ value: 'vip', label: 'VIP' },
	{ value: 'moderator', label: 'Modérateurs' },
	{ value: 'broadcaster', label: 'Streamer' },
];
