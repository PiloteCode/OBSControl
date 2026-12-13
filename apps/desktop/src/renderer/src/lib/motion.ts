import { useGSAP } from '@gsap/react';
import gsap from 'gsap';
import { MorphSVGPlugin } from 'gsap/MorphSVGPlugin';

// GSAP sert au chargement, aux transitions de page et aux micro-interactions : durées courtes,
// jamais bloquantes, et désactivées avec prefers-reduced-motion.

gsap.registerPlugin(useGSAP, MorphSVGPlugin);

export const DURATION = { fast: 0.15, base: 0.2, slow: 0.25 } as const;
export const EASE = 'power2.out';

export function prefersReducedMotion(): boolean {
	return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

export { gsap, useGSAP };
