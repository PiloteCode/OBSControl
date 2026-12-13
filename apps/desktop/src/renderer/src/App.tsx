import { Bell, Bot, Cast, LayoutDashboard, MessageSquare, Settings } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { CommandPalette } from '@/components/shell/command-palette';
import { Sidebar, type NavPage } from '@/components/shell/sidebar';
import { Splash } from '@/components/shell/splash';
import { DURATION, EASE, gsap, prefersReducedMotion } from '@/lib/motion';
import { call, useBotStatus, useChannel } from '@/lib/rpc';
import { AlertsPage } from '@/pages/Alerts';
import { BotPage } from '@/pages/Bot';
import { ChatPage } from '@/pages/Chat';
import { Dashboard } from '@/pages/Dashboard';
import { Multistream } from '@/pages/Multistream';
import { SettingsPage } from '@/pages/Settings';

const PAGES: NavPage[] = [
	{ id: 'dashboard', label: 'Direct', icon: LayoutDashboard },
	{ id: 'multistream', label: 'Multistream', icon: Cast },
	{ id: 'alerts', label: 'Alertes et widgets', icon: Bell },
	{ id: 'bot', label: 'Bot Twitch', icon: Bot },
	{ id: 'chat', label: 'Claude', icon: MessageSquare },
	{ id: 'settings', label: 'Réglages', icon: Settings },
];

function useObsConnection() {
	const [connection, setConnection] = useState<{ state: string; error: string | null }>({ state: 'connecting', error: null });
	useEffect(() => {
		call('obs.connection').then(setConnection).catch(() => {});
	}, []);
	useChannel('obs:state', setConnection);
	return connection;
}

export function App() {
	const [page, setPage] = useState('dashboard');
	const [splash, setSplash] = useState(true);
	const [palette, setPalette] = useState(false);
	const connection = useObsConnection();
	const { data: botStatus } = useBotStatus();

	const shell = useRef<HTMLDivElement>(null);
	const content = useRef<HTMLDivElement>(null);
	const shownPage = useRef(page);

	// Courte apparition à chaque changement de page.
	useEffect(() => {
		if (shownPage.current === page || !content.current || prefersReducedMotion()) return;
		shownPage.current = page;
		gsap.fromTo(content.current, { autoAlpha: 0, y: 6 }, { autoAlpha: 1, y: 0, duration: DURATION.slow, ease: EASE, clearProps: 'transform,opacity,visibility' });
	}, [page]);

	return (
		<>
			<div ref={shell} className="relative z-10 grid h-full grid-cols-[216px_minmax(0,1fr)] bg-background">
				<Sidebar pages={PAGES} current={page} onNavigate={setPage} obsState={connection.state} botActive={!!botStatus?.chatConnected} onSearch={() => setPalette(true)} />

				<main className="relative min-h-0 min-w-0">
					{/* Bande de déplacement de la fenêtre : la barre de titre est masquée. */}
					<div className="window-drag absolute inset-x-0 top-0 z-10 h-9" />
					<div ref={content} data-app-content className="h-full">
						{/* Le chat reste monté pour conserver la conversation et recevoir les réponses en cours. */}
						<div className={page === 'chat' ? 'h-full' : 'hidden'}>
							<ChatPage active={page === 'chat'} onNavigate={setPage} />
						</div>
						{page === 'dashboard' && <Dashboard connection={connection} onNavigate={setPage} />}
						{page === 'multistream' && <Multistream connection={connection} onNavigate={setPage} />}
						{page === 'alerts' && <AlertsPage onNavigate={setPage} />}
						{page === 'bot' && <BotPage />}
						{page === 'settings' && <SettingsPage />}
					</div>
				</main>
			</div>
			{/* Après l'interface : le chargement a besoin de sa référence dès le montage. */}
			{splash && <Splash appRef={shell} onDone={() => setSplash(false)} />}
			<CommandPalette pages={PAGES} onNavigate={setPage} obsConnected={connection.state === 'connected'} open={palette} setOpen={setPalette} />
		</>
	);
}
