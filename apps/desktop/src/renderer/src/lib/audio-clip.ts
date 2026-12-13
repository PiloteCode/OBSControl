// Découpe d'une musique dans l'interface : décodage, forme d'onde, et passage choisi écrit en WAV.

export const MIN_CLIP_SEC = 0.5;
export const MAX_CLIP_SEC = 60;
export const DEFAULT_CLIP_SEC = 20;
/** Fondus aux bords du passage, pour éviter un claquement à la coupe. */
export const FADE_IN_SEC = 0.03;

export function fadeOutSeconds(length: number): number {
	return Math.min(0.5, length / 3);
}

/** Ce que l'on utilise d'un AudioBuffer : de quoi tester sans navigateur. */
export interface Samples {
	numberOfChannels: number;
	sampleRate: number;
	length: number;
	getChannelData(channel: number): Float32Array;
}

/** Décode un fichier audio, sans ouvrir de périphérique de sortie. */
export async function decodeAudio(data: ArrayBuffer): Promise<AudioBuffer> {
	return new OfflineAudioContext(2, 1, 48_000).decodeAudioData(data);
}

/** Niveau maximal de chaque tranche, de 0 à 1, pour dessiner la forme d'onde. */
export function peaks(buffer: Samples, bars: number): number[] {
	const channels = Array.from({ length: buffer.numberOfChannels }, (_, index) => buffer.getChannelData(index));
	const size = Math.max(1, Math.floor(buffer.length / bars));
	const result: number[] = [];
	for (let bar = 0; bar < bars; bar++) {
		let max = 0;
		const from = bar * size;
		const to = Math.min(buffer.length, from + size);
		// Un échantillon sur quatre suffit pour l'affichage.
		for (let index = from; index < to; index += 4) {
			for (const channel of channels) max = Math.max(max, Math.abs(channel[index] ?? 0));
		}
		result.push(Math.min(1, max));
	}
	return result;
}

/** Écrit le passage choisi en WAV 16 bits, avec un fondu bref au début et plus long à la fin. */
export function encodeWav(buffer: Samples, start: number, end: number): Uint8Array {
	const channels = Math.min(2, buffer.numberOfChannels);
	const rate = buffer.sampleRate;
	const first = Math.max(0, Math.floor(start * rate));
	const last = Math.min(buffer.length, Math.floor(end * rate));
	const frames = Math.max(0, last - first);
	const fadeIn = Math.max(1, Math.floor(FADE_IN_SEC * rate));
	const fadeOut = Math.max(1, Math.floor(fadeOutSeconds(frames / rate) * rate));
	const dataBytes = frames * channels * 2;
	const view = new DataView(new ArrayBuffer(44 + dataBytes));

	const text = (offset: number, value: string) => {
		for (let index = 0; index < value.length; index++) view.setUint8(offset + index, value.charCodeAt(index));
	};
	text(0, 'RIFF');
	view.setUint32(4, 36 + dataBytes, true);
	text(8, 'WAVE');
	text(12, 'fmt ');
	view.setUint32(16, 16, true);
	view.setUint16(20, 1, true); // PCM
	view.setUint16(22, channels, true);
	view.setUint32(24, rate, true);
	view.setUint32(28, rate * channels * 2, true);
	view.setUint16(32, channels * 2, true);
	view.setUint16(34, 16, true);
	text(36, 'data');
	view.setUint32(40, dataBytes, true);

	const sources = Array.from({ length: channels }, (_, index) => buffer.getChannelData(index));
	let offset = 44;
	for (let frame = 0; frame < frames; frame++) {
		const remaining = frames - 1 - frame;
		const gain = Math.min(1, frame / fadeIn, remaining / fadeOut);
		for (const source of sources) {
			const sample = Math.max(-1, Math.min(1, (source[first + frame] ?? 0) * gain));
			view.setInt16(offset, sample < 0 ? sample * 0x8000 : sample * 0x7fff, true);
			offset += 2;
		}
	}
	return new Uint8Array(view.buffer);
}
