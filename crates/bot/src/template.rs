// Variables des réponses : $(user), $(random 1 100)... Remplacement de texte uniquement, jamais d'exécution de code.
use std::sync::LazyLock;

use chrono::{DateTime, Datelike, TimeZone};
use futures_util::future::{BoxFuture, try_join_all};
use regex::Regex;

use crate::js;

/// Longueur maximale d'un message du chat Twitch.
pub const MAX_MESSAGE_LENGTH: usize = 500;

/// Réponse d'un résolveur pour une variable.
pub enum Resolution<'a> {
    /// Valeur connue tout de suite.
    Ready(String),
    /// Valeur obtenue plus tard, auprès de Twitch par exemple. Une erreur fait échouer tout le rendu.
    Pending(BoxFuture<'a, anyhow::Result<String>>),
    /// Variable inconnue : elle reste telle quelle.
    Unknown,
}

static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\$\(([A-Za-z0-9_]+)(?:{}+([^)]*))?\)", js::SPACE_CLASS)).unwrap());

static LINE_BREAKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"{0}*[\r\n]+{0}*", js::SPACE_CLASS)).unwrap());

static COMMAND_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^[/.!]+{}*", js::SPACE_CLASS)).unwrap());

/// Remplace les variables connues. Une variable inconnue reste telle quelle, pour que l'erreur se voie.
/// Le résolveur reçoit le nom en minuscules et l'argument ; les valeurs en attente sont demandées ensemble.
pub async fn render_template<'a, F>(template: &str, mut resolve: F) -> anyhow::Result<String>
where
    F: FnMut(&str, &str) -> Resolution<'a>,
{
    let mut ranges = Vec::new();
    let mut values: Vec<Option<String>> = Vec::new();
    let mut pending = Vec::new();
    for captures in VARIABLE.captures_iter(template) {
        let (Some(whole), Some(name)) = (captures.get(0), captures.get(1)) else {
            continue;
        };
        let argument = captures.get(2).map_or("", |argument| js::trim(argument.as_str()));
        ranges.push(whole.range());
        match resolve(&name.as_str().to_ascii_lowercase(), argument) {
            Resolution::Ready(value) => values.push(Some(value)),
            Resolution::Pending(future) => {
                pending.push((values.len(), future));
                values.push(None);
            }
            Resolution::Unknown => values.push(None),
        }
    }

    let resolved = try_join_all(pending.into_iter().map(|(index, future)| async move { future.await.map(|value| (index, value)) })).await?;
    for (index, value) in resolved {
        values[index] = Some(value);
    }

    let mut result = String::with_capacity(template.len());
    let mut last = 0;
    for (range, value) in ranges.into_iter().zip(values) {
        result.push_str(&template[last..range.start]);
        result.push_str(value.as_deref().unwrap_or(&template[range.clone()]));
        last = range.end;
    }
    result.push_str(&template[last..]);
    Ok(result)
}

/// Comme `split(/\s+/)` : une suite d'espaces sépare une seule fois.
fn split_on_spaces(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if !js::is_space(c) {
            continue;
        }
        parts.push(&text[start..index]);
        start = index + c.len_utf8();
        while let Some(&(next_index, next)) = chars.peek() {
            if !js::is_space(next) {
                break;
            }
            start = next_index + next.len_utf8();
            chars.next();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Tirage borné, utilisé par $(random a b). `random` rend un nombre de [0, 1).
pub fn random_between(argument: &str, random: impl FnOnce() -> f64) -> Option<String> {
    let parts: Vec<f64> = split_on_spaces(argument).into_iter().map(js::string_to_number).collect();
    let (Some(&low), Some(&high)) = (parts.first(), parts.get(1)) else {
        return None;
    };
    if !low.is_finite() || !high.is_finite() || high < low {
        return None;
    }
    Some(js::number_to_string((random() * (high - low + 1.0)).floor() + low.ceil()))
}

pub fn format_duration(ms: f64) -> String {
    let total_minutes = (ms / 60_000.0).floor();
    let hours = (total_minutes / 60.0).floor();
    let minutes = total_minutes % 60.0;
    if hours == 0.0 {
        return format!("{} min", js::number_to_string(minutes));
    }
    format!("{} h {:0>2}", js::number_to_string(hours), js::number_to_string(minutes))
}

/// Durée écoulée en mois, années ou jours. Le calendrier est celui du fuseau des dates données.
pub fn format_since<Tz: TimeZone>(from: &DateTime<Tz>, to: &DateTime<Tz>) -> String {
    let mut months = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32;
    if to.day() < from.day() {
        months -= 1;
    }
    if months >= 12 {
        let years = months / 12;
        let rest = months % 12;
        let plural = if years > 1 { "s" } else { "" };
        let rest = if rest != 0 { format!(" et {rest} mois") } else { String::new() };
        return format!("{years} an{plural}{rest}");
    }
    if months >= 1 {
        return format!("{months} mois");
    }
    let days = (to.timestamp_millis() - from.timestamp_millis()).div_euclid(86_400_000);
    if days >= 1 { format!("{days} jour{}", if days > 1 { "s" } else { "" }) } else { "aujourd'hui".to_string() }
}

/// Nettoie un message avant envoi. Une réponse peut contenir du texte de spectateur ou d'IA :
/// elle ne doit pas pouvoir passer pour une commande de chat.
pub fn sanitize_outgoing(text: &str, max_length: usize) -> String {
    let flattened = LINE_BREAKS.replace_all(text, " ");
    let safe = COMMAND_MARK.replace(js::trim(&flattened), "").into_owned();
    if js::utf16_len(&safe) <= max_length {
        return safe;
    }
    // La longueur se compte en unités UTF-16, comme sur Twitch ; un caractère n'est jamais coupé en deux.
    let limit = max_length.saturating_sub(1);
    let mut kept = String::new();
    let mut units = 0;
    for c in safe.chars() {
        units += c.len_utf16();
        if units > limit {
            break;
        }
        kept.push(c);
    }
    format!("{}…", js::trim_end(&kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoupe_comme_split_javascript() {
        assert_eq!(split_on_spaces(""), vec![""]);
        assert_eq!(split_on_spaces(" 1  6 "), vec!["", "1", "6", ""]);
        // Comme en JavaScript, l'espace initial donne une borne 0 : le tirage est entre 0 et 1.
        assert_eq!(random_between(" 1 6", || 0.5), Some("1".to_string()));
    }

    #[test]
    fn duree_negative_comme_javascript() {
        assert_eq!(format_duration(-30_000.0), "-1 h -1");
        assert_eq!(format_duration(f64::NAN), "NaN h NaN");
    }

    #[test]
    fn coupe_sans_separer_un_emoji() {
        let text = format!("{}😀", "a".repeat(498));
        assert_eq!(sanitize_outgoing(&text, 500), text);
        let long = format!("{}😀b", "a".repeat(498));
        assert_eq!(sanitize_outgoing(&long, 500), format!("{}…", "a".repeat(498)));
        assert_eq!(sanitize_outgoing("!! /x\r\n  y", 500), "/x y");
        assert_eq!(sanitize_outgoing("  ./me salut", 500), "me salut");
    }
}
