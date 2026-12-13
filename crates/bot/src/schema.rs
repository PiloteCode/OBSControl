// Validation des réglages avec les mêmes règles que les schémas zod de la version TypeScript.
// Les messages reprennent ceux de zod en français, présentés comme z.prettifyError.
use serde_json::Value;

use crate::js;

pub(crate) enum NumberCheck {
    Int,
    Min(f64),
    Positive,
    Max(f64),
}

pub(crate) enum RecordKeys {
    /// Clés libres, de longueur bornée.
    Text { min: usize, max: usize },
    /// Clés d'une liste fermée, toutes facultatives.
    Choice(&'static [&'static str]),
}

pub(crate) struct Field {
    name: &'static str,
    schema: Schema,
    optional: bool,
}

pub(crate) enum Schema {
    Boolean,
    Text {
        min: Option<usize>,
        max: Option<usize>,
    },
    Number(Vec<NumberCheck>),
    Choice(&'static [&'static str]),
    List {
        item: Box<Schema>,
        max: Option<usize>,
    },
    Object(Vec<Field>),
    /// Objet quelconque, non vérifié.
    AnyObject,
    Record {
        keys: RecordKeys,
        value: Box<Schema>,
    },
    /// Union discriminée par un champ : chaque variante liste ses autres champs.
    Tagged {
        tag: &'static str,
        variants: Vec<(&'static str, Vec<Field>)>,
    },
}

pub(crate) fn field(name: &'static str, schema: Schema) -> Field {
    Field { name, schema, optional: false }
}

pub(crate) fn optional(name: &'static str, schema: Schema) -> Field {
    Field { name, schema, optional: true }
}

pub(crate) fn text() -> Schema {
    Schema::Text { min: None, max: None }
}

pub(crate) fn text_max(max: usize) -> Schema {
    Schema::Text { min: None, max: Some(max) }
}

pub(crate) fn text_range(min: usize, max: usize) -> Schema {
    Schema::Text { min: Some(min), max: Some(max) }
}

pub(crate) fn text_min(min: usize) -> Schema {
    Schema::Text { min: Some(min), max: None }
}

pub(crate) fn number(checks: Vec<NumberCheck>) -> Schema {
    Schema::Number(checks)
}

pub(crate) fn list(item: Schema) -> Schema {
    Schema::List { item: Box::new(item), max: None }
}

pub(crate) fn list_max(item: Schema, max: usize) -> Schema {
    Schema::List { item: Box::new(item), max: Some(max) }
}

pub(crate) fn record(keys: RecordKeys, value: Schema) -> Schema {
    Schema::Record { keys, value: Box::new(value) }
}

#[derive(Clone)]
enum Segment {
    Key(String),
    Index(usize),
}

struct Issue {
    path: Vec<Segment>,
    message: String,
}

fn received(value: Option<&Value>) -> &'static str {
    match value {
        None => "indéfini",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "booléen",
        Some(Value::Number(_)) => "nombre",
        Some(Value::String(_)) => "chaîne de caractères",
        Some(Value::Array(_)) => "tableau",
        Some(Value::Object(_)) => "objet",
    }
}

fn quoted(values: &[&str], separator: &str) -> String {
    values.iter().map(|value| format!("\"{value}\"")).collect::<Vec<_>>().join(separator)
}

struct Checker {
    path: Vec<Segment>,
    issues: Vec<Issue>,
}

impl Checker {
    fn report(&mut self, message: String) {
        self.issues.push(Issue { path: self.path.clone(), message });
    }

    fn report_at(&mut self, segment: Segment, message: String) {
        self.path.push(segment);
        self.report(message);
        self.path.pop();
    }

    fn invalid_type(&mut self, expected: &str, value: Option<&Value>) {
        self.report(format!("Entrée invalide : {expected} attendu, {} reçu", received(value)));
    }

    fn nested(&mut self, segment: Segment, schema: &Schema, value: Option<&Value>) {
        self.path.push(segment);
        self.check(schema, value);
        self.path.pop();
    }

