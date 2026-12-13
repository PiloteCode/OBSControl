// Mise en forme des valeurs affichées.

pub fn uptime(ms: f64) -> String {
    let total = (ms / 1000.0).max(0.0).floor() as u64;
    format!("{:02}:{:02}:{:02}", total / 3600, (total % 3600) / 60, total % 60)
}

pub fn bitrate(kbps: f64) -> String {
    if kbps >= 1000.0 { format!("{:.1} Mb/s", kbps / 1000.0).replace('.', ",") } else { format!("{} kb/s", kbps.round() as i64) }
}

pub fn percent(part: f64, total: f64) -> String {
    if total > 0.0 { format!("{:.1} %", part / total * 100.0).replace('.', ",") } else { "0 %".into() }
}

pub fn decimal(value: f64, digits: usize) -> String {
    format!("{value:.digits$}").replace('.', ",")
}

/// Heure locale courte, pour le journal.
pub fn clock(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|date| date.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
        .unwrap_or_default()
}

/// Initiales pour un avatar sans photo : première lettre des deux mots, ou deux premières lettres d'un pseudo.
pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().collect();
    let letters: String = match parts.as_slice() {
        [] => "?".into(),
        [single] => single.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calcule_les_initiales() {
        assert_eq!(initials("pilote_production"), "PI");
        assert_eq!(initials("Jean Claude Van"), "JV");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn met_en_forme_les_durees_et_debits() {
        assert_eq!(uptime(3_723_000.0), "01:02:03");
        assert_eq!(bitrate(6500.0), "6,5 Mb/s");
        assert_eq!(bitrate(320.4), "320 kb/s");
        assert_eq!(percent(1.0, 300.0), "0,3 %");
    }
}
