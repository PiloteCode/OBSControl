// Palette de commandes (Ctrl+K) : aller à une page ou changer de scène sans la souris.
import { Clapperboard } from 'lucide-react';
import { useEffect } from 'react';
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from '@/components/ui/command';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { useAction, useRpc, call } from '@/lib/rpc';
import type { NavPage } from './sidebar';

export function CommandPalette({ pages, onNavigate, obsConnected, open, setOpen }: { pages: NavPage[]; onNavigate: (id: string) => void; obsConnected: boolean; open: boolean; setOpen: (open: boolean | ((current: boolean) => boolean)) => void }) {
	const { data } = useRpc<{ scenes: string[] } | null>('dashboard.snapshot', { enabled: open && obsConnected });
	const { run } = useAction(['dashboard.snapshot']);

	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			if (event.key.toLowerCase() === 'k' && (event.ctrlKey || event.metaKey)) {
				event.preventDefault();
				setOpen((current) => !current);
			}
		};
		window.addEventListener('keydown', onKey);
		return () => window.removeEventListener('keydown', onKey);
	}, [setOpen]);

	const choose = (action: () => void) => {
		setOpen(false);
		action();
	};

	return (
		<Dialog open={open} onOpenChange={setOpen}>
			<DialogContent showClose={false} aria-describedby={undefined} className="top-[18%] max-w-xl translate-y-0 gap-0 overflow-hidden p-0">
				<DialogTitle className="sr-only">Palette de commandes</DialogTitle>
				<Command>
			<CommandInput placeholder="Aller à une page, changer de scène..." />
			<CommandList>
				<CommandEmpty>Aucun résultat.</CommandEmpty>
				<CommandGroup heading="Pages">
					{pages.map(({ id, label, icon: Icon }) => (
						<CommandItem key={id} value={`page ${label}`} onSelect={() => choose(() => onNavigate(id))}>
							<Icon className="size-4" strokeWidth={1.75} />
							{label}
						</CommandItem>
					))}
				</CommandGroup>
				{!!data?.scenes.length && (
					<CommandGroup heading="Scènes">
						{data.scenes.map((scene) => (
							<CommandItem key={scene} value={`scene ${scene}`} onSelect={() => choose(() => void run(() => call('obs.setScene', { scene })))}>
								<Clapperboard className="size-4" strokeWidth={1.75} />
								{scene}
							</CommandItem>
						))}
					</CommandGroup>
				)}
			</CommandList>
				</Command>
			</DialogContent>
		</Dialog>
	);
}
