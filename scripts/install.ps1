# Installe OBSControl, version native, pour l'utilisateur courant.
#
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1              installe ou met à jour
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -Uninstall   désinstalle
#
# L'installation :
#   1. remplace l'ancienne version Electron si elle est là (réglages, comptes et médias sont gardés) ;
#   2. copie l'application dans %LOCALAPPDATA%\Programs\OBSControl, avec son raccourci ;
#   3. installe le plugin natif dans OBS (OBS doit être fermé) ;
#   4. enregistre le serveur MCP dans Claude Code ;
#   5. ouvre l'application. Ensuite, elle démarre toute seule et sans fenêtre avec OBS.
#
# -TestRoot <dossier> (développement) : tout est fait dans ce dossier, rien ne touche à l'installation réelle.
param([switch]$Uninstall, [string]$TestRoot)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($TestRoot) {
	$TestRoot = [IO.Path]::GetFullPath($TestRoot)
	$env:ProgramData = Join-Path $TestRoot 'ProgramData'
	$env:OBSCONTROL_DATA_DIR = Join-Path $TestRoot 'data'
	$installDir = Join-Path $TestRoot 'Programs\OBSControl'
	$startMenuLink = Join-Path $TestRoot 'StartMenu\OBSControl.lnk'
	$desktopLink = Join-Path $TestRoot 'Desktop\OBSControl.lnk'
	$uninstallKey = 'HKCU:\Software\OBSControl-InstallTest'
	$dataDir = $env:OBSCONTROL_DATA_DIR
	New-Item -ItemType Directory -Force -Path (Split-Path $startMenuLink), $env:ProgramData | Out-Null
} else {
	$installDir = Join-Path $env:LOCALAPPDATA 'Programs\OBSControl'
	$startMenuLink = Join-Path ([Environment]::GetFolderPath('Programs')) 'OBSControl.lnk'
	$desktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) 'OBSControl.lnk'
	$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OBSControl'
	$dataDir = Join-Path $env:APPDATA 'OBSControl'
}
$exe = Join-Path $installDir 'obscontrol.exe'
$pluginTarget = Join-Path $env:ProgramData 'obs-studio\plugins\obs-control'

function Write-Step([string]$text) { Write-Host ''; Write-Host "  $text" -ForegroundColor Yellow }
function Write-Detail([string]$text) { Write-Host "    $text" -ForegroundColor Gray }
function Stop-Install([string]$text) { Write-Host ''; Write-Host "  $text" -ForegroundColor Red; Write-Host ''; exit 1 }

# Tous les processus lancés depuis le dossier d'installation : l'application, et les serveurs MCP
# que Claude Code a ouverts. Ils verrouillent leurs fichiers.
function Stop-Installed {
	$prefix = $installDir.TrimEnd('\') + '\'
	$running = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) })
	foreach ($process in $running) { Stop-Process -Id $process.ProcessId -Force -ErrorAction SilentlyContinue }
	if ($running.Count -gt 0) {
		Start-Sleep -Milliseconds 800
		Write-Detail "$($running.Count) processus arrêté(s), dont les serveurs MCP des sessions Claude Code ouvertes : relance-les ensuite."
	}
}

# Lance l'application installée pour une action ponctuelle, sans interface.
function Invoke-App([string]$argument) {
	$errorFile = [IO.Path]::GetTempFileName()
	try {
		$process = Start-Process -FilePath $exe -ArgumentList $argument -Wait -PassThru -RedirectStandardError $errorFile -WindowStyle Hidden
		return @{ ok = ($process.ExitCode -eq 0); message = (Get-Content $errorFile -Raw -Encoding UTF8) }
	} finally {
		Remove-Item $errorFile -Force -ErrorAction SilentlyContinue
	}
}

Write-Host ''
Write-Host '  OBSControl' -ForegroundColor White

if (Get-Process obs64 -ErrorAction SilentlyContinue) {
	Stop-Install "Ferme OBS, puis relance cette commande : OBS verrouille le fichier du plugin."
}

if ($Uninstall) {
	Write-Step 'Désinstallation'
	Stop-Installed
	if (-not $TestRoot -and (Test-Path $exe) -and (Get-Command claude -ErrorAction SilentlyContinue)) {
		& claude mcp remove obscontrol --scope user *> $null
		Write-Detail 'Serveur MCP retiré de Claude Code.'
	}
	if (Test-Path $pluginTarget) { Remove-Item $pluginTarget -Recurse -Force; Write-Detail 'Plugin retiré d''OBS.' }
	$launch = Join-Path $dataDir 'launch.json'
	if (Test-Path $launch) { Remove-Item $launch -Force }
	foreach ($link in $startMenuLink, $desktopLink) { if (Test-Path $link) { Remove-Item $link -Force } }
	if (Test-Path $uninstallKey) { Remove-Item $uninstallKey -Recurse -Force }
	if (Test-Path $installDir) { Remove-Item $installDir -Recurse -Force }
	Write-Detail "Application supprimée. Tes réglages restent dans $dataDir."
	Write-Host ''
	exit 0
}

