#!/usr/bin/env node
// Compile le plugin natif avec MSVC, sans CMake ni SDK OBS préinstallé.
//
//   node plugin/build.mjs            compile vers plugin/dist/obs-control
//   OBS_DIR=...                      dossier d'OBS, si l'installation n'est pas détectée
//
// Étapes : trouver MSVC et OBS -> récupérer les en-têtes de la même version d'OBS ->
// générer les bibliothèques d'import depuis les DLL installées -> compiler.
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = dirname(fileURLToPath(import.meta.url));
const buildDir = join(root, '.build');
const depsDir = join(root, '.deps');
const distDir = join(root, 'dist', 'obs-control');

function fail(message) {
	console.error(`\nÉchec : ${message}`);
	process.exit(1);
}

function findVisualStudio() {
	const vswhere = join(process.env['ProgramFiles(x86)'] ?? '', 'Microsoft Visual Studio', 'Installer', 'vswhere.exe');
	if (!existsSync(vswhere)) fail('Visual Studio introuvable. Installe les « Build Tools » avec la charge de travail C++.');
	const path = execFileSync(
		vswhere,
		['-products', '*', '-latest', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'],
		{ encoding: 'utf8' },
	).trim();
	if (!path) fail('Aucune installation de Visual Studio avec les outils C++ x64 n\'a été trouvée.');
	return join(path, 'VC', 'Auxiliary', 'Build', 'vcvars64.bat');
}

function findObs() {
	const candidates = [process.env.OBS_DIR, join(process.env.ProgramFiles ?? 'C:\\Program Files', 'obs-studio')].filter(Boolean);
	for (const dir of candidates) {
		if (existsSync(join(dir, 'bin', '64bit', 'obs64.exe'))) return dir;
	}
	fail('OBS Studio introuvable. Indique son dossier avec la variable OBS_DIR.');
}

function obsVersion(obsDir) {
	const exe = join(obsDir, 'bin', '64bit', 'obs64.exe');
	const version = execFileSync(
		'powershell.exe',
		['-NoProfile', '-Command', `(Get-Item -LiteralPath '${exe.replace(/'/g, "''")}').VersionInfo.ProductVersion`],
		{ encoding: 'utf8' },
	).trim();
	if (!/^\d+\.\d+\.\d+/.test(version)) fail(`Version d'OBS illisible : « ${version} »`);
	return version.match(/^\d+\.\d+\.\d+/)[0];
}

function ensureHeaders(version) {
	const dir = join(depsDir, `obs-studio-${version}`);
	if (existsSync(join(dir, 'libobs', 'obs.h'))) return dir;

	console.log(`Récupération des en-têtes d'OBS ${version}...`);
	mkdirSync(depsDir, { recursive: true });
	const git = (...args) => {
		const result = spawnSync('git', args, { stdio: ['ignore', 'ignore', 'pipe'], encoding: 'utf8' });
		if (result.status !== 0) fail(`git ${args[0]} a échoué : ${result.stderr}`);
	};
	git('clone', '--depth', '1', '--branch', version, '--filter=blob:none', '--sparse', 'https://github.com/obsproject/obs-studio.git', dir);
	git('-C', dir, 'sparse-checkout', 'set', 'libobs', 'frontend/api');
	return dir;
}

// Exécute une commande dans un environnement MSVC et rend sa sortie.
function msvc(vcvars, command, { capture = false } = {}) {
	const script = join(buildDir, 'run.cmd');
	// vcvars cherche vswhere dans le PATH : on lui ajoute son dossier pour éviter un message parasite.
	const installerDir = join(process.env['ProgramFiles(x86)'] ?? '', 'Microsoft Visual Studio', 'Installer');
	writeFileSync(
		script,
		`@echo off\r\nchcp 65001 >nul\r\nset "PATH=${installerDir};%PATH%"\r\ncall "${vcvars}" >nul\r\nif errorlevel 1 exit /b 1\r\n${command}\r\nexit /b %errorlevel%\r\n`,
	);
	const result = spawnSync('cmd.exe', ['/d', '/c', script], {
		cwd: buildDir,
		encoding: 'utf8',
		maxBuffer: 64 * 1024 * 1024,
		stdio: capture ? ['ignore', 'pipe', 'inherit'] : 'inherit',
	});
	if (result.status !== 0) fail(`commande MSVC en échec : ${command.split(' ')[0]}`);
	return result.stdout ?? '';
}

// Génère une bibliothèque d'import à partir des exports réels de la DLL installée.
function createImportLib(vcvars, dllPath, name) {
	const output = msvc(vcvars, `dumpbin /nologo /exports "${dllPath}"`, { capture: true });
	const exportsList = [];
	let inTable = false;
	for (const line of output.split(/\r?\n/)) {
		if (/^\s*ordinal\s+hint\s+RVA\s+name/.test(line)) {
			inTable = true;
			continue;
		}
		if (!inTable) continue;
		if (/^\s*Summary/.test(line)) break;
		const match = line.match(/^\s*\d+\s+[0-9A-F]+\s+[0-9A-F]+\s+(\S+)/);
		if (match) exportsList.push(match[1]);
	}
	if (exportsList.length === 0) fail(`aucun export trouvé dans ${dllPath}`);

	const defPath = join(buildDir, `${name}.def`);
	writeFileSync(defPath, `LIBRARY ${name}\r\nEXPORTS\r\n${exportsList.map((symbol) => `  ${symbol}`).join('\r\n')}\r\n`);
	msvc(vcvars, `lib /nologo /def:"${defPath}" /machine:x64 /out:"${join(buildDir, `${name}.lib`)}"`);
	return exportsList.length;
}

const vcvars = findVisualStudio();
const obsDir = findObs();
const version = obsVersion(obsDir);
console.log(`OBS ${version} : ${obsDir}`);

const headers = ensureHeaders(version);

rmSync(buildDir, { recursive: true, force: true });
mkdirSync(buildDir, { recursive: true });

for (const name of ['obs', 'obs-frontend-api']) {
	const count = createImportLib(vcvars, join(obsDir, 'bin', '64bit', `${name}.dll`), name);
	console.log(`Bibliothèque d'import ${name}.lib : ${count} symboles`);
}

const sources = readdirSync(join(root, 'src'))
	.filter((file) => file.endsWith('.cpp'))
	.map((file) => `"${join(root, 'src', file)}"`)
	.join(' ');

const includes = [join(headers, 'libobs'), join(headers, 'frontend', 'api'), join(root, 'third_party')]
	.map((dir) => `/I"${dir}"`)
	.join(' ');

const flags = '/nologo /std:c++17 /utf-8 /EHsc /O2 /MD /W3 /permissive- /DNOMINMAX /D_CRT_SECURE_NO_WARNINGS /Zc:__cplusplus';
const libs = 'obs.lib obs-frontend-api.lib crypt32.lib ole32.lib user32.lib advapi32.lib';

console.log('Compilation...');
msvc(vcvars, `cl ${flags} /LD ${includes} ${sources} /Fe:obs-control.dll /link /LIBPATH:"${buildDir}" ${libs}`);

rmSync(distDir, { recursive: true, force: true });
mkdirSync(join(distDir, 'bin', '64bit'), { recursive: true });
mkdirSync(join(distDir, 'data', 'locale'), { recursive: true });
copyFileSync(join(buildDir, 'obs-control.dll'), join(distDir, 'bin', '64bit', 'obs-control.dll'));
for (const file of readdirSync(join(root, 'data', 'locale'))) {
	copyFileSync(join(root, 'data', 'locale', file), join(distDir, 'data', 'locale', file));
}

console.log(`\nPlugin compilé : ${distDir}`);
