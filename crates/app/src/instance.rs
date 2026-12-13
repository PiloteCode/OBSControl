// Une seule instance : relancer l'application ramène la fenêtre de celle qui tourne déjà.
// Et lancement discret : démarrée par OBS, l'application reste dans la zone de notification.
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows::core::HSTRING;

use crate::winutil;

/// Noms propres au dossier de données : une copie de test ne gêne jamais l'application réelle.
fn names(data_dir: &Path) -> (HSTRING, HSTRING) {
    // Même dossier, même nom, quelle que soit l'écriture du chemin (C:/x ou c:\x\).
    let normalized = data_dir.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in normalized.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (HSTRING::from(format!("Local\\OBSControl-{hash:016x}")), HSTRING::from(format!("Local\\OBSControl-{hash:016x}-show")))
}

pub struct Instance {
    mutex: HANDLE,
    show_event: HANDLE,
}

// Les poignées Windows sont utilisables depuis n'importe quel fil.
unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

pub enum Acquired {
    First(Instance),
    /// Une autre instance tourne déjà.
    Existing,
}

pub fn acquire(data_dir: &Path) -> Acquired {
    let (mutex_name, event_name) = names(data_dir);
    unsafe {
        let mutex = match CreateMutexW(None, true, &mutex_name) {
            Ok(handle) => handle,
            Err(_) => return Acquired::Existing,
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return Acquired::Existing;
        }
        let show_event = CreateEventW(None, false, false, &event_name).unwrap_or_default();
        Acquired::First(Instance { mutex, show_event })
    }
}

/// Demande à l'instance déjà lancée d'afficher sa fenêtre.
pub fn signal_show(data_dir: &Path) {
    let (_, event_name) = names(data_dir);
    unsafe {
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &event_name) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

impl Instance {
    /// Appelle `on_show` chaque fois qu'une autre instance demande la fenêtre.
    pub fn listen(&self, on_show: impl Fn() + Send + 'static) {
        let event = self.show_event.0 as usize;
        if event == 0 {
            return;
        }
        std::thread::spawn(move || {
            loop {
                let result = unsafe { WaitForSingleObject(HANDLE(event as *mut _), INFINITE) };
                if result.0 != 0 {
                    break;
                }
                on_show();
            }
        });
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.show_event);
            let _ = CloseHandle(self.mutex);
        }
    }
}

/// Une version plus ancienne du plugin lance l'application sans le dire : on reconnaît alors
/// un lancement par OBS dans la minute qui suit son démarrage.
const OBS_STARTUP_WINDOW_SECS: f64 = 90.0;

/// Vrai si l'application doit démarrer sans fenêtre, dans la zone de notification.
pub fn should_start_hidden(args: &[String]) -> bool {
    if args.iter().any(|arg| arg == "--show") {
        return false;
    }
    if args.iter().any(|arg| arg == "--background" || arg == "--obs-startup") {
        return true;
    }
    let me = std::process::id();
    let all = winutil::processes();
    let Some(parent) = all.iter().find(|p| p.pid == me).map(|p| p.parent) else {
        return false;
    };
    let launched_by_obs = all.iter().any(|p| p.pid == parent && p.name.eq_ignore_ascii_case("obs64.exe"));
    launched_by_obs && winutil::process_age_secs(parent).is_some_and(|age| age < OBS_STARTUP_WINDOW_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meme_nom_quelle_que_soit_l_ecriture_du_chemin() {
        let a = names(Path::new("C:/Users/x/AppData/Roaming/OBSControl"));
        let b = names(Path::new("c:\\users\\X\\AppData\\Roaming\\OBSControl\\"));
        assert_eq!(a.0, b.0);
    }
}
