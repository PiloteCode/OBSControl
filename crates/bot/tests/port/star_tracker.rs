// Port de star-tracker.test.ts : Star tracker, règles d'alerte personnalisées et widgets.
use std::sync::{Arc, Mutex, MutexGuard};

use obscontrol_bot::{
    AlertMedia, AlertRule, AlertTrigger, BotAlertType, BotEngine, BoxFuture, ChatMessage, Chatter, CustomWidget, Permission, PresenceDeps,
    PresenceTracker, Viewer, default_bot_settings, normalize_login, render_widget_page, upsert_alert_rule, upsert_widget,
    validate_custom_widget, widget_templates,
};
use serde_json::json;

use crate::common::{Fake, engine, message};

const MINUTE: i64 = 60_000;

fn star_rule(logins: &[&str], cooldown_min: f64, only_when_live: bool) -> AlertRule {
    AlertRule {
        id: "stars".to_string(),
        name: "Stars".to_string(),
        enabled: true,
        trigger: AlertTrigger::ViewerJoined {
            logins: logins.iter().map(|login| login.to_string()).collect(),
            only_when_live,
            cooldown_min,
        },
        label: "Une star est là".to_string(),
        message: "$(user) regarde".to_string(),
        chat_message: String::new(),
        media_path: String::new(),
        duration_sec: 6.0,
        sound_path: None,
        sound_volume: None,
        personal_sounds: None,
        sound_max_sec: None,
    }
}

fn default_star_rule() -> AlertRule {
    star_rule(&["zerator", "squeezie"], 180.0, true)
}

struct TrackerState {
    chatters: Vec<Chatter>,
    rules: Vec<AlertRule>,
    live: bool,
    now: i64,
    enabled: bool,
    can_list: bool,
    fetches: usize,
    fail: Option<String>,
    arrivals: Vec<(String, String)>,
    changes: Vec<Vec<String>>,
    errors: Vec<String>,
}

struct Deps(Mutex<TrackerState>);

impl Deps {
    fn state(&self) -> MutexGuard<'_, TrackerState> {
        self.0.lock().unwrap()
    }
}

impl PresenceDeps for Deps {
    fn fetch_chatters(&self) -> BoxFuture<'_, anyhow::Result<Vec<Chatter>>> {
        Box::pin(async move {
            // Comme await en JavaScript : le relevé laisse la main avant de répondre.
            tokio::task::yield_now().await;
            let mut state = self.state();
            state.fetches += 1;
            match &state.fail {
                Some(error) => Err(anyhow::anyhow!(error.clone())),
                None => Ok(state.chatters.clone()),
            }
        })
    }

    fn rules(&self) -> Vec<AlertRule> {
        self.state().rules.clone()
    }

    fn is_live(&self) -> bool {
        self.state().live
    }

    fn is_enabled(&self) -> bool {
        self.state().enabled
    }

    fn can_list_viewers(&self) -> bool {
        self.state().can_list
    }

    fn on_arrival(&self, rule: &AlertRule, chatter: &Chatter) {
        self.state().arrivals.push((rule.id.clone(), chatter.login.clone()));
    }

    fn on_change(&self, present: &[Chatter]) {
        self.state().changes.push(present.iter().map(|chatter| chatter.login.clone()).collect());
    }

    fn on_error(&self, message: &str) {
        self.state().errors.push(message.to_string());
    }

    fn now(&self) -> i64 {
        self.state().now
    }
}

fn tracker(chatters: Vec<Chatter>, rules: Vec<AlertRule>, live: bool) -> (PresenceTracker, Arc<Deps>) {
    let deps = Arc::new(Deps(Mutex::new(TrackerState {
        chatters,
        rules,
        live,
        now: 1_000_000,
        enabled: true,
        can_list: true,
        fetches: 0,
        fail: None,
        arrivals: Vec::new(),
        changes: Vec::new(),
        errors: Vec::new(),
    })));
    (PresenceTracker::new(deps.clone()), deps)
}

fn viewer(login: &str) -> Chatter {
    Chatter { login: login.to_string(), display_name: login.to_uppercase() }
}

fn present(presence: &PresenceTracker) -> Vec<String> {
    presence.status().present.into_iter().map(|chatter| chatter.login).collect()
}

