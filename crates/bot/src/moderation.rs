// Règles de modération automatique. Fonctions pures, sans accès réseau.
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::js;
use crate::types::{ChatMessage, ModerationAction, ModerationSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModerationRule {
    Links,
    Caps,
    BannedWords,
    Symbols,
    Repetition,
}

impl ModerationRule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Links => "links",
            Self::Caps => "caps",
            Self::BannedWords => "bannedWords",
            Self::Symbols => "symbols",
            Self::Repetition => "repetition",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Violation {
    pub rule: ModerationRule,
    pub action: ModerationAction,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub text: String,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModerationState {
    /// Spectateurs autorisés à poster un lien : login -> horodatage d'expiration.
    pub permits: HashMap<String, f64>,
    /// Derniers messages par spectateur, pour détecter les répétitions.
    pub history: HashMap<String, Vec<HistoryEntry>>,
}

impl ModerationState {
    pub fn new() -> Self {
        Self::default()
    }
}

static LETTER_OR_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}]$").unwrap());
static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}").unwrap());
static UPPERCASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Lu}").unwrap());

/// `[\p{L}\p{N}]` : lettre ou chiffre, dans tous les alphabets.
pub(crate) fn is_letter_or_number(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    LETTER_OR_NUMBER.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Compare sans tenir compte de la casse, des accents ni des ponctuations autour des mots.
pub fn normalize_for_match(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase()
}

// Liens : (?:https?:\/\/)?(?:www\.)?((?:[\p{L}\p{N}-]+\.)+(?:com|net|...))(?:[/?#:][^\s]*)?(?=$|[\s.,;!?)])
// avec les drapeaux g, i et u. La crate regex ne connaît pas l'assertion finale : la recherche est
// écrite à la main, dans l'ordre où un moteur à retour arrière essaie les possibilités.
const TLDS: [&str; 29] = [
    "com", "net", "org", "fr", "tv", "gg", "io", "co", "me", "ly", "be", "xyz", "info", "app", "dev", "link", "club", "online", "site",
    "store", "shop", "live", "stream", "ru", "de", "uk", "eu", "us", "ca",
];

/// Lien trouvé : positions en caractères du lien entier et du domaine.
struct LinkMatch {
    start: usize,
    end: usize,
    domain_start: usize,
    domain_end: usize,
}

/// Casse ignorée comme avec les drapeaux i et u : ſ vaut s et le signe kelvin vaut k.
fn fold(c: char) -> char {
    match c {
        '\u{17F}' => 's',
        '\u{212A}' => 'k',
        _ => c.to_ascii_lowercase(),
    }
}

fn starts_with_folded(chars: &[char], at: usize, expected: &str) -> bool {
    let mut index = at;
    for wanted in expected.chars() {
        match chars.get(index) {
            Some(&c) if fold(c) == wanted => index += 1,
            _ => return false,
        }
    }
    true
}

fn is_label_char(c: char) -> bool {
    c == '-' || is_letter_or_number(c)
}

/// Ce qui peut suivre un lien : la fin du texte, un espace ou une ponctuation.
fn ends_link(chars: &[char], at: usize) -> bool {
    chars.get(at).is_none_or(|&c| js::is_space(c) || matches!(c, '.' | ',' | ';' | '!' | '?' | ')'))
}

fn link_at(chars: &[char], start: usize) -> Option<LinkMatch> {
    let mut after_scheme = Vec::with_capacity(2);
    if starts_with_folded(chars, start, "https://") {
        after_scheme.push(start + 8);
    } else if starts_with_folded(chars, start, "http://") {
        after_scheme.push(start + 7);
    }
    after_scheme.push(start);

    for scheme_end in after_scheme {
        let mut domain_starts = Vec::with_capacity(2);
        if starts_with_folded(chars, scheme_end, "www.") {
            domain_starts.push(scheme_end + 4);
        }
        domain_starts.push(scheme_end);

        for domain_start in domain_starts {
            // Positions qui suivent chaque « étiquette. » consécutive.
            let mut after_dots = Vec::new();
            let mut position = domain_start;
            loop {
                let mut end = position;
                while chars.get(end).is_some_and(|&c| is_label_char(c)) {
                    end += 1;
                }
                if end == position || chars.get(end) != Some(&'.') {
                    break;
                }
                position = end + 1;
                after_dots.push(position);
            }

            // Le plus d'étiquettes possible d'abord, puis les extensions dans l'ordre de la liste.
            for &tld_start in after_dots.iter().rev() {
                for tld in TLDS {
                    if !starts_with_folded(chars, tld_start, tld) {
                        continue;
                    }
                    let domain_end = tld_start + tld.len();
                    if chars.get(domain_end).is_some_and(|c| matches!(c, '/' | '?' | '#' | ':')) {
                        let mut end = domain_end + 1;
                        while chars.get(end).is_some_and(|&c| !js::is_space(c)) {
                            end += 1;
                        }
                        return Some(LinkMatch { start, end, domain_start, domain_end });
                    }
                    if ends_link(chars, domain_end) {
                        return Some(LinkMatch { start, end: domain_end, domain_start, domain_end });
                    }
                }
            }
        }
    }
    None
}

/// Liens du texte, de gauche à droite, sans chevauchement.
fn find_links(chars: &[char]) -> Vec<LinkMatch> {
    let mut links = Vec::new();
    let mut position = 0;
    while position < chars.len() {
        match link_at(chars, position) {
            Some(link) => {
                position = link.end;
                links.push(link);
            }
            None => position += 1,
        }
    }
    links
}

pub fn extract_link_domains(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    find_links(&chars).into_iter().map(|link| chars[link.domain_start..link.domain_end].iter().collect::<String>().to_lowercase()).collect()
}

/// Retire les liens d'un texte généré : un spectateur ne doit pas pouvoir faire publier un lien par le bot.
pub fn strip_links(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::with_capacity(text.len());
    let mut last = 0;
    for link in find_links(&chars) {
        result.extend(&chars[last..link.start]);
        result.push_str("[lien retiré]");
        last = link.end;
    }
    result.extend(&chars[last..]);
    result
}

/// Vrai si le texte contient un mot de la liste (mêmes règles que la modération).
pub fn contains_banned_word(text: &str, words: &[String]) -> bool {
    let normalized = normalize_for_match(text);
    words.iter().any(|word| {
        let needle = normalize_for_match(js::trim(word));
        if needle.is_empty() {
            return false;
        }
        // Limites de mot adaptées à l'Unicode : « con » ne doit pas toucher « contenu ».
        normalized.char_indices().any(|(at, _)| {
            normalized[at..].starts_with(&needle)
                && normalized[..at].chars().next_back().is_none_or(|c| !is_letter_or_number(c))
                && normalized[at + needle.len()..].chars().next().is_none_or(|c| !is_letter_or_number(c))
        })
    })
}

fn domain_allowed(domain: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|entry| {
        let entry = js::trim(entry).to_lowercase();
        let value = entry.strip_prefix("www.").unwrap_or(&entry);
        !value.is_empty() && (domain == value || domain.ends_with(&format!(".{value}")))
    })
}

