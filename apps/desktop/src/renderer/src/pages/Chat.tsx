import { Check, ChevronRight, CircleAlert, KeyRound, Loader2, MessageSquare, RotateCcw, Send, ShieldAlert, Square, X } from 'lucide-react';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { ChatEvent } from '../../../shared/types';
import { EmptyState, Notice, PageHeader, ToggleRow } from '@/components/common';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { call, errorText, useChannel } from '@/lib/rpc';

type Item =
	| { kind: 'user'; text: string }
	| { kind: 'assistant'; text: string }
	| { kind: 'tool'; id: string; title: string; name: string; input: unknown; risk: string; result?: { isError: boolean; text: string; image?: string } }
	| { kind: 'approval'; id: string; title: string; input: unknown; decided?: boolean }
	| { kind: 'error'; text: string };

const SUGGESTIONS = ['Fais-moi un point complet avant mon live', 'Montre-moi ce que voient les spectateurs', 'Pourquoi je perds des images ?', 'Crée un widget avec mes stars présentes'];

/** Rendu léger : blocs de code, code en ligne et gras. Tout reste du texte React, donc sans injection possible. */
function RichText({ text }: { text: string }) {
	return (
		<>
			{text.split(/```(?:\w*\n)?/).map((block, index) =>
				index % 2 === 1 ? (
					<pre key={index} className="my-1.5 overflow-x-auto rounded-md bg-background p-2.5 font-mono text-xs">
						{block.replace(/\n$/, '')}
					</pre>
				) : (
					<span key={index}>
						{block.split(/(`[^`\n]+`|\*\*[^*\n]+\*\*)/).map((part, partIndex): ReactNode => {
							if (part.startsWith('`') && part.endsWith('`') && part.length > 2)
								return (
									<code key={partIndex} className="rounded bg-accent px-1 py-0.5 font-mono text-xs">
										{part.slice(1, -1)}
									</code>
								);
							if (part.startsWith('**') && part.endsWith('**') && part.length > 4) return <b key={partIndex}>{part.slice(2, -2)}</b>;
							return part;
						})}
					</span>
				),
			)}
		</>
	);
}

function ToolCard({ item }: { item: Extract<Item, { kind: 'tool' }> }) {
	const state = !item.result ? 'pending' : item.result.isError ? 'error' : 'done';
	return (
		<details className="group w-full max-w-2xl self-start rounded-md border border-border bg-surface text-[13px]" open={state === 'error' || !!item.result?.image}>
			<summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-1.5 [&::-webkit-details-marker]:hidden">
				{state === 'pending' && <Loader2 className="size-3.5 animate-spin text-muted-foreground" aria-label="En cours" />}
				{state === 'done' && <Check className="size-3.5 text-success" aria-label="Terminé" />}
				{state === 'error' && <CircleAlert className="size-3.5 text-danger" aria-label="Échec" />}
				<span className="flex-1 truncate">{item.title}</span>
				<span className="font-mono text-xs text-subtle-foreground">{item.name}</span>
				<ChevronRight className="size-3.5 text-subtle-foreground transition-transform group-open:rotate-90" />
			</summary>
			<div className="flex flex-col gap-2 px-3 pb-2.5">
				{item.input != null && Object.keys(item.input as object).length > 0 && <pre className="max-h-52 overflow-auto rounded-md bg-background p-2 font-mono text-xs whitespace-pre-wrap text-muted-foreground">{JSON.stringify(item.input, null, 1)}</pre>}
				{item.result?.image && <img className="max-w-full rounded-md border border-border" src={item.result.image} alt="Capture renvoyée par OBS" />}
				{item.result?.text && !item.result.image && <pre className="max-h-52 overflow-auto rounded-md bg-background p-2 font-mono text-xs whitespace-pre-wrap text-muted-foreground">{item.result.text}</pre>}
			</div>
		</details>
	);
}

