// Écran de chargement : la forme se transforme en boucle pendant que l'application s'initialise,
// puis devient le logo, rejoint sa place dans la barre latérale, et l'interface s'ouvre depuis lui.
import { useEffect, useRef, useState } from 'react';
import { call } from '@/lib/rpc';
import { gsap, prefersReducedMotion, useGSAP } from '@/lib/motion';

const SHAPES = {
	dot: 'M50 26a24 24 0 1 1 0 48a24 24 0 1 1 0-48z',
	star: 'M50 6l12.9 26.2 28.9 4.2-20.9 20.4 4.9 28.8L50 74l-25.8 13.6 4.9-28.8L8.2 38.4l28.9-4.2z',
	diamond: 'M50 10L90 50 50 90 10 50z',
	// Mêmes proportions que le logo de la barre latérale : 28 px de côté, 8 px d'arrondi.
	square: 'M34.57 14h30.86a20.57 20.57 0 0 1 20.57 20.57v30.86a20.57 20.57 0 0 1-20.57 20.57H34.57a20.57 20.57 0 0 1-20.57-20.57V34.57a20.57 20.57 0 0 1 20.57-20.57z',
};

/** Le carré occupe 72 % de l'image : c'est lui qui doit coïncider avec le logo. */
const SQUARE_RATIO = 0.72;
/** Le logo reste visible au moins ce temps, pour que l'animation ne soit pas qu'un flash. */
const MIN_DISPLAY_MS = 1400;
/** Au-delà, l'application s'ouvre quand même : elle affichera ce qui manque. */
const OBS_WAIT_MS = 3000;
/** Quoi qu'il arrive à l'animation, l'écran de chargement ne bloque jamais l'application. */
const WATCHDOG_MS = 10_000;

// Chaque forme tourne jusqu'à un angle qui la laisse droite (étoile : multiples de 72°, losange : de 90°).
const LOOP = [
	{ shape: SHAPES.star, turn: 144 },
	{ shape: SHAPES.diamond, turn: 126 },
	{ shape: SHAPES.dot, turn: 90 },
];

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

async function waitForObs(onStatus: (text: string) => void): Promise<void> {
	onStatus('Connexion à OBS');
	const start = Date.now();
	while (Date.now() - start < OBS_WAIT_MS) {
		const connection = await call('obs.connection').catch(() => null);
		if (connection?.state === 'connected') {
			onStatus('OBS connecté');
			return;
		}
		// Laisse à la première tentative le temps de démarrer.
		if (connection?.state === 'disconnected' && Date.now() - start > 800) break;
		await sleep(120);
	}
	onStatus('OBS non détecté');
}