fn arrival(rule: &str, login: &str) -> (String, String) {
    (rule.to_string(), login.to_string())
}

#[test]
fn normalize_login_nettoie_les_saisies() {
    for (input, expected) in [
        ("Pilote_Production", "pilote_production"),
        ("@ZeratoR", "zerator"),
        ("  gotaga ", "gotaga"),
        ("https://www.twitch.tv/Squeezie", "squeezie"),
        ("https://twitch.tv/squeezie/about?x=1", "squeezie"),
        ("http://twitch.tv/inoxtag#top", "inoxtag"),
    ] {
        assert_eq!(normalize_login(input), expected, "{input}");
    }
}

mod detection {
    use super::*;

    #[tokio::test]
    async fn declenche_l_alerte_quand_une_personne_de_la_liste_arrive_et_seulement_elle() {
        let (presence, deps) = tracker(vec![viewer("quelquun")], vec![default_star_rule()], true);
        presence.poll().await;
        assert!(deps.state().arrivals.is_empty());

        deps.state().chatters = vec![viewer("quelquun"), viewer("zerator")];
        presence.poll().await;
        assert_eq!(deps.state().arrivals, [arrival("stars", "zerator")]);
        assert_eq!(present(&presence), ["zerator"]);
    }

    #[tokio::test]
    async fn une_presence_continue_ne_redeclenche_pas() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        for _ in 0..5 {
            presence.poll().await;
        }
        assert_eq!(deps.state().arrivals.len(), 1);
    }

    #[tokio::test]
    async fn respecte_le_delai_quand_la_personne_part_et_revient() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        presence.poll().await;

        deps.state().chatters = Vec::new();
        deps.state().now += 10 * MINUTE;
        presence.poll().await;
        deps.state().chatters = vec![viewer("zerator")];
        deps.state().now += 10 * MINUTE;
        presence.poll().await;
        assert_eq!(deps.state().arrivals.len(), 1);

        deps.state().chatters = Vec::new();
        presence.poll().await;
        deps.state().now += 180 * MINUTE;
        deps.state().chatters = vec![viewer("zerator")];
        presence.poll().await;
        assert_eq!(deps.state().arrivals.len(), 2);
    }

    #[tokio::test]
    async fn hors_direct_une_regle_pendant_le_direct_ne_fait_rien_et_ne_sollicite_pas_twitch() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], false);
        presence.poll().await;
        assert!(deps.state().arrivals.is_empty());
        assert_eq!(deps.state().fetches, 0);
        assert!(!presence.status().active);

        deps.state().live = true;
        presence.poll().await;
        assert_eq!(deps.state().arrivals.len(), 1);
    }

    #[tokio::test]
    async fn une_regle_sans_condition_de_direct_fonctionne_hors_direct() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![star_rule(&["zerator"], 180.0, false)], false);
        presence.poll().await;
        assert_eq!(deps.state().arrivals.len(), 1);
    }

    #[tokio::test]
    async fn une_regle_desactivee_ne_fait_rien() {
        let rule = AlertRule { enabled: false, ..default_star_rule() };
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![rule], true);
        presence.poll().await;
        presence.note_chatter("zerator", "ZeratoR");
        assert!(deps.state().arrivals.is_empty());
        assert_eq!(deps.state().fetches, 0);
    }

    #[tokio::test]
    async fn plusieurs_listes_chacune_declenche_sa_propre_alerte() {
        let rules = vec![
            AlertRule { id: "a".to_string(), ..star_rule(&["zerator"], 180.0, true) },
            AlertRule { id: "b".to_string(), ..star_rule(&["zerator", "gotaga"], 180.0, true) },
        ];
        let (presence, deps) = tracker(vec![viewer("zerator")], rules, true);
        presence.poll().await;
        let mut rules: Vec<String> = deps.state().arrivals.iter().map(|(rule, _)| rule.clone()).collect();
        rules.sort();
        assert_eq!(rules, ["a", "b"]);
    }

    #[tokio::test]
    async fn un_message_dans_le_chat_declenche_sans_attendre_et_une_seule_fois() {
        let (presence, deps) = tracker(Vec::new(), vec![default_star_rule()], true);
        presence.note_chatter("ZeratoR", "ZeratoR");
        assert_eq!(deps.state().arrivals, [arrival("stars", "zerator")]);
        assert_eq!(deps.state().changes.last().unwrap(), &["zerator"]);

        // Twitch ne l'a pas encore dans sa liste : la personne ne disparaît pas pour autant, et pas de seconde alerte.
        presence.poll().await;
        presence.note_chatter("zerator", "ZeratoR");
        assert_eq!(deps.state().arrivals.len(), 1);
        assert_eq!(present(&presence), ["zerator"]);

        deps.state().now += 6 * MINUTE;
        presence.poll().await;
        assert!(presence.status().present.is_empty());
    }

    #[tokio::test]
    async fn sans_autorisation_de_lire_la_liste_le_chat_reste_detecte_et_twitch_n_est_pas_sollicite() {
        let (presence, deps) = tracker(vec![viewer("squeezie")], vec![default_star_rule()], true);
        deps.state().can_list = false;
        presence.poll().await;
        assert_eq!(deps.state().fetches, 0);
        assert!(deps.state().arrivals.is_empty());

        presence.note_chatter("zerator", "ZeratoR");
        assert_eq!(deps.state().arrivals, [arrival("stars", "zerator")]);
        presence.poll().await;
        assert_eq!(present(&presence), ["zerator"]);
    }

    #[tokio::test]
    async fn bot_desactive_rien_ne_part_meme_depuis_le_chat() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        deps.state().enabled = false;
        presence.poll().await;
        presence.note_chatter("zerator", "ZeratoR");
        assert!(deps.state().arrivals.is_empty());
        assert_eq!(deps.state().fetches, 0);
    }

    #[tokio::test]
    async fn un_nouveau_direct_remet_les_compteurs_a_zero() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        presence.poll().await;
        presence.reset_session();
        presence.poll().await;
        assert_eq!(deps.state().arrivals.len(), 2);
    }

    #[tokio::test]
    async fn une_panne_de_twitch_est_signalee_une_fois_sans_lever_ni_perdre_les_presents() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        presence.poll().await;

        deps.state().fail = Some("Twitch indisponible".to_string());
        presence.poll().await;
        presence.poll().await;
        assert_eq!(deps.state().errors, ["Twitch indisponible"]);
        assert_eq!(presence.status().error.as_deref(), Some("Twitch indisponible"));
        assert_eq!(presence.status().present.len(), 1);

        deps.state().fail = None;
        presence.poll().await;
        assert_eq!(presence.status().error, None);
        assert_eq!(deps.state().arrivals.len(), 1);
    }

    #[tokio::test]
    async fn deux_releves_simultanes_ne_declenchent_pas_deux_alertes() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        futures_util::join!(presence.poll(), presence.poll(), presence.poll());
        assert_eq!(deps.state().fetches, 1);
        assert_eq!(deps.state().arrivals.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn le_releve_passe_d_une_tache_a_l_autre() {
        let (presence, deps) = tracker(vec![viewer("zerator")], vec![default_star_rule()], true);
        let presence = Arc::new(presence);
        let task = tokio::spawn({
            let presence = presence.clone();
            async move { presence.poll().await }
        });
        task.await.unwrap();
        assert_eq!(deps.state().arrivals.len(), 1);
    }
}

