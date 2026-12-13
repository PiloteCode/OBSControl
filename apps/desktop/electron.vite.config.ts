import { resolve } from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, externalizeDepsPlugin } from 'electron-vite';

// Politique de sécurité de l'interface, à la construction seulement : le rechargement à chaud a besoin de scripts en ligne.
const contentSecurityPolicy = {
	name: 'obscontrol-csp',
	apply: 'build' as const,
	transformIndexHtml: (html: string) =>
		html.replace(
			'<head>',
			`<head><meta http-equiv="Content-Security-Policy" content="default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https://static-cdn.jtvnw.net; font-src 'self'; connect-src 'self'; frame-src http://127.0.0.1:*; media-src http://127.0.0.1:*; object-src 'none'; base-uri 'none'">`,
		),
};

export default defineConfig({
	main: {
		// Toutes les dépendances sont en développement : elles sont incluses dans le paquet, rien à résoudre à l'exécution.
		plugins: [externalizeDepsPlugin()],
		build: {
			outDir: 'out/main',
			lib: { entry: resolve(__dirname, 'src/main/index.ts'), formats: ['cjs'], fileName: () => 'index.cjs' },
		},
	},
	preload: {
		build: {
			outDir: 'out/preload',
			lib: { entry: resolve(__dirname, 'src/preload/index.ts'), formats: ['cjs'], fileName: () => 'index.cjs' },
		},
	},
	renderer: {
		root: resolve(__dirname, 'src/renderer'),
		plugins: [react(), tailwindcss(), contentSecurityPolicy],
		resolve: { alias: { '@': resolve(__dirname, 'src/renderer/src') } },
		build: {
			outDir: resolve(__dirname, 'out/renderer'),
			rollupOptions: { input: resolve(__dirname, 'src/renderer/index.html') },
		},
	},
});