# Les fichiers à installer : les plus récents compilés dans le dépôt, sinon on compile.
$builds = @('target\release', 'target\main\release') | ForEach-Object { Join-Path $root $_ } | Where-Object {
	(Test-Path (Join-Path $_ 'obscontrol.exe')) -and (Test-Path (Join-Path $_ 'obscontrol-mcp.exe'))
}
$bin = $builds | Sort-Object { (Get-Item (Join-Path $_ 'obscontrol.exe')).LastWriteTime } -Descending | Select-Object -First 1
if (-not $bin) {
	Write-Step 'Compilation (quelques minutes la première fois)'
	if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { Stop-Install 'Rust est introuvable : installe-le depuis https://rustup.rs, puis relance.' }
	& cargo build --release -p obscontrol -p obscontrol-mcp --manifest-path (Join-Path $root 'Cargo.toml')
	if ($LASTEXITCODE -ne 0) { Stop-Install 'La compilation a échoué.' }
	$bin = Join-Path $root 'target\release'
}
$pluginDist = Join-Path $root 'plugin\dist\obs-control'
if (-not (Test-Path (Join-Path $pluginDist 'bin\64bit\obs-control.dll'))) {
	Write-Step 'Compilation du plugin natif'
	& node (Join-Path $root 'plugin\build.mjs')
	if ($LASTEXITCODE -ne 0) { Stop-Install 'La compilation du plugin a échoué : il faut Node 22 et les outils C++ de Visual Studio.' }
}

# 1. L'ancienne version Electron, installée au même endroit.
$hadDesktopLink = Test-Path $desktopLink
$electronUninstaller = Join-Path $installDir 'Uninstall OBSControl.exe'
if (Test-Path $electronUninstaller) {
	Write-Step 'Remplacement de la version Electron'
	Stop-Installed
	Start-Process -FilePath $electronUninstaller -ArgumentList '/S' -Wait
	# Le désinstalleur se relance depuis un dossier temporaire : on attend qu'il ait fini.
	for ($i = 0; $i -lt 120 -and (Test-Path $electronUninstaller); $i++) { Start-Sleep -Milliseconds 500 }
	if (Test-Path $electronUninstaller) { Stop-Install 'La désinstallation de la version Electron ne s''est pas terminée.' }
	Write-Detail "Désinstallée. Tes réglages, comptes et médias restent dans $dataDir."
}

# 2. L'application.
Write-Step 'Installation de l''application'
Stop-Installed
New-Item -ItemType Directory -Force -Path $installDir | Out-Null
Copy-Item (Join-Path $bin 'obscontrol.exe'), (Join-Path $bin 'obscontrol-mcp.exe') -Destination $installDir -Force
$pluginCopy = Join-Path $installDir 'plugin\obs-control'
if (Test-Path $pluginCopy) { Remove-Item $pluginCopy -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Split-Path $pluginCopy) | Out-Null
Copy-Item $pluginDist -Destination $pluginCopy -Recurse -Force
Copy-Item $PSCommandPath -Destination (Join-Path $installDir 'install.ps1') -Force

$shell = New-Object -ComObject WScript.Shell
$links = @($startMenuLink)
if ($hadDesktopLink) { $links += $desktopLink }
foreach ($path in $links) {
	$link = $shell.CreateShortcut($path)
	$link.TargetPath = $exe
	$link.WorkingDirectory = $installDir
	$link.Description = 'Pilote OBS Studio avec Claude'
	$link.Save()
}

$version = (Get-Item $exe).VersionInfo.ProductVersion
New-Item -Path $uninstallKey -Force | Out-Null
$entry = @{
	DisplayName = 'OBSControl'
	DisplayVersion = $version
	Publisher = 'Pilote Production'
	DisplayIcon = $exe
	InstallLocation = $installDir
	UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$installDir\install.ps1`" -Uninstall"
}
foreach ($name in $entry.Keys) { Set-ItemProperty -Path $uninstallKey -Name $name -Value $entry[$name] }
Set-ItemProperty -Path $uninstallKey -Name NoModify -Value 1 -Type DWord
Set-ItemProperty -Path $uninstallKey -Name NoRepair -Value 1 -Type DWord
Write-Detail $installDir

# 3. Le plugin dans OBS.
Write-Step 'Installation du plugin dans OBS'
$result = Invoke-App '--install-plugin'
if (-not $result.ok) { Stop-Install "Plugin non installé : $("$($result.message)".Trim())" }
Write-Detail $pluginTarget

# 4. Claude Code.
Write-Step 'Enregistrement dans Claude Code'
if ($TestRoot) {
	Write-Detail 'Ignoré en mode test : ta configuration de Claude Code ne change pas.'
} else {
	$result = Invoke-App '--register-claude-code'
	if ($result.ok) {
		Write-Detail 'Serveur MCP enregistré pour tous tes projets.'
	} else {
		Write-Detail "Ignoré : $("$($result.message)".Trim())"
	}
}

# 5. Premier lancement : l'application écrit la commande qu'OBS utilisera pour la démarrer discrètement.
Write-Step 'Ouverture d''OBSControl'
if ($TestRoot) {
	# En test, la fenêtre s'ouvre hors de l'écran et aucun lien ne part vers le navigateur.
	$env:OBSCONTROL_E2E = '1'
	$env:OBSCONTROL_E2E_OFFSCREEN = '1'
}
Start-Process -FilePath $exe -WorkingDirectory $installDir
Write-Detail 'Au prochain lancement d''OBS, elle démarrera toute seule, sans fenêtre, dans la zone de notification.'
Write-Host ''