export function ChatPage({ active, onNavigate }: { active: boolean; onNavigate: (page: string) => void }) {
	const [items, setItems] = useState<Item[]>([]);
	const [input, setInput] = useState('');
	const [busy, setBusy] = useState(false);
	const [ready, setReady] = useState<boolean | null>(null);
	const [autonomy, setAutonomy] = useState<'ask' | 'auto'>('ask');
	const logRef = useRef<HTMLDivElement>(null);

	// La clé peut être ajoutée depuis les réglages pendant que cette page reste montée.
	useEffect(() => {
		const load = () =>
			call('chat.status')
				.then((status) => {
					setReady(status.ready);
					setAutonomy(status.autonomy);
					setBusy(status.busy);
				})
				.catch(() => {});
		void load();
		const timer = setInterval(load, 3000);
		return () => clearInterval(timer);
	}, []);

	useChannel('chat:event', (event: ChatEvent) => {
		setItems((current) => {
			const next = [...current];
			const last = next.at(-1);
			switch (event.type) {
				case 'text':
					if (last?.kind === 'assistant') next[next.length - 1] = { ...last, text: last.text + event.text };
					else next.push({ kind: 'assistant', text: event.text });
					return next;
				case 'tool_start':
					next.push({ kind: 'tool', id: event.id, title: event.title, name: event.name, input: event.input, risk: event.risk });
					return next;
				case 'tool_result':
					return next.map((item) => (item.kind === 'tool' && item.id === event.id ? { ...item, result: { isError: event.isError, text: event.text, image: event.image } } : item));
				case 'approval':
					next.push({ kind: 'approval', id: event.id, title: event.title, input: event.input });
					return next;
				case 'approval_done':
					return next.map((item) => (item.kind === 'approval' && item.id === event.id ? { ...item, decided: event.approved } : item));
				case 'error':
					next.push({ kind: 'error', text: event.message });
					return next;
				default:
					return current;
			}
		});
		if (event.type === 'status') setBusy(event.busy);
	});

	useEffect(() => {
		const element = logRef.current;
		if (element) element.scrollTop = element.scrollHeight;
	}, [items, busy, active]);

	const send = (text: string) => {
		const trimmed = text.trim();
		if (!trimmed || busy) return;
		setItems((current) => [...current, { kind: 'user', text: trimmed }]);
		setInput('');
		setBusy(true);
		call('chat.send', { text: trimmed }).catch((error) => {
			setItems((current) => [...current, { kind: 'error', text: errorText(error) }]);
			setBusy(false);
		});
	};

	const setAuto = (auto: boolean) => {
		const value = auto ? 'auto' : 'ask';
		setAutonomy(value);
		void call('settings.update', { chat: { autonomy: value } });
	};

	return (
		<div className="flex h-full flex-col px-7 pt-11 pb-5">
			<div className="mx-auto flex h-full min-h-0 w-full max-w-4xl flex-col">
				<PageHeader
					icon={MessageSquare}
					title="Claude"
					description="Claude voit la sortie d'OBS et peut tout régler : scènes, sources, audio, multistream, bot, widgets."
					actions={
						<>
							<ToggleRow checked={autonomy === 'auto'} onChange={setAuto} label={<span className="text-xs text-muted-foreground">Ne pas demander de validation</span>} />
							<Button
								variant="ghost"
								size="sm"
								onClick={() => {
									void call('chat.reset');
									setItems([]);
								}}
							>
								<RotateCcw className="size-3.5" /> Nouvelle conversation
							</Button>
						</>
					}
				/>

				<div ref={logRef} className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto pr-1" aria-live="polite">
					{ready === false && (
						<div className="my-auto">
							<EmptyState
								icon={KeyRound}
								title="Ce chat utilise une clé API Anthropic"
								description={
									<>
										Elle est facturée à l'usage. Sans clé, lance <code className="rounded bg-accent px-1 py-0.5 font-mono text-xs">claude</code> dans ton terminal : tu as les mêmes outils avec ton abonnement.
									</>
								}
								action={
									<Button variant="outline" onClick={() => onNavigate('settings')}>
										Ajouter une clé
									</Button>
								}
							/>
						</div>
					)}

					{items.length === 0 && ready && (
						<div className="my-auto flex flex-wrap justify-center gap-2">
							{SUGGESTIONS.map((suggestion) => (
								<Button key={suggestion} variant="outline" onClick={() => send(suggestion)}>
									{suggestion}
								</Button>
							))}
						</div>
					)}

					{items.map((item, index) => {
						switch (item.kind) {
							case 'user':
								return (
									<div key={index} className="max-w-[80%] self-end rounded-lg bg-secondary px-3 py-2 text-[13px] whitespace-pre-wrap">
										{item.text}
									</div>
								);
							case 'assistant':
								return (
									<div key={index} className="max-w-[85%] self-start px-1 text-[13px] leading-relaxed whitespace-pre-wrap" data-testid="assistant-message">
										<RichText text={item.text} />
									</div>
								);
							case 'tool':
								return <ToolCard key={item.id} item={item} />;
							case 'approval':
								return (
									<div key={item.id} className="flex w-full max-w-2xl flex-col gap-2 self-start rounded-md border border-warning/25 bg-warning/10 p-3" role="group" aria-label={`Validation : ${item.title}`}>
										<div className="flex items-center gap-2 text-[13px] font-medium text-warning">
											<ShieldAlert className="size-4" /> Claude veut : {item.title}
										</div>
										<pre className="max-h-36 overflow-auto font-mono text-xs whitespace-pre-wrap text-muted-foreground">{JSON.stringify(item.input, null, 1)}</pre>
										{item.decided === undefined ? (
											<div className="flex gap-2">
												<Button size="sm" onClick={() => void call('chat.respondApproval', { id: item.id, approved: true })}>
													<Check className="size-3.5" /> Autoriser
												</Button>
												<Button size="sm" variant="outline" onClick={() => void call('chat.respondApproval', { id: item.id, approved: false })}>
													<X className="size-3.5" /> Refuser
												</Button>
											</div>
										) : (
											<span className="text-xs text-muted-foreground">{item.decided ? 'Autorisé' : 'Refusé'}</span>
										)}
									</div>
								);
							case 'error':
								return (
									<Notice key={index} kind="danger">
										{item.text}
									</Notice>
								);
						}
					})}
					{busy && <Loader2 className="size-4 animate-spin self-start text-muted-foreground" aria-label="Claude répond" />}
				</div>

				<form
					className="mt-3 flex items-end gap-2"
					onSubmit={(event) => {
						event.preventDefault();
						send(input);
					}}
				>
					<Textarea
						rows={1}
						className="max-h-40 min-h-9 resize-none"
						value={input}
						disabled={ready === false}
						placeholder="Ex. : crée une scène « Pause » avec ma vidéo de pause en plein écran"
						aria-label="Message pour Claude"
						onChange={(event) => setInput(event.target.value)}
						onKeyDown={(event) => {
							if (event.key === 'Enter' && !event.shiftKey) {
								event.preventDefault();
								send(input);
							}
						}}
					/>
					{busy ? (
						<Button type="button" variant="outline" size="lg" onClick={() => void call('chat.stop')}>
							<Square className="size-3.5" /> Arrêter
						</Button>
					) : (
						<Button type="submit" size="lg" disabled={!input.trim() || !ready}>
							<Send className="size-3.5" /> Envoyer
						</Button>
					)}
				</form>
			</div>
		</div>
	);
}
