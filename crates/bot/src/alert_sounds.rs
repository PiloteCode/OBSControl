// Musiques des alertes : laquelle jouer pour qui, et quel fichier correspond à une clé de l'overlay.
// L'overlay ne reçoit qu'une clé : il ne connaît pas les chemins des musiques, et ne peut demander que celles configurées.
use crate::types::{AlertMedia, AlertRule, AlertSoundCue, BotEventType, BotSettings};

/// Limite de sécurité : le passage choisi fait au plus 60 s, une musique plus longue s'arrête en fondu.
pub const DEFAULT_SOUND_MAX_SEC: f64 = 60.0;

fn to_volume(percent: Option<f64>) -> f64 {
    percent.unwrap_or(100.0).clamp(0.0, 100.0) / 100.0
}

/// Musique d'une personne : la sienne si elle en a une, sinon celle de la règle.
pub fn sound_cue_for_rule(rule: &AlertRule, login: &str) -> Option<AlertSoundCue> {
    let max_sec = rule.sound_max_sec.unwrap_or(DEFAULT_SOUND_MAX_SEC);
    let normalized = login.to_lowercase();
    let personal = rule.personal_sounds.as_ref().and_then(|sounds| sounds.get(&normalized));
    if let Some(personal) = personal.filter(|sound| !sound.path.is_empty()) {
        return Some(AlertSoundCue { key: format!("sound:{}:{normalized}", rule.id), volume: to_volume(personal.volume), max_sec });
    }
    if rule.sound_path.as_deref().is_some_and(|path| !path.is_empty()) {
        return Some(AlertSoundCue { key: format!("sound:{}", rule.id), volume: to_volume(rule.sound_volume), max_sec });
    }
    None
}

pub fn sound_cue_for_event(kind: BotEventType, media: Option<&AlertMedia>) -> Option<AlertSoundCue> {
    media.and_then(|media| media.sound_path.as_deref()).filter(|path| !path.is_empty()).map(|_| AlertSoundCue {
        key: format!("event-sound:{kind}"),
        volume: 1.0,
        max_sec: DEFAULT_SOUND_MAX_SEC,
    })
}

fn non_empty(path: &str) -> Option<String> {
    (!path.is_empty()).then(|| path.to_string())
}

/// Fichier correspondant à une clé de média. Seuls les fichiers configurés sont servis.
pub fn resolve_alert_media(settings: &BotSettings, key: &str) -> Option<String> {
    if let Some(id) = key.strip_prefix("rule:") {
        return settings.alert_rules.iter().find(|rule| rule.id == id).and_then(|rule| non_empty(&rule.media_path));
    }
    if let Some(rest) = key.strip_prefix("sound:") {
        for rule in &settings.alert_rules {
            if rest == rule.id {
                return rule.sound_path.as_deref().and_then(non_empty);
            }
            if let Some(login) = rest.strip_prefix(rule.id.as_str()).and_then(|rest| rest.strip_prefix(':')) {
                let sound = rule.personal_sounds.as_ref().and_then(|sounds| sounds.get(login));
                return sound.and_then(|sound| non_empty(&sound.path));
            }
        }
        return None;
    }
    if let Some(kind) = key.strip_prefix("event-sound:") {
        let media = BotEventType::parse(kind).and_then(|kind| settings.alerts.get(&kind));
        return media.and_then(|media| media.sound_path.as_deref()).and_then(non_empty);
    }
    let media = BotEventType::parse(key).and_then(|kind| settings.alerts.get(&kind));
    media.and_then(|media| non_empty(&media.media_path))
}
