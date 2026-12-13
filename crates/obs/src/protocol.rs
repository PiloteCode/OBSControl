// Recherche dans la documentation officielle du protocole obs-websocket (embarquée).
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Field {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    description: String,
    #[serde(default)]
    optional: bool,
    restrictions: Option<String>,
    #[serde(rename = "whenOmitted")]
    when_omitted: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    name: String,
    category: String,
    description: String,
    fields: Vec<Field>,
    response: Vec<Field>,
}

#[derive(Deserialize)]
struct Event {
    name: String,
    subscription: String,
    description: String,
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct EnumValue {
    name: String,
    value: Value,
    description: String,
}

#[derive(Deserialize)]
struct Enum {
    name: String,
    values: Vec<EnumValue>,
}

#[derive(Deserialize)]
struct Protocol {
    requests: Vec<Request>,
    events: Vec<Event>,
    enums: Vec<Enum>,
}

static PROTOCOL: LazyLock<Protocol> =
    LazyLock::new(|| serde_json::from_str(include_str!("protocol-data.json")).expect("documentation du protocole valide"));

/// Noms de tous les événements du protocole.
pub fn event_names() -> Vec<&'static str> {
    PROTOCOL.events.iter().map(|event| event.name.as_str()).collect()
}

pub fn request_names() -> Vec<&'static str> {
    PROTOCOL.requests.iter().map(|request| request.name.as_str()).collect()
}

fn field_line(field: &Field) -> String {
    let mut flags: Vec<String> = Vec::new();
    if field.optional {
        flags.push("optionnel".into());
    }
    if let Some(restrictions) = field.restrictions.as_ref().filter(|r| !r.is_empty()) {
        flags.push(restrictions.clone());
    }
    if let Some(omitted) = field.when_omitted.as_ref().filter(|r| !r.is_empty()) {
        flags.push(format!("si omis : {omitted}"));
    }
    let flags = if flags.is_empty() { String::new() } else { format!(" ({})", flags.join(" ; ")) };
    format!("  {}: {}{} : {}", field.name, field.kind, flags, field.description)
}

fn score(name: &str, description: &str, terms: &[String]) -> u32 {
    let lower_name = name.to_lowercase();
    let lower_description = description.to_lowercase();
    let mut total = 0;
    for term in terms {
        if lower_name == *term {
            total += 10;
        } else if lower_name.contains(term.as_str()) {
            total += 4;
        } else if lower_description.contains(term.as_str()) {
            total += 1;
        } else {
            return 0; // tous les termes doivent apparaître
        }
    }
    total
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[derive(Default)]
pub struct ProtocolSearch<'a> {
    pub query: Option<&'a str>,
    pub category: Option<&'a str>,
    /// request, event ou enum
    pub kind: Option<&'a str>,
    pub limit: Option<usize>,
}

/// Rend une documentation lisible des requêtes et événements correspondant à la recherche.
pub fn search_protocol(search: &ProtocolSearch) -> String {
    let terms: Vec<String> = search.query.unwrap_or("").to_lowercase().split_whitespace().map(String::from).collect();
    let limit = search.limit.unwrap_or(15);
    let category = search.category.map(str::to_lowercase);
    let mut blocks: Vec<(u32, String)> = Vec::new();

    if search.kind.is_none() || search.kind == Some("request") {
        for request in &PROTOCOL.requests {
            if category.as_ref().is_some_and(|c| request.category != *c) {
                continue;
            }
            let value = if terms.is_empty() { 1 } else { score(&request.name, &request.description, &terms) };
            if value == 0 {
                continue;
            }
            let mut parts = vec![format!("REQUÊTE {} [{}]", request.name, request.category), request.description.clone()];
            if !request.fields.is_empty() {
                parts.push("Paramètres :".into());
                parts.extend(request.fields.iter().map(field_line));
            }
            if !request.response.is_empty() {
                parts.push("Réponse :".into());
                parts.extend(request.response.iter().map(field_line));
            }
            blocks.push((value, parts.join("\n")));
        }
    }
    if search.kind.is_none() || search.kind == Some("event") {
        for event in &PROTOCOL.events {
            if category.as_ref().is_some_and(|c| event.subscription.to_lowercase() != *c) {
                continue;
            }
            let value = if terms.is_empty() { 1 } else { score(&event.name, &event.description, &terms) };
            if value == 0 {
                continue;
            }
            let mut parts = vec![format!("ÉVÉNEMENT {} [{}]", event.name, event.subscription), event.description.clone()];
            if !event.fields.is_empty() {
                parts.push("Données :".into());
                parts.extend(event.fields.iter().map(field_line));
            }
            blocks.push((value, parts.join("\n")));
        }
    }
    if search.kind.is_none() || search.kind == Some("enum") {
        for entry in &PROTOCOL.enums {
            let names = entry.values.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(" ");
            let value = if terms.is_empty() { 1 } else { score(&entry.name, &names, &terms) };
            if value == 0 {
                continue;
            }
            let mut parts = vec![format!("ÉNUMÉRATION {}", entry.name)];
            parts.extend(entry.values.iter().map(|v| format!("  {} = {} : {}", v.name, value_text(&v.value), v.description)));
            blocks.push((value, parts.join("\n")));
        }
    }

    if blocks.is_empty() {
        let mut categories: Vec<&str> = Vec::new();
        for request in &PROTOCOL.requests {
            if !categories.contains(&request.category.as_str()) {
                categories.push(&request.category);
            }
        }
        return format!("Aucun résultat. Catégories de requêtes : {}.", categories.join(", "));
    }
    // Tri stable : à score égal, l'ordre de la documentation est conservé.
    blocks.sort_by(|a, b| b.0.cmp(&a.0));
    let total = blocks.len();
    let mut shown: Vec<String> = blocks.into_iter().take(limit).map(|(_, text)| text).collect();
    if total > limit {
        shown.push(format!("... {} autre(s) résultat(s) : affine la recherche.", total - limit));
    }
    shown.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trouve_une_requete_par_son_nom() {
        let text = search_protocol(&ProtocolSearch { query: Some("SetSceneItemBlendMode"), ..Default::default() });
        assert!(text.starts_with("REQUÊTE SetSceneItemBlendMode"));
    }

    #[test]
    fn signale_l_absence_de_resultat() {
        let text = search_protocol(&ProtocolSearch { query: Some("zzzintrouvable"), ..Default::default() });
        assert!(text.starts_with("Aucun résultat"));
    }

    #[test]
    fn la_documentation_est_complete() {
        assert_eq!(PROTOCOL.requests.len(), 146);
        assert!(event_names().contains(&"VendorEvent"));
    }
}
