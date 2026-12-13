// Star tracker : détecte l'arrivée sur le stream de personnes d'une liste, et déclenche leur alerte.
//
// Twitch ne signale pas les arrivées en temps réel : on compare à intervalle régulier la liste des
// spectateurs connectés au chat. Un message dans le chat prouve aussi la présence, sans attendre.
// Limite de Twitch : un spectateur déconnecté de son compte ou sans chat reste invisible.
//
// Les dépendances ne sont jamais appelées avec un verrou pris : elles peuvent rappeler le tracker.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use crate::types::{AlertRule, AlertTrigger};

/// La liste de Twitch a du retard : quelqu'un qui vient d'écrire reste considéré présent ce temps-là.
const SPOKE_TTL_MS: i64 = 5 * 60_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chatter {
    pub login: String,
    pub display_name: String,
}

pub trait PresenceDeps: Send + Sync {
    fn fetch_chatters(&self) -> BoxFuture<'_, anyhow::Result<Vec<Chatter>>>;
    fn rules(&self) -> Vec<AlertRule>;
    fn is_live(&self) -> bool;
    fn is_enabled(&self) -> bool;
    /// Faux si le compte n'autorise pas la lecture de la liste : seuls les messages du chat sont alors détectés.
    fn can_list_viewers(&self) -> bool {
        true
    }
    fn on_arrival(&self, rule: &AlertRule, chatter: &Chatter);
    fn on_change(&self, _present: &[Chatter]) {}
    fn on_error(&self, _message: &str) {}
    /// Horloge en millisecondes.
    fn now(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceStatus {
    pub active: bool,
    pub last_poll_at: Option<i64>,
    pub present: Vec<Chatter>,
    pub error: Option<String>,
}

/// Normalise une saisie : « @Pseudo » ou un lien vers la chaîne deviennent « pseudo ».
pub fn normalize_login(value: &str) -> String {
    let lowered = crate::js::trim(value).to_lowercase();
    let mut login = lowered.as_str();
    if let Some(rest) = login.strip_prefix("https://").or_else(|| login.strip_prefix("http://"))
        && let Some(name) = rest.strip_prefix("www.twitch.tv/").or_else(|| rest.strip_prefix("twitch.tv/"))
    {
        login = name;
    }
    let login = login.strip_prefix('@').unwrap_or(login);
    // Comme /[/?#].*$/ : la coupe part du premier séparateur qui n'est suivi d'aucun saut de ligne.
    for (index, c) in login.char_indices() {
        if matches!(c, '/' | '?' | '#') && !login[index + 1..].contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            return login[..index].to_string();
        }
    }
    login.to_string()
}

/// Règle « viewer_joined » active, avec son déclencheur.
struct ViewerRule<'a> {
    rule: &'a AlertRule,
    logins: &'a [String],
    only_when_live: bool,
    cooldown_min: f64,
}

impl ViewerRule<'_> {
    fn applies(&self, live: bool) -> bool {
        !self.only_when_live || live
    }
}

fn viewer_rules(rules: &[AlertRule]) -> impl Iterator<Item = ViewerRule<'_>> {
    rules.iter().filter(|rule| rule.enabled).filter_map(|rule| match &rule.trigger {
        AlertTrigger::ViewerJoined { logins, only_when_live, cooldown_min } => {
            Some(ViewerRule { rule, logins, only_when_live: *only_when_live, cooldown_min: *cooldown_min })
        }
        AlertTrigger::ChatKeyword { .. } => None,
    })
}

#[derive(Default)]
struct PresenceState {
    /// Personnes des listes actuellement présentes, dans l'ordre d'arrivée : login vers informations.
    present: Vec<(String, Chatter)>,
    /// Dernière alerte par règle et par personne.
    last_alert: HashMap<String, i64>,
    /// Personnes des listes qui ont écrit récemment.
    spoke: HashMap<String, (Chatter, i64)>,
    last_poll_at: Option<i64>,
    error: Option<String>,
    polling: bool,
}

impl PresenceState {
    /// Remplace les présents ; rend la nouvelle liste si elle a changé.
    fn set_present(&mut self, next: Vec<(String, Chatter)>) -> Option<Vec<Chatter>> {
        let changed =
            next.len() != self.present.len() || next.iter().any(|(login, _)| !self.present.iter().any(|(known, _)| known == login));
        self.present = next;
        changed.then(|| self.present_list())
    }

    fn present_list(&self) -> Vec<Chatter> {
        self.present.iter().map(|(_, chatter)| chatter.clone()).collect()
    }

    /// Enregistre l'erreur ; rend le message à signaler s'il est nouveau.
    fn set_error(&mut self, message: Option<String>) -> Option<String> {
        let notify = message.as_ref().filter(|message| !message.is_empty() && self.error.as_ref() != Some(*message)).cloned();
        self.error = message;
        notify
    }

    /// Vrai si l'alerte de cette personne peut partir, et note son heure.
    fn fire_if_due(&mut self, rule: &ViewerRule<'_>, login: &str, now: i64) -> bool {
        let key = format!("{}:{login}", rule.rule.id);
        if let Some(&last) = self.last_alert.get(&key)
            && ((now - last) as f64) < rule.cooldown_min * 60_000.0
        {
            return false;
        }
        self.last_alert.insert(key, now);
        true
    }
}

