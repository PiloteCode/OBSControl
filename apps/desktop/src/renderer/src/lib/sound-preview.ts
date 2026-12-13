// Écoute d'une musique depuis l'interface, une seule à la fois.
import { useCallback, useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import { call, errorText } from '@/lib/rpc';

export interface SoundPreview {
	/** Fichier en cours d'écoute. */
	playing: string | null;
	toggle(path: string, volume?: number): Promise<void>;
	setVolume(path: string, volume: number): void;
}

export function useSoundPreview(): SoundPreview {
	const [playing, setPlaying] = useState<string | null>(null);
	const current = useRef<{ path: string; audio: HTMLAudioElement } | null>(null);

	const stop = useCallback(() => {
		current.current?.audio.pause();
		current.current = null;
		setPlaying(null);
	}, []);

	useEffect(() => stop, [stop]);

	const toggle = useCallback(
		async (path: string, volume = 100) => {
			const same = current.current?.path === path;
			stop();
			if (same) return;
			try {
				const audio = new Audio(await call('media.preview', { path }));
				audio.volume = volume / 100;
				audio.onended = stop;
				audio.onplaying = () => setPlaying(path);
				audio.onerror = () => {
					toast.error('Ce fichier ne peut pas être lu.');
					stop();
				};
				current.current = { path, audio };
				await audio.play();
			} catch (error) {
				// Une écoute interrompue par la suivante n'est pas une erreur.
				if (error instanceof DOMException && error.name === 'AbortError') return;
				toast.error(errorText(error));
				stop();
			}
		},
		[stop],
	);

	const setVolume = useCallback((path: string, volume: number) => {
		if (current.current?.path === path) current.current.audio.volume = volume / 100;
	}, []);

	return { playing, toggle, setVolume };
}
