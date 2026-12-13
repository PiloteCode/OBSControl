import { Radio, Search, type LucideIcon } from 'lucide-react';
import { StatusDot } from '@/components/common';
import { cn } from '@/lib/utils';

export interface NavPage {
	id: string;
	label: string;
	icon: LucideIcon;
}

export function Sidebar({
	pages,
	current,
	onNavigate,
	obsState,
	botActive,
	onSearch,
}: {
	pages: NavPage[];
	current: string;
	onNavigate: (id: string) => void;
	obsState: string;
	botActive: boolean;
	onSearch: () => void;
}) {
	return (
		<nav aria-label="Navigation principale" className="flex h-full flex-col border-r border-sidebar-border bg-sidebar text-sidebar-foreground">
			<div className="window-drag flex h-12 shrink-0 items-center gap-2.5 px-3.5 pt-1">
				<span data-brand-mark className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-brand text-brand-foreground">
					<Radio className="size-4" strokeWidth={2.4} />
				</span>
				<span className="text-sm font-semibold tracking-tight text-foreground">OBSControl</span>
			</div>

			<div className="flex flex-1 flex-col gap-0.5 px-2 pt-2">
				{pages.map(({ id, label, icon: Icon }) => (
					<button
						key={id}
						type="button"
						aria-current={current === id ? 'page' : undefined}
						onClick={() => onNavigate(id)}
						className={cn(
							'flex h-8 items-center gap-2.5 rounded-md px-2 text-[13px] outline-none transition-colors hover:bg-sidebar-accent hover:text-sidebar-accent-foreground focus-visible:ring-2 focus-visible:ring-ring',
							current === id && 'bg-sidebar-accent font-medium text-sidebar-accent-foreground',
						)}
					>
						<Icon className="size-4 shrink-0" strokeWidth={1.75} />
						<span className="truncate">{label}</span>
					</button>
				))}
			</div>

			<div className="flex flex-col gap-2 border-t border-sidebar-border p-3">
				<button type="button" onClick={onSearch} className="-mx-1 flex h-7 items-center justify-between rounded-md px-1 text-xs text-subtle-foreground outline-none transition-colors hover:bg-sidebar-accent hover:text-sidebar-accent-foreground focus-visible:ring-2 focus-visible:ring-ring">
					<span className="inline-flex items-center gap-1.5">
						<Search className="size-3" /> Recherche
					</span>
					<kbd className="rounded border border-border px-1 font-mono text-[10px]">Ctrl K</kbd>
				</button>
				<StatusDot tone={obsState === 'connected' ? 'ok' : obsState === 'connecting' ? 'warn' : 'danger'}>
					{obsState === 'connected' ? 'OBS connecté' : obsState === 'connecting' ? 'Connexion à OBS' : 'OBS absent'}
				</StatusDot>
				<StatusDot tone={botActive ? 'ok' : 'off'}>{botActive ? 'Bot actif' : 'Bot inactif'}</StatusDot>
			</div>
		</nav>
	);
}
