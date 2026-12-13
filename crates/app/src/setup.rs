// Installation : détection d'OBS, plugin natif, serveur WebSocket, enregistrement du serveur MCP,
// et lancement avec OBS (discret : l'application démarre dans la zone de notification).
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use obscontrol_obs::discover_endpoint;
use obscontrol_obs::paths::{app_data_dir, obs_websocket_config_path, roaming_dir, user_home};

use crate::store::write_atomic;
use crate::winutil;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Les tests pilotés ne doivent jamais toucher à la configuration réelle de l'utilisateur.
fn refuse_during_tests() -> anyhow::Result<()> {
    if std::env::var("OBSCONTROL_E2E").as_deref() == Ok("1") {
        anyhow::bail!("Action désactivée pendant les tests automatisés.");
    }
    Ok(())
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."))
}

pub fn plugin_target() -> PathBuf {
    let program_data = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\ProgramData"));
    program_data.join("obs-studio").join("plugins").join("obs-control")
}

fn plugin_dll(dir: &Path) -> PathBuf {
    dir.join("bin").join("64bit").join("obs-control.dll")
}

/// Le plugin livré avec l'application, ou celui compilé dans le dépôt en développement.
pub fn plugin_source() -> Option<PathBuf> {
    let beside = exe_dir().join("plugin").join("obs-control");
    if plugin_dll(&beside).is_file() {
        return Some(beside);
    }
    exe_dir().ancestors().map(|dir| dir.join("plugin").join("dist").join("obs-control")).find(|dir| plugin_dll(dir).is_file())
}

pub fn mcp_server_path() -> PathBuf {
    exe_dir().join("obscontrol-mcp.exe")
}

pub fn find_obs_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OBS_DIR").map(PathBuf::from),
        Some(std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Program Files")).join("obs-studio")),
    ];
    candidates.into_iter().flatten().find(|dir| dir.join("bin").join("64bit").join("obs64.exe").is_file())
}

pub fn find_claude_cli() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Command::new("where.exe")
        .arg("claude")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).lines().map(|line| PathBuf::from(line.trim())).collect())
        .unwrap_or_default();
    candidates.push(user_home().join(".local").join("bin").join("claude.exe"));
    // Il faut un véritable .exe : sans shell, les scripts .cmd ne se lancent pas.
    candidates.into_iter().find(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && path.is_file())
}

fn claude_desktop_config_path() -> PathBuf {
    roaming_dir().join("Claude").join("claude_desktop_config.json")
}

fn registered_command(config: &Path) -> Option<String> {
    let text = std::fs::read_to_string(config).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let server = value.get("mcpServers")?.get("obscontrol")?;
    Some(server.get("command").and_then(Value::as_str).unwrap_or_default().to_string())
}

