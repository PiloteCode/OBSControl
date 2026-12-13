// Schémas JSON des paramètres des outils, et leur validation.
// Le même schéma est envoyé à Claude (MCP et API) et sert à vérifier les arguments reçus.
use serde_json::{Map, Value, json};

pub fn string() -> Value {
    json!({ "type": "string" })
}

pub fn string_len(min: Option<u64>, max: Option<u64>) -> Value {
    let mut schema = string();
    if let Some(min) = min {
        schema["minLength"] = json!(min);
    }
    if let Some(max) = max {
        schema["maxLength"] = json!(max);
    }
    schema
}

pub fn boolean() -> Value {
    json!({ "type": "boolean" })
}

pub fn integer() -> Value {
    json!({ "type": "integer" })
}

pub fn integer_range(min: Option<i64>, max: Option<i64>) -> Value {
    let mut schema = integer();
    if let Some(min) = min {
        schema["minimum"] = json!(min);
    }
    if let Some(max) = max {
        schema["maximum"] = json!(max);
    }
    schema
}

pub fn number() -> Value {
    json!({ "type": "number" })
}

pub fn number_range(min: Option<f64>, max: Option<f64>) -> Value {
    let mut schema = number();
    if let Some(min) = min {
        schema["minimum"] = json!(min);
    }
    if let Some(max) = max {
        schema["maximum"] = json!(max);
    }
    schema
}

/// Texte limité à une liste de valeurs.
pub fn enumeration(values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values })
}

/// Valeur exacte (champ discriminant d'une union).
pub fn constant(value: &str) -> Value {
    json!({ "type": "string", "const": value })
}

pub fn array(items: Value) -> Value {
    json!({ "type": "array", "items": items })
}

pub fn array_len(items: Value, min: Option<u64>, max: Option<u64>) -> Value {
    let mut schema = array(items);
    if let Some(min) = min {
        schema["minItems"] = json!(min);
    }
    if let Some(max) = max {
        schema["maxItems"] = json!(max);
    }
    schema
}

/// Objet libre (z.record(z.string(), z.unknown())).
pub fn record() -> Value {
    json!({ "type": "object", "additionalProperties": {} })
}

/// Objet libre dont les valeurs suivent un schéma.
pub fn record_of(values: Value) -> Value {
    json!({ "type": "object", "additionalProperties": values })
}

/// Objet aux propriétés connues. Les propriétés absentes de `required` sont facultatives.
pub fn object(properties: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let mut map = Map::new();
    for (name, schema) in properties {
        map.insert(name.to_string(), schema);
    }
    let mut schema = json!({ "type": "object", "properties": map });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

/// Une des formes proposées (union, éventuellement discriminée).
pub fn any_of(variants: Vec<Value>) -> Value {
    json!({ "anyOf": variants })
}

pub trait Describe {
    /// Ajoute une description au schéma.
    fn describe(self, text: &str) -> Value;
}

impl Describe for Value {
    fn describe(mut self, text: &str) -> Value {
        if let Some(map) = self.as_object_mut() {
            map.insert("description".into(), Value::String(text.into()));
        }
        self
    }
}

fn type_label(kind: &str) -> &'static str {
    match kind {
        "string" => "texte",
        "integer" => "nombre entier",
        "number" => "nombre",
        "boolean" => "booléen",
        "object" => "objet",
        "array" => "liste",
        "null" => "null",
        _ => "valeur",
    }
}

fn matches_type(kind: &str, value: &Value) -> bool {
    match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some() || value.as_f64().is_some_and(|f| f.fract() == 0.0),
        _ => true,
    }
}

fn join_path(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_string() } else { format!("{path}.{key}") }
}