fn violation(rule: ModerationRule, action: ModerationAction, reason: &str) -> Option<Violation> {
    Some(Violation { rule, action, reason: reason.to_string() })
}

pub fn check_moderation(message: &ChatMessage, settings: &ModerationSettings, state: &mut ModerationState, now: i64) -> Option<Violation> {
    if !settings.enabled {
        return None;
    }
    if message.is_broadcaster || message.is_moderator {
        return None;
    }
    if settings.exempt_vip && message.is_vip {
        return None;
    }
    if settings.exempt_subscribers && message.is_subscriber {
        return None;
    }

    let text = message.text.as_str();

    if settings.banned_words.enabled && contains_banned_word(text, &settings.banned_words.words) {
        return violation(ModerationRule::BannedWords, settings.banned_words.action, "Langage interdit sur cette chaîne.");
    }

    if settings.links.enabled {
        let domains = extract_link_domains(text);
        let blocked = domains.iter().any(|domain| !domain_allowed(domain, &settings.links.allow_domains));
        if blocked {
            match state.permits.get(&message.login) {
                // Une autorisation vaut pour un seul lien.
                Some(&permit) if permit > now as f64 => {
                    state.permits.remove(&message.login);
                }
                _ => {
                    return violation(ModerationRule::Links, settings.links.action, "Les liens ne sont pas autorisés sans permission.");
                }
            }
        }
    }

    if settings.caps.enabled && js::utf16_len(text) as f64 >= settings.caps.min_length {
        let letters = LETTER.find_iter(text).count() as f64;
        let upper = UPPERCASE.find_iter(text).count() as f64;
        if letters >= settings.caps.min_length && (upper / letters) * 100.0 >= settings.caps.percent {
            return violation(ModerationRule::Caps, settings.caps.action, "Trop de majuscules.");
        }
    }

    if settings.symbols.enabled && js::utf16_len(text) as f64 >= settings.symbols.min_length {
        let visible: String = text.chars().filter(|&c| !js::is_space(c)).collect();
        let symbols = visible.chars().filter(|&c| !is_letter_or_number(c)).count() as f64;
        let length = js::utf16_len(&visible) as f64;
        if length > 0.0 && (symbols / length) * 100.0 >= settings.symbols.percent {
            return violation(ModerationRule::Symbols, settings.symbols.action, "Trop de symboles.");
        }
    }

    if settings.repetition.enabled {
        let normalized = normalize_for_match(text).split(js::is_space).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
        let window_ms = settings.repetition.window_sec * 1000.0;
        let previous = state.history.entry(message.login.clone()).or_default();
        previous.retain(|entry| ((now - entry.at) as f64) < window_ms);
        previous.push(HistoryEntry { text: normalized.clone(), at: now });
        let repeats = previous.iter().filter(|entry| entry.text == normalized).count() as f64;
        if repeats >= settings.repetition.max_repeats {
            return violation(ModerationRule::Repetition, settings.repetition.action, "Merci de ne pas répéter le même message.");
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retour_arriere_comme_le_moteur_javascript() {
        // Sans extension valable à la fin, le domaine se raccourcit jusqu'à une extension suivie d'un point.
        assert_eq!(extract_link_domains("youtube.com.arnaque.zzz/x"), vec!["youtube.com"]);
        assert_eq!(extract_link_domains("a.b.c.com."), vec!["a.b.c.com"]);
        assert_eq!(extract_link_domains("www.com"), vec!["www.com"]);
        assert_eq!(extract_link_domains("site.comxyz et site.com?x=1"), vec!["site.com"]);
        assert_eq!(extract_link_domains("HTTPS://Exemple.FR:8080/a"), vec!["exemple.fr"]);
        assert_eq!(extract_link_domains("arnaque.\u{17F}hop"), vec!["arnaque.\u{17F}hop"]);
        assert_eq!(strip_links("(voir site.com) puis https://a.io/x?y"), "(voir [lien retiré]) puis [lien retiré]");
    }

    #[test]
    fn mots_interdits_et_chevauchements() {
        let words = vec!["a a".to_string()];
        assert!(contains_banned_word("ba a a", &words));
        assert!(!contains_banned_word("baa a", &words));
        assert!(contains_banned_word("ÉCOLE", &["ecole".to_string()]));
        assert!(!contains_banned_word("x", &["  ".to_string()]));
    }
}
