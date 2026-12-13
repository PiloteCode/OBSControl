// Masque les secrets avant qu'ils ne quittent la machine : tout ce qu'un outil renvoie part dans le contexte de Claude.
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

pub const MASK: &str = "••••••••";

static SECRET_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(key|stream_?key|password|passwd|server_?password|bearer_?token|access_?token|refresh_?token|token|secret|client_?secret|api_?key|authentication)$",
    )
    .expect("regex valide")
});

/// Formes connues de clés de stream, pour le texte libre comme les journaux.
static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?-u:\b)live_\d+_[A-Za-z0-9]{10,}(?-u:\b)",                                   // Twitch
        r"(?-u:\b)[a-z0-9]{4}-[a-z0-9]{4}-[a-z0-9]{4}-[a-z0-9]{4}-[a-z0-9]{4}(?-u:\b)", // YouTube
        r"(?-u:\b)sk-ant-[A-Za-z0-9_-]{10,}(?-u:\b)",                                   // Anthropic
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("regex valide"))
    .collect()
});

pub fn redact_text(text: &str) -> String {
    let mut result = text.to_string();
    for pattern in SECRET_PATTERNS.iter() {
        if pattern.is_match(&result) {
            result = pattern.replace_all(&result, MASK).into_owned();
        }
    }
    result
}

/// Copie profonde dont les champs sensibles sont masqués. Un champ sensible vide le reste : son absence n'est pas un secret.
pub fn redact_secrets(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(redact_secrets).collect()),
        Value::String(text) => Value::String(redact_text(text)),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (name, entry) in map {
                let secret = SECRET_FIELD.is_match(name) && matches!(entry, Value::String(s) if !s.is_empty());
                out.insert(name.clone(), if secret { Value::String(MASK.into()) } else { redact_secrets(entry) });
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Vrai si la valeur contient le masque : la réécrire effacerait le vrai secret.
pub fn contains_mask(value: &Value) -> bool {
    match value {
        Value::String(text) => text == MASK,
        Value::Array(items) => items.iter().any(contains_mask),
        Value::Object(map) => map.values().any(contains_mask),
        _ => false,
    }
}

/// Remplace chaque masque de `incoming` par la valeur correspondante de `current`.
pub fn restore_masked(incoming: &Map<String, Value>, current: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, entry) in incoming {
        match entry {
            Value::String(text) if text == MASK => {
                if let Some(real) = current.get(name) {
                    out.insert(name.clone(), real.clone());
                }
            }
            Value::Object(nested) => {
                let empty = Map::new();
                let current_nested = current.get(name).and_then(Value::as_object).unwrap_or(&empty);
                out.insert(name.clone(), Value::Object(restore_masked(nested, current_nested)));
            }
            other => {
                out.insert(name.clone(), other.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn masque_les_champs_sensibles_a_toute_profondeur() {
        let result =
            redact_secrets(&json!({ "streamServiceSettings": { "server": "rtmp://x", "key": "secret", "nested": [{ "password": "p" }] } }));
        assert_eq!(result, json!({ "streamServiceSettings": { "server": "rtmp://x", "key": MASK, "nested": [{ "password": MASK }] } }));
    }

    #[test]
    fn laisse_les_valeurs_vides_et_les_noms_proches() {
        let value = json!({ "key": "", "use_auth": true, "key_color": 5, "keyint": 2 });
        assert_eq!(redact_secrets(&value), value);
    }

    #[test]
    fn repere_les_cles_dans_du_texte_libre() {
        let result = redact_text("clé live_123456789_abcDEF123456 et abcd-efgh-ijkl-mnop-qrst fin");
        assert!(!result.contains("live_123"));
        assert!(!result.contains("abcd-efgh"));
        assert!(result.contains("fin"));
        assert_eq!(redact_secrets(&json!({ "log": "x live_123456789_abcDEF123456" })), json!({ "log": format!("x {MASK}") }));
    }

    #[test]
    fn detecte_et_restaure_le_masque() {
        assert!(contains_mask(&json!({ "a": [{ "b": MASK }] })));
        assert!(!contains_mask(&json!({ "a": "x" })));
        let incoming = json!({ "streamServiceSettings": { "key": MASK, "server": "nouveau" }, "autre": 1 });
        let current = json!({ "streamServiceSettings": { "key": "vrai", "server": "ancien" } });
        let result = restore_masked(incoming.as_object().unwrap(), current.as_object().unwrap());
        assert_eq!(Value::Object(result), json!({ "streamServiceSettings": { "key": "vrai", "server": "nouveau" }, "autre": 1 }));
        let dropped = restore_masked(json!({ "key": MASK }).as_object().unwrap(), &Map::new());
        assert!(dropped.is_empty());
    }
}