fn check(schema: &Value, value: &Value, path: &str, errors: &mut Vec<String>) {
    let at = |message: String| if path.is_empty() { message } else { format!("{path} : {message}") };

    if let Some(variants) = schema.get("anyOf").or_else(|| schema.get("oneOf")).and_then(Value::as_array) {
        let mut best: Option<Vec<String>> = None;
        for variant in variants {
            let mut variant_errors = Vec::new();
            check(variant, value, path, &mut variant_errors);
            if variant_errors.is_empty() {
                return;
            }
            if best.as_ref().is_none_or(|b| variant_errors.len() < b.len()) {
                best = Some(variant_errors);
            }
        }
        // Union discriminée : l'erreur de la forme la plus proche est la plus utile.
        match best {
            Some(variant_errors) if value.is_object() => errors.extend(variant_errors),
            _ => errors.push(at("aucune des formes acceptées ne correspond".into())),
        }
        return;
    }

    if let Some(kind) = schema.get("type") {
        let kinds: Vec<&str> = match kind {
            Value::String(k) => vec![k.as_str()],
            Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        if !kinds.is_empty() && !kinds.iter().any(|k| matches_type(k, value)) {
            let labels: Vec<&str> = kinds.iter().map(|k| type_label(k)).collect();
            errors.push(at(format!("{} attendu", labels.join(" ou "))));
            return;
        }
    }

    if let Some(expected) = schema.get("const") {
        if value != expected {
            errors.push(at(format!("valeur attendue : {}", expected.as_str().map(String::from).unwrap_or_else(|| expected.to_string()))));
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            let list: Vec<String> = allowed.iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect();
            errors.push(at(format!("valeur attendue parmi {}", list.join(", "))));
        }
    }

    if let Some(number) = value.as_f64() {
        if let Some(min) = schema.get("minimum").and_then(Value::as_f64) {
            if number < min {
                errors.push(at(format!("au moins {}", trim_number(min))));
            }
        }
        if let Some(max) = schema.get("maximum").and_then(Value::as_f64) {
            if number > max {
                errors.push(at(format!("au plus {}", trim_number(max))));
            }
        }
    }

    if let Some(text) = value.as_str() {
        let length = text.chars().count() as u64;
        if let Some(min) = schema.get("minLength").and_then(Value::as_u64) {
            if length < min {
                errors.push(at(if min == 1 { "ne doit pas être vide".into() } else { format!("{min} caractères au moins") }));
            }
        }
        if let Some(max) = schema.get("maxLength").and_then(Value::as_u64) {
            if length > max {
                errors.push(at(format!("{max} caractères au plus")));
            }
        }
    }

    if let Some(items) = value.as_array() {
        if let Some(min) = schema.get("minItems").and_then(Value::as_u64) {
            if (items.len() as u64) < min {
                errors.push(at(format!("{min} élément(s) au moins")));
            }
        }
        if let Some(max) = schema.get("maxItems").and_then(Value::as_u64) {
            if items.len() as u64 > max {
                errors.push(at(format!("{max} éléments au plus")));
            }
        }
        if let Some(item_schema) = schema.get("items") {
            for (index, item) in items.iter().enumerate() {
                check(item_schema, item, &join_path(path, &index.to_string()), errors);
            }
        }
    }

    if let Some(map) = value.as_object() {
        let properties = schema.get("properties").and_then(Value::as_object);
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for name in required.iter().filter_map(Value::as_str) {
                if map.get(name).is_none_or(Value::is_null) {
                    errors.push(format!("{} : champ obligatoire", join_path(path, name)));
                }
            }
        }
        for (name, entry) in map {
            if let Some(property) = properties.and_then(|p| p.get(name)) {
                // Comme zod, une valeur null pour un champ facultatif vaut une absence.
                if entry.is_null() {
                    continue;
                }
                check(property, entry, &join_path(path, name), errors);
            } else if let Some(extra) = schema.get("additionalProperties").filter(|e| e.is_object() && !e.as_object().unwrap().is_empty()) {
                check(extra, entry, &join_path(path, name), errors);
            }
        }
    }
}

fn trim_number(value: f64) -> String {
    if value.fract() == 0.0 { format!("{}", value as i64) } else { value.to_string() }
}

/// Vérifie une valeur. Rend la liste des problèmes, lisible par Claude.
pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    let mut errors = Vec::new();
    check(schema, value, "", &mut errors);
    if errors.is_empty() { Ok(()) } else { Err(errors.join(" ; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valide_un_objet_simple() {
        let schema = object(vec![("scene", string()), ("width", integer_range(Some(64), Some(3840)))], &["scene"]);
        assert!(validate(&schema, &json!({ "scene": "Jeu", "width": 960 })).is_ok());
        assert_eq!(validate(&schema, &json!({})).unwrap_err(), "scene : champ obligatoire");
        assert_eq!(validate(&schema, &json!({ "scene": 3 })).unwrap_err(), "scene : texte attendu");
        assert_eq!(validate(&schema, &json!({ "scene": "a", "width": 10 })).unwrap_err(), "width : au moins 64");
        assert_eq!(validate(&schema, &json!({ "scene": "a", "width": 10.5 })).unwrap_err(), "width : nombre entier attendu");
    }

    #[test]
    fn valide_une_union_discriminee() {
        let action = any_of(vec![
            object(vec![("type", constant("switch_scene")), ("scene", string())], &["type", "scene"]),
            object(vec![("type", constant("hotkey")), ("name", string())], &["type", "name"]),
        ]);
        assert!(validate(&action, &json!({ "type": "hotkey", "name": "x" })).is_ok());
        assert!(validate(&action, &json!({ "type": "hotkey" })).unwrap_err().contains("name : champ obligatoire"));
        assert!(validate(&enumeration(&["a", "b"]), &json!("c")).unwrap_err().contains("parmi a, b"));
    }
}