export function Splash({ appRef, onDone }: { appRef: React.RefObject<HTMLDivElement | null>; onDone: () => void }) {
	const root = useRef<HTMLDivElement>(null);
	const ready = useRef(false);
	const [status, setStatus] = useState('Chargement');

	useEffect(() => {
		void Promise.all([waitForObs(setStatus), sleep(MIN_DISPLAY_MS)]).then(() => {
			ready.current = true;
		});
		const watchdog = setTimeout(() => {
			if (appRef.current) gsap.set(appRef.current, { clearProps: 'clipPath' });
			onDone();
		}, WATCHDOG_MS);
		return () => clearTimeout(watchdog);
		// eslint-disable-next-line react-hooks/exhaustive-deps
	}, []);

	useGSAP(
		() => {
			const app = appRef.current;
			if (!app) return;

			if (prefersReducedMotion()) {
				const wait = setInterval(() => {
					if (!ready.current) return;
					clearInterval(wait);
					gsap.to('[data-splash-layer]', { autoAlpha: 0, duration: 0.15, onComplete: onDone });
				}, 100);
				return () => clearInterval(wait);
			}

			gsap.set(app, { clipPath: 'circle(0px at 0px 0px)' });
			gsap.from('[data-splash-mark]', { scale: 0.6, autoAlpha: 0, duration: 0.45, ease: 'power3.out' });

			let angle = 0;

			const open = () => {
				const target = document.querySelector<HTMLElement>('[data-brand-mark]');
				const content = document.querySelector<HTMLElement>('[data-app-content]');
				const mark = root.current?.querySelector<SVGElement>('[data-splash-mark]');
				if (!target || !mark) {
					gsap.set(app, { clearProps: 'clipPath' });
					onDone();
					return;
				}
				const to = target.getBoundingClientRect();
				const from = mark.getBoundingClientRect();
				const centerX = to.left + to.width / 2;
				const centerY = to.top + to.height / 2;
				const radius = Math.hypot(window.innerWidth, window.innerHeight);

				gsap
					.timeline({
						onComplete: () => {
							gsap.set(app, { clearProps: 'clipPath' });
							onDone();
						},
					})
					.to('[data-splash-shape]', { morphSVG: SHAPES.square, rotation: Math.ceil(angle / 90) * 90 + 90, svgOrigin: '50 50', duration: 0.45, ease: 'power3.inOut' })
					.to('[data-splash-glyph]', { autoAlpha: 1, duration: 0.25, ease: 'power2.out' }, '-=0.2')
					.to('[data-splash-status]', { autoAlpha: 0, duration: 0.2 }, '<')
					.to(mark, { x: centerX - (from.left + from.width / 2), y: centerY - (from.top + from.height / 2), scale: to.width / (from.width * SQUARE_RATIO), duration: 0.6, ease: 'power3.inOut' }, '+=0.08')
					// L'interface s'ouvre depuis le logo au moment où la forme s'y pose.
					.fromTo(app, { clipPath: `circle(0px at ${centerX}px ${centerY}px)` }, { clipPath: `circle(${radius}px at ${centerX}px ${centerY}px)`, duration: 0.6, ease: 'power3.inOut' }, '-=0.08')
					.from(content, { y: 12, duration: 0.5, ease: 'power3.out', clearProps: 'transform' }, '<0.15');
			};

			// Boucle : à la fin de chaque transformation, on regarde si l'application est prête.
			let step = 0;
			const next = () => {
				if (ready.current && step > 0) {
					open();
					return;
				}
				const { shape, turn } = LOOP[step % LOOP.length]!;
				step++;
				angle += turn;
				gsap.to('[data-splash-shape]', { morphSVG: shape, rotation: angle, svgOrigin: '50 50', duration: 0.5, delay: 0.06, ease: 'power2.inOut', onComplete: next });
			};
			next();
		},
		{ scope: root },
	);

	return (
		<div ref={root} className="contents" onClick={() => (ready.current = true)}>
			{/* Le fond passe sous l'interface qui s'ouvre, le logo animé reste au-dessus. */}
			<div data-splash-layer className="fixed inset-0 z-0 bg-background">
				<p data-splash-status role="status" className="absolute top-[calc(50%+84px)] w-full text-center font-mono text-xs tracking-wide text-subtle-foreground">
					{status}
				</p>
			</div>
			<div data-splash-layer className="pointer-events-none fixed inset-0 z-20 flex items-center justify-center">
				<svg data-splash-mark viewBox="0 0 100 100" className="size-32 overflow-visible" aria-hidden>
					<path data-splash-shape d={SHAPES.dot} fill="var(--brand)" />
					<g data-splash-glyph transform="translate(29.43 29.43) scale(1.714)" fill="none" stroke="var(--brand-foreground)" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" style={{ visibility: 'hidden', opacity: 0 }}>
						<path d="M16.247 7.761a6 6 0 0 1 0 8.478" />
						<path d="M19.075 4.933a10 10 0 0 1 0 14.134" />
						<path d="M4.925 19.067a10 10 0 0 1 0-14.134" />
						<path d="M7.753 16.239a6 6 0 0 1 0-8.478" />
						<circle cx="12" cy="12" r="2" />
					</g>
				</svg>
			</div>
		</div>
	);
}
