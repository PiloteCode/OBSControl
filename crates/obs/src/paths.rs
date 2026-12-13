// Dossiers de l'application et d'OBS. Les variables d'environnement servent aux tests,
// pour ne jamais toucher à la configuration réelle de l'utilisateur.
use std::env;
use std::path::PathBuf;

fn home_dir() -> PathBuf {
    env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// %APPDATA%
pub fn roaming_dir() -> PathBuf {
    env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
}

/// %LOCALAPPDATA%
pub fn local_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home_dir().join("AppData").join("Local"))
}

/// Dossier de configuration d'OBS (%APPDATA%\obs-studio).
pub fn obs_config_dir() -> PathBuf {
    env::var_os("OBSCONTROL_OBS_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| roaming_dir().join("obs-studio"))
}

/// Dossier de données d'OBSControl (%APPDATA%\OBSControl).
pub fn app_data_dir() -> PathBuf {
    env::var_os("OBSCONTROL_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| roaming_dir().join("OBSControl"))
}

pub fn obs_websocket_config_path() -> PathBuf {
    obs_config_dir().join("plugin_config").join("obs-websocket").join("config.json")
}

/// Port et jeton du serveur local de l'application, lus par le serveur MCP.
pub fn local_api_info_path() -> PathBuf {
    app_data_dir().join("local-api.json")
}

/// Dossier personnel de l'utilisateur.
pub fn user_home() -> PathBuf {
    home_dir()
}