mod regles_et_widgets_enregistrement {
    use super::*;

    #[test]
    fn cree_une_regle_genere_son_identifiant_nettoie_la_liste() {
        let mut settings = default_bot_settings();
        let saved = upsert_alert_rule(
            &mut settings,
            &json!({
                "name": "Stars",
                "trigger": {"type": "viewer_joined", "logins": ["@ZeratoR", "https://www.twitch.tv/zerator", " squeezie ", ""], "onlyWhenLive": true, "cooldownMin": 180},
            }),
        )
        .unwrap();
        assert_eq!(saved.id.len(), 8);
        let AlertTrigger::ViewerJoined { logins, .. } = &saved.trigger else { panic!("déclencheur inattendu") };
        assert_eq!(logins, &["zerator", "squeezie"]);
        assert!(saved.enabled);
        assert_eq!(saved.duration_sec, 6.0);
        assert_eq!(settings.alert_rules, [saved]);
    }

    #[test]
    fn une_modification_partielle_garde_le_reste() {
        let mut settings = default_bot_settings();
        settings.alert_rules = vec![default_star_rule()];
        let saved = upsert_alert_rule(&mut settings, &json!({"id": "stars", "enabled": false})).unwrap();
        assert!(!saved.enabled);
        assert_eq!(saved.name, "Stars");
        assert_eq!(settings.alert_rules.len(), 1);
    }