fn insert_present(present: &mut Vec<(String, Chatter)>, login: &str, chatter: Chatter) {
    match present.iter_mut().find(|(known, _)| known == login) {
        Some(entry) => entry.1 = chatter,
        None => present.push((login.to_string(), chatter)),
    }
}

pub struct PresenceTracker {
    deps: Arc<dyn PresenceDeps>,
    state: Mutex<PresenceState>,
}

/// Libère le relevé en cours, même si son exécution est abandonnée.
struct PollingGuard<'a>(&'a PresenceTracker);

impl Drop for PollingGuard<'_> {
    fn drop(&mut self) {
        self.0.state().polling = false;
    }
}

impl PresenceTracker {
    pub fn new(deps: Arc<dyn PresenceDeps>) -> Self {
        Self { deps, state: Mutex::new(PresenceState::default()) }
    }

    fn state(&self) -> MutexGuard<'_, PresenceState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn status(&self) -> PresenceStatus {
        let active = self.is_active();
        let state = self.state();
        PresenceStatus { active, last_poll_at: state.last_poll_at, present: state.present_list(), error: state.error.clone() }
    }

    /// Vrai s'il y a lieu de demander la liste des spectateurs à Twitch.
    fn is_active(&self) -> bool {
        if !self.deps.is_enabled() || !self.deps.can_list_viewers() {
            return false;
        }
        let rules = self.deps.rules();
        let live = self.deps.is_live();
        viewer_rules(&rules).any(|rule| rule.applies(live))
    }

    /// Nouveau direct : tout le monde peut de nouveau déclencher son alerte.
    pub fn reset_session(&self) {
        let changed = {
            let mut state = self.state();
            state.last_alert.clear();
            state.spoke.clear();
            state.set_present(Vec::new())
        };
        if let Some(present) = changed {
            self.deps.on_change(&present);
        }
    }

    /// Compare la liste des spectateurs aux listes de stars. Ne lève jamais.
    pub async fn poll(&self) {
        let enabled = self.deps.is_enabled();
        let cleared = {
            let mut state = self.state();
            if state.polling {
                return;
            }
            if enabled {
                state.polling = true;
                None
            } else {
                Some(state.set_present(Vec::new()))
            }
        };
        if let Some(changed) = cleared {
            if let Some(present) = changed {
                self.deps.on_change(&present);
            }
            return;
        }

        let _polling = PollingGuard(self);
        if let Err(error) = self.compare().await {
            let notify = self.state().set_error(Some(format!("{error:#}")));
            if let Some(message) = notify {
                self.deps.on_error(&message);
            }
        }
    }

    async fn compare(&self) -> anyhow::Result<()> {
        let mut by_login: HashMap<String, Chatter> = HashMap::new();
        if self.is_active() {
            for chatter in self.deps.fetch_chatters().await? {
                by_login.insert(chatter.login.to_lowercase(), chatter);
            }
            let now = self.deps.now();
            let mut state = self.state();
            state.last_poll_at = Some(now);
            state.set_error(None);
        }

        let rules = self.deps.rules();
        let live = self.deps.is_live();
        let now = self.deps.now();
        let (arrivals, changed) = {
            let mut state = self.state();
            let mut next = Vec::new();
            let mut arrivals = Vec::new();
            for rule in viewer_rules(&rules) {
                if !rule.applies(live) {
                    continue;
                }
                for login in rule.logins {
                    if let Some(listed) = by_login.get(login) {
                        insert_present(&mut next, login, listed.clone());
                        if state.fire_if_due(&rule, login, now) {
                            arrivals.push((rule.rule.clone(), listed.clone()));
                        }
                        continue;
                    }
                    let recent = state.spoke.get(login).filter(|(_, at)| now - at < SPOKE_TTL_MS).map(|(chatter, _)| chatter.clone());
                    if let Some(chatter) = recent {
                        insert_present(&mut next, login, chatter);
                    }
                }
            }
            (arrivals, state.set_present(next))
        };

        for (rule, chatter) in &arrivals {
            self.deps.on_arrival(rule, chatter);
        }
        if let Some(present) = changed {
            self.deps.on_change(&present);
        }
        Ok(())
    }

    /// Un message dans le chat prouve la présence : l'alerte part sans attendre le prochain relevé.
    pub fn note_chatter(&self, login: &str, display_name: &str) {
        if !self.deps.is_enabled() {
            return;
        }
        let normalized = login.to_lowercase();
        let chatter = Chatter { login: normalized.clone(), display_name: display_name.to_string() };
        let rules = self.deps.rules();
        let live = self.deps.is_live();
        let now = self.deps.now();

        let (arrivals, changed) = {
            let mut state = self.state();
            let mut matched = false;
            let mut arrivals = Vec::new();
            for rule in viewer_rules(&rules) {
                if !rule.applies(live) || !rule.logins.contains(&normalized) {
                    continue;
                }
                matched = true;
                if state.fire_if_due(&rule, &normalized, now) {
                    arrivals.push(rule.rule.clone());
                }
            }
            let changed = if matched {
                state.spoke.insert(normalized.clone(), (chatter.clone(), now));
                if state.present.iter().any(|(known, _)| *known == normalized) {
                    None
                } else {
                    let mut next = state.present.clone();
                    next.push((normalized.clone(), chatter.clone()));
                    state.set_present(next)
                }
            } else {
                None
            };
            (arrivals, changed)
        };

        for rule in &arrivals {
            self.deps.on_arrival(rule, &chatter);
        }
        if let Some(present) = changed {
            self.deps.on_change(&present);
        }
    }
}