    fn check(&mut self, schema: &Schema, value: Option<&Value>) {
        match schema {
            Schema::Boolean => {
                if !matches!(value, Some(Value::Bool(_))) {
                    self.invalid_type("booléen", value);
                }
            }
            Schema::Text { min, max } => {
                let Some(Value::String(text)) = value else {
                    return self.invalid_type("chaîne de caractères", value);
                };
                // zod compte les caractères Unicode.
                let length = text.chars().count();
                if let Some(min) = *min
                    && length < min
                {
                    self.report(format!("Trop petit : chaîne de caractères doit avoir >={min} caractères"));
                }
                if let Some(max) = *max
                    && length > max
                {
                    self.report(format!("Trop grand : chaîne de caractères doit avoir <={max} caractères"));
                }
            }
            Schema::Number(checks) => {
                let Some(number) = value.and_then(Value::as_f64) else {
                    return self.invalid_type("nombre", value);
                };
                for check in checks {
                    match *check {
                        NumberCheck::Int => {
                            if number.fract() != 0.0 {
                                // Comme zod : un nombre non entier arrête les vérifications suivantes.
                                return self.report("Entrée invalide : entier attendu, nombre reçu".to_string());
                            }
                            if number.abs() > 9_007_199_254_740_991.0 {
                                let message = if number > 0.0 {
                                    "Trop grand : nombre doit être <=9007199254740991"
                                } else {
                                    "Trop petit : nombre doit être >=-9007199254740991"
                                };
                                self.report(message.to_string());
                            }
                        }
                        NumberCheck::Min(min) if number < min => {
                            self.report(format!("Trop petit : nombre doit être >={}", js::number_to_string(min)));
                        }
                        NumberCheck::Positive if number <= 0.0 => {
                            self.report("Trop petit : nombre doit être >0".to_string());
                        }
                        NumberCheck::Max(max) if number > max => {
                            self.report(format!("Trop grand : nombre doit être <={}", js::number_to_string(max)));
                        }
                        _ => {}
                    }
                }
            }
            Schema::Choice(choices) => {
                if !value.and_then(Value::as_str).is_some_and(|text| choices.contains(&text)) {
                    self.report(match choices {
                        [single] => format!("Entrée invalide : \"{single}\" attendu"),
                        _ => format!("Option invalide : une valeur parmi {} attendue", quoted(choices, "|")),
                    });
                }
            }
            Schema::List { item, max } => {
                let Some(Value::Array(items)) = value else {
                    return self.invalid_type("tableau", value);
                };
                for (index, entry) in items.iter().enumerate() {
                    self.nested(Segment::Index(index), item, Some(entry));
                }
                if let Some(max) = *max
                    && items.len() > max
                {
                    self.report(format!("Trop grand : tableau doit avoir <={max} éléments"));
                }
            }
            Schema::Object(fields) => {
                let Some(Value::Object(object)) = value else {
                    return self.invalid_type("objet", value);
                };
                self.fields(fields, object);
            }
            Schema::AnyObject => {
                if !matches!(value, Some(Value::Object(_))) {
                    self.invalid_type("objet", value);
                }
            }
            Schema::Record { keys, value: entry } => {
                let Some(Value::Object(object)) = value else {
                    return self.invalid_type("record", value);
                };
                match keys {
                    RecordKeys::Text { min, max } => {
                        for (key, item) in object {
                            if key == "__proto__" {
                                continue;
                            }
                            let length = key.chars().count();
                            if length < *min || length > *max {
                                self.report_at(Segment::Key(key.clone()), "Clé invalide dans record".to_string());
                                continue;
                            }
                            self.nested(Segment::Key(key.clone()), entry, Some(item));
                        }
                    }
                    RecordKeys::Choice(choices) => {
                        for &key in *choices {
                            if let Some(item) = object.get(key) {
                                self.nested(Segment::Key(key.to_string()), entry, Some(item));
                            }
                        }
                        let unknown: Vec<&str> = object.keys().map(String::as_str).filter(|key| !choices.contains(key)).collect();
                        if !unknown.is_empty() {
                            let plural = if unknown.len() > 1 { "s" } else { "" };
                            self.report(format!("Clé{plural} non reconnue{plural} : {}", quoted(&unknown, ", ")));
                        }
                    }
                }
            }
            Schema::Tagged { tag, variants } => {
                let Some(Value::Object(object)) = value else {
                    return self.invalid_type("objet", value);
                };
                let kind = object.get(*tag).and_then(Value::as_str);
                match variants.iter().find(|(name, _)| Some(*name) == kind) {
                    Some((_, fields)) => self.fields(fields, object),
                    None => self.report_at(Segment::Key(tag.to_string()), "Entrée invalide".to_string()),
                }
            }
        }
    }

    fn fields(&mut self, fields: &[Field], object: &serde_json::Map<String, Value>) {
        for field in fields {
            let value = object.get(field.name);
            if value.is_none() && field.optional {
                continue;
            }
            self.nested(Segment::Key(field.name.to_string()), &field.schema, value);
        }
    }
}

/// Chemin comme toDotPath de zod : moderation.links.allowDomains[0], personalSounds["@x"].
fn dot_path(path: &[Segment]) -> String {
    let mut result = String::new();
    for segment in path {
        match segment {
            Segment::Index(index) => result.push_str(&format!("[{index}]")),
            Segment::Key(key) if key.chars().any(|c| !(js::is_word_char(c) || c == '$')) => {
                result.push_str(&format!("[{}]", serde_json::to_string(key).unwrap_or_default()));
            }
            Segment::Key(key) => {
                if !result.is_empty() {
                    result.push('.');
                }
                result.push_str(key);
            }
        }
    }
    result
}

impl Schema {
    /// Vérifie une valeur ; en cas d'échec, rend la liste lisible des problèmes.
    pub(crate) fn validate(&self, value: &Value) -> Result<(), String> {
        let mut checker = Checker { path: Vec::new(), issues: Vec::new() };
        checker.check(self, Some(value));
        if checker.issues.is_empty() {
            return Ok(());
        }
        // Comme z.prettifyError : les problèmes les moins profonds d'abord.
        checker.issues.sort_by_key(|issue| issue.path.len());
        let lines: Vec<String> = checker
            .issues
            .iter()
            .map(|issue| {
                if issue.path.is_empty() {
                    format!("✖ {}", issue.message)
                } else {
                    format!("✖ {}\n  → à {}", issue.message, dot_path(&issue.path))
                }
            })
            .collect();
        Err(lines.join("\n"))
    }
}