    #[test]
    fn refuse_une_regle_invalide_avec_un_message_lisible_sans_rien_changer() {
        let mut settings = default_bot_settings();
        let trigger = json!({"type": "viewer_joined", "logins": [], "onlyWhenLive": true, "cooldownMin": 1});
        let error = upsert_alert_rule(&mut settings, &json!({"name": "", "trigger": trigger})).unwrap_err();
        assert!(error.contains("Règle invalide"), "{error}");
        let error = upsert_alert_rule(&mut settings, &json!({"name": "x"})).unwrap_err();
        assert!(error.contains("Règle invalide"), "{error}");
        assert!(settings.alert_rules.is_empty());
    }

    #[test]
    fn cree_et_modifie_un_widget() {
        let mut settings = default_bot_settings();
        let created = upsert_widget(&mut settings, &json!({"name": "Compteur", "html": "<b>0</b>"})).unwrap();
        assert_eq!((created.width, created.height, created.css.as_str(), created.js.as_str()), (600.0, 200.0, "", ""));
        let changed = upsert_widget(&mut settings, &json!({"id": created.id, "width": 320})).unwrap();
        assert_eq!((changed.name.as_str(), changed.html.as_str(), changed.width), ("Compteur", "<b>0</b>", 320.0));
        assert_eq!(settings.widgets.len(), 1);
        let error = upsert_widget(&mut settings, &json!({"name": "Trop petit", "width": 1})).unwrap_err();
        assert!(error.contains("Widget invalide"), "{error}");
        assert_eq!(settings.widgets.len(), 1);
    }

    #[test]
    fn les_modeles_de_widgets_sont_tous_valides() {
        let templates = widget_templates();
        assert!(templates.len() > 2);
        for template in templates {
            assert_eq!(validate_custom_widget(&serde_json::to_value(&template).unwrap()), Ok(()), "{}", template.id);
        }
    }
}

mod page_de_widget {
    use super::*;

    fn widget(name: &str, html: &str, css: &str, js: &str) -> CustomWidget {
        CustomWidget {
            id: "w".to_string(),
            name: name.to_string(),
            html: html.to_string(),
            css: css.to_string(),
            js: js.to_string(),
            width: 600.0,
            height: 200.0,
        }
    }

    #[test]
    fn contient_le_code_du_widget_et_fournit_obscontrol_avant_lui() {
        let page = render_widget_page(&widget("Test", "<div id=\"a\"></div>", "#a{color:red}", "OBSControl.on(\"alert\",()=>{})"));
        assert!(page.contains("<div id=\"a\"></div>"));
        assert!(page.contains("#a{color:red}"));
        assert!(page.find("window.OBSControl=").unwrap() < page.find("OBSControl.on(\"alert\"").unwrap());
    }

    #[test]
    fn le_code_ne_peut_pas_fermer_sa_balise_ni_le_nom_sortir_du_titre() {
        let page = render_widget_page(&widget(
            "</title><script>alert(1)</script>",
            "",
            "</style><script>alert(2)</script>",
            "var a=\"</script><script>alert(3)</script>\"",
        ));
        assert!(!page.contains("</title><script>"));
        assert!(!page.contains("</style><script>alert(2)"));
        assert!(!page.contains("\"</script><script>alert(3)"));
    }
}

mod moteur_regles_personnalisees {
    use super::*;

    fn bot_with(rules: Vec<AlertRule>) -> (Arc<Fake>, BotEngine) {
        let fake = Fake::minimal();
        let mut settings = default_bot_settings();
        settings.alert_rules = rules;
        let bot = engine(&fake, settings);
        (fake, bot)
    }

    fn keyword_rule(permission: Permission, cooldown_sec: f64) -> AlertRule {
        AlertRule {
            id: "mot".to_string(),
            trigger: AlertTrigger::ChatKeyword { keywords: vec!["Clé magique".to_string()], permission, cooldown_sec },
            ..default_star_rule()
        }
    }