fn same_path(a: &str, b: &Path) -> bool {
    Path::new(a).to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

pub struct SetupStatus {
    pub obs_installed: bool,
    pub obs_version: Option<String>,
    pub obs_running: bool,
    pub plugin_installed: bool,
    pub plugin_available: bool,
    pub plugin_loaded: Option<bool>,
    pub ws_enabled: Option<bool>,
    pub ws_port: Option<u16>,
    /// ok : enregistré avec cette version ; old : enregistré avec une autre ; none : absent.
    pub claude_code: &'static str,
    pub claude_cli: bool,
    pub claude_desktop: bool,
}

pub fn status(plugin_loaded: Option<bool>, connected: bool) -> SetupStatus {
    let obs_dir = find_obs_dir();
    let endpoint = discover_endpoint();
    let mcp = mcp_server_path();
    let claude_code = match registered_command(&user_home().join(".claude.json")) {
        Some(command) if same_path(&command, &mcp) => "ok",
        Some(_) => "old",
        None => "none",
    };
    SetupStatus {
        obs_installed: obs_dir.is_some(),
        obs_version: obs_dir.as_ref().and_then(|dir| winutil::file_version(&dir.join("bin").join("64bit").join("obs64.exe"))),
        obs_running: winutil::is_obs_running(),
        plugin_installed: plugin_dll(&plugin_target()).is_file(),
        plugin_available: plugin_source().is_some(),
        plugin_loaded,
        // Si l'application y est connectée, le serveur est forcément actif, quoi que dise le fichier.
        ws_enabled: if connected { Some(true) } else { endpoint.server_enabled },
        ws_port: endpoint.port(),
        claude_code,
        claude_cli: find_claude_cli().is_some(),
        claude_desktop: registered_command(&claude_desktop_config_path()).is_some_and(|command| same_path(&command, &mcp)),
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Copie le plugin dans le dossier des plugins d'OBS. OBS doit être fermé : il verrouille la DLL.
pub fn install_plugin() -> anyhow::Result<()> {
    refuse_during_tests()?;
    let source = plugin_source()
        .ok_or_else(|| anyhow::anyhow!("Plugin introuvable à côté de l'application. Compile-le avec « node plugin/build.mjs »."))?;
    if winutil::is_obs_running() {
        anyhow::bail!("Ferme OBS avant d'installer le plugin : il verrouille son fichier.");
    }
    let target = plugin_target();
    copy_dir(&source, &target).map_err(|error| anyhow::anyhow!("Copie impossible vers {} : {error}", target.display()))
}

/// Active le serveur WebSocket dans la configuration d'OBS. OBS réécrit ce fichier en se fermant :
/// le modifier pendant qu'il tourne serait sans effet.
pub fn enable_websocket() -> anyhow::Result<()> {
    refuse_during_tests()?;
    if winutil::is_obs_running() {
        anyhow::bail!(
            "OBS est ouvert : active le serveur toi-même dans Outils > Paramètres du serveur WebSocket > « Activer le serveur WebSocket »."
        );
    }
    let path = obs_websocket_config_path();
    let text = std::fs::read_to_string(&path).map_err(|_| {
        anyhow::anyhow!("Configuration d'obs-websocket introuvable : lance OBS une première fois, ou active le serveur dans Outils > Paramètres du serveur WebSocket.")
    })?;
    let mut config: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    std::fs::copy(&path, path.with_extension("json.obscontrol-backup"))?;
    config["server_enabled"] = Value::Bool(true);
    write_atomic(&path, serde_json::to_string_pretty(&config)?.as_bytes())?;
    Ok(())
}

/// Enregistre le serveur MCP dans Claude Code, pour tous les projets de l'utilisateur.
pub fn register_claude_code() -> anyhow::Result<()> {
    refuse_during_tests()?;
    let cli = find_claude_cli().ok_or_else(|| anyhow::anyhow!("Claude Code introuvable."))?;
    let mcp = mcp_server_path();
    if !mcp.is_file() {
        anyhow::bail!("Serveur MCP introuvable : {}", mcp.display());
    }
    let definition = json!({ "type": "stdio", "command": mcp.to_string_lossy(), "args": [], "env": {} }).to_string();
    let _ = Command::new(&cli).args(["mcp", "remove", "obscontrol", "--scope", "user"]).creation_flags(CREATE_NO_WINDOW).output();
    let output = Command::new(&cli)
        .args(["mcp", "add-json", "obscontrol", &definition, "--scope", "user"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !output.status.success() {
        anyhow::bail!("Claude Code a refusé l'enregistrement : {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

/// Ajoute le serveur MCP à Claude Desktop, sans toucher aux autres serveurs (avec sauvegarde).
pub fn register_claude_desktop() -> anyhow::Result<()> {
    refuse_during_tests()?;
    let path = claude_desktop_config_path();
    let mut config: Value = if path.is_file() {
        let text = std::fs::read_to_string(&path)?;
        let parsed = serde_json::from_str(&text)
            .map_err(|_| anyhow::anyhow!("Le fichier {} est illisible : corrige-le avant de relancer l'enregistrement.", path.display()))?;
        std::fs::copy(&path, path.with_extension("json.obscontrol-backup"))?;
        parsed
    } else {
        json!({})
    };
    if !config["mcpServers"].is_object() {
        config["mcpServers"] = json!({});
    }
    config["mcpServers"]["obscontrol"] = json!({ "command": mcp_server_path().to_string_lossy(), "args": [], "env": {} });
    write_atomic(&path, serde_json::to_string_pretty(&config)?.as_bytes())?;
    Ok(())
}

/// Indique à OBS comment lancer l'application (menu Outils et démarrage avec OBS).
/// `startupArgs` sert au démarrage avec OBS : l'application reste alors dans la zone de notification.
/// Les arguments sont des objets : obs_data ne sait pas représenter un tableau de chaînes.
pub fn write_launch_config(launch_with_obs: bool) {
    let exe = std::env::current_exe().unwrap_or_default();
    let config = json!({
        "command": exe.to_string_lossy(),
        "args": [],
        "startupArgs": [{ "value": "--background" }],
        "cwd": exe_dir().to_string_lossy(),
        "launchWithObs": launch_with_obs,
    });
    let _ = write_atomic(&app_data_dir().join("launch.json"), config.to_string().as_bytes());
}