    #[tokio::test]
    async fn produit_une_alerte_complete_et_ecrit_dans_le_chat() {
        let (fake, bot) = bot_with(Vec::new());
        let rule = AlertRule {
            message: "$(user) ($(login)) regarde $(channel)".to_string(),
            chat_message: "Salut $(user) !".to_string(),
            media_path: "C:/a.webm".to_string(),
            ..default_star_rule()
        };
        let who =
            Viewer { login: "zerator".to_string(), display_name: "ZeratoR".to_string(), avatar_url: Some("https://x/y.png".to_string()) };
        bot.fire_alert_rule(&rule, who, false).await.unwrap();
        let alert = fake.state().alerts[0].clone();
        assert_eq!(alert.kind, BotAlertType::Custom);
        assert_eq!(alert.rule_id.as_deref(), Some("stars"));
        assert_eq!(alert.label.as_deref(), Some("Une star est là"));
        assert_eq!(alert.user, "ZeratoR");
        assert_eq!(alert.message.as_deref(), Some("ZeratoR (zerator) regarde Pilote_Production"));
        assert_eq!(alert.duration_sec, Some(6.0));
        assert_eq!(alert.avatar_url.as_deref(), Some("https://x/y.png"));
        assert_eq!(alert.media_key.as_deref(), Some("rule:stars"));
        assert_eq!(alert.media, Some(AlertMedia { media_path: "C:/a.webm".to_string(), duration_sec: 6.0, sound_path: None }));
        assert_eq!(fake.texts(), ["Salut ZeratoR !"]);

        // Ce qui part vers l'overlay garde les noms de la version TypeScript.
        let sent = serde_json::to_value(&alert).unwrap();
        assert_eq!(sent["type"], json!("custom"));
        assert_eq!(sent["ruleId"], json!("stars"));
        assert_eq!(sent["mediaKey"], json!("rule:stars"));
        assert_eq!(sent["durationSec"], json!(6));
        assert_eq!(sent["avatarUrl"], json!("https://x/y.png"));
        assert!(sent.get("amount").is_none());
    }

    #[tokio::test]
    async fn un_essai_n_ecrit_rien_dans_le_chat() {
        let (fake, bot) = bot_with(Vec::new());
        let rule = AlertRule { chat_message: "Salut !".to_string(), ..default_star_rule() };
        let who = Viewer { login: "a".to_string(), display_name: "A".to_string(), avatar_url: None };
        bot.fire_alert_rule(&rule, who, true).await.unwrap();
        assert_eq!(fake.state().alerts.len(), 1);
        assert!(fake.texts().is_empty());
    }

    #[tokio::test]
    async fn un_mot_cle_declenche_sans_tenir_compte_de_la_casse_ni_des_accents() {
        let (fake, bot) = bot_with(vec![keyword_rule(Permission::Everyone, 60.0)]);
        bot.handle_message(message("hello")).await;
        assert!(fake.state().alerts.is_empty());
        bot.handle_message(message("voici la CLE MAGIQUE !")).await;
        assert_eq!(fake.state().alerts.len(), 1);
        let alert = fake.state().alerts[0].clone();
        assert_eq!((alert.rule_id.as_deref(), alert.user.as_str()), (Some("mot"), "Viewer"));
    }

    #[tokio::test]
    async fn un_mot_cle_respecte_son_delai_et_la_permission_demandee() {
        let (open, bot) = bot_with(vec![keyword_rule(Permission::Everyone, 60.0)]);
        bot.handle_message(message("clé magique")).await;
        bot.handle_message(message("clé magique")).await;
        assert_eq!(open.state().alerts.len(), 1);

        let (closed, bot) = bot_with(vec![keyword_rule(Permission::Moderator, 60.0)]);
        bot.handle_message(message("clé magique")).await;
        assert!(closed.state().alerts.is_empty());
        bot.handle_message(ChatMessage { is_moderator: true, ..message("clé magique") }).await;
        assert_eq!(closed.state().alerts.len(), 1);
    }

    #[tokio::test]
    async fn une_regle_de_mot_cle_desactivee_ne_fait_rien() {
        let (fake, bot) = bot_with(vec![AlertRule { enabled: false, ..keyword_rule(Permission::Everyone, 60.0) }]);
        bot.handle_message(message("clé magique")).await;
        assert!(fake.state().alerts.is_empty());
    }
}
