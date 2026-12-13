// Port de alert-sounds.test.ts : laquelle joue pour qui, et ce que le serveur accepte de servir.
use std::collections::BTreeMap;
use std::sync::Arc;

use obscontrol_bot::{
    AlertMedia, AlertRule, AlertSoundCue, AlertTrigger, BotEngine, BotEventType, BotSettings, DEFAULT_SOUND_MAX_SEC, Permission,
    PersonalSound, Viewer, default_bot_settings, resolve_alert_media, sound_cue_for_event, sound_cue_for_rule, upsert_alert_rule,
};
use serde_json::json;

use crate::common::{Fake, engine};

fn rule() -> AlertRule {
    AlertRule {
        id: "stars".to_string(),
        name: "Stars".to_string(),
        enabled: true,
        trigger: AlertTrigger::ViewerJoined {
            logins: ["zerator", "squeezie", "gotaga"].map(String::from).to_vec(),
            only_when_live: true,
            cooldown_min: 180.0,
        },
        label: String::new(),
        message: String::new(),
        chat_message: String::new(),
        media_path: String::new(),
        duration_sec: 6.0,
        sound_path: None,
        sound_volume: None,
        personal_sounds: None,
        sound_max_sec: None,
    }
}

fn with_sounds() -> AlertRule {
    let mut personal = BTreeMap::new();
    personal.insert("zerator".to_string(), PersonalSound { path: "C:/musiques/zerator.mp3".to_string(), volume: Some(25.0) });
    personal.insert("squeezie".to_string(), PersonalSound { path: "C:/musiques/squeezie.ogg".to_string(), volume: None });
    AlertRule { sound_path: Some("C:/musiques/liste.mp3".to_string()), sound_volume: Some(50.0), personal_sounds: Some(personal), ..rule() }
}

fn cue(key: &str, volume: f64, max_sec: f64) -> Option<AlertSoundCue> {
    Some(AlertSoundCue { key: key.to_string(), volume, max_sec })
}

fn media(path: &str, sound: Option<&str>) -> AlertMedia {
    AlertMedia { media_path: path.to_string(), duration_sec: 6.0, sound_path: sound.map(String::from) }
}

mod quelle_musique_pour_qui {
    use super::*;

    #[test]
    fn une_personne_avec_sa_musique_entend_la_sienne_a_son_volume() {
        assert_eq!(sound_cue_for_rule(&with_sounds(), "zerator"), cue("sound:stars:zerator", 0.25, DEFAULT_SOUND_MAX_SEC));
    }

    #[test]
    fn sans_volume_precise_elle_joue_a_fond() {
        assert_eq!(sound_cue_for_rule(&with_sounds(), "squeezie").unwrap().volume, 1.0);
    }

    #[test]
    fn les_autres_ont_la_musique_de_la_liste_au_volume_de_la_liste() {
        assert_eq!(sound_cue_for_rule(&with_sounds(), "gotaga"), cue("sound:stars", 0.5, DEFAULT_SOUND_MAX_SEC));
    }

    #[test]
    fn le_pseudo_ne_depend_pas_de_la_casse() {
        assert_eq!(sound_cue_for_rule(&with_sounds(), "ZeratoR").unwrap().key, "sound:stars:zerator");
    }

    #[test]
    fn sans_aucune_musique_pas_de_son() {
        assert_eq!(sound_cue_for_rule(&rule(), "zerator"), None);
        assert_eq!(sound_cue_for_rule(&AlertRule { sound_path: Some(String::new()), ..rule() }, "zerator"), None);
    }

    #[test]
    fn la_limite_de_duree_suit_la_regle_et_un_volume_hors_limites_est_ramene() {
        let rule = AlertRule { sound_path: Some("a.mp3".to_string()), sound_max_sec: Some(12.0), sound_volume: Some(500.0), ..rule() };
        assert_eq!(sound_cue_for_rule(&rule, "x"), cue("sound:stars", 1.0, 12.0));
    }

    #[test]
    fn une_regle_enregistree_avant_l_ajout_des_musiques_continue_de_fonctionner() {
        let old: AlertRule = serde_json::from_value(json!({
            "id": "stars", "name": "Stars", "enabled": true,
            "trigger": {"type": "viewer_joined", "logins": ["zerator"], "onlyWhenLive": true, "cooldownMin": 180},
            "label": "", "message": "", "chatMessage": "", "mediaPath": "", "durationSec": 6,
        }))
        .unwrap();
        assert_eq!(sound_cue_for_rule(&old, "zerator"), None);
    }

    #[test]
    fn un_evenement_joue_sa_musique_s_il_en_a_une() {
        let with_sound = AlertMedia { media_path: String::new(), duration_sec: 6.0, sound_path: Some("f.mp3".to_string()) };
        assert_eq!(sound_cue_for_event(BotEventType::Follow, Some(&with_sound)), cue("event-sound:follow", 1.0, DEFAULT_SOUND_MAX_SEC));
        assert_eq!(sound_cue_for_event(BotEventType::Follow, Some(&media("v.webm", None))), None);
        assert_eq!(sound_cue_for_event(BotEventType::Follow, None), None);
    }
}

mod fichiers_servis_a_l_overlay {
    use super::*;

    fn settings() -> BotSettings {
        let mut value = default_bot_settings();
        let video = AlertRule {
            id: "video".to_string(),
            media_path: "C:/videos/alerte.webm".to_string(),
            trigger: AlertTrigger::ChatKeyword { keywords: vec!["a".to_string()], permission: Permission::Everyone, cooldown_sec: 1.0 },
            ..rule()
        };
        value.alert_rules = vec![with_sounds(), video];
        value.alerts.insert(BotEventType::Follow, media("C:/videos/follow.webm", Some("C:/musiques/follow.mp3")));
        value.alerts.insert(BotEventType::Raid, media("", Some("C:/musiques/raid.mp3")));
        value
    }

    #[test]
    fn chaque_cle_donne_le_bon_fichier() {
        for (key, file) in [
            ("sound:stars:zerator", "C:/musiques/zerator.mp3"),
            ("sound:stars:squeezie", "C:/musiques/squeezie.ogg"),
            ("sound:stars", "C:/musiques/liste.mp3"),
            ("rule:video", "C:/videos/alerte.webm"),
            ("follow", "C:/videos/follow.webm"),
            ("event-sound:follow", "C:/musiques/follow.mp3"),
            ("event-sound:raid", "C:/musiques/raid.mp3"),
        ] {
            assert_eq!(resolve_alert_media(&settings(), key).as_deref(), Some(file), "{key}");
        }
    }

    #[test]
    fn les_autres_cles_ne_servent_rien() {
        for key in [
            "sound:stars:inconnu",
            "sound:inconnue",
            "sound:inconnue:zerator",
            "rule:inconnue",
            "subscribe",
            "raid", // ce raid n'a qu'une musique
            "event-sound:subscribe",
            "../../secrets.bin",
            "preview:1234",
            "",
            // Noms hérités de tout objet JavaScript : ils ne doivent rien renvoyer.
            "constructor",
            "__proto__",
            "event-sound:constructor",
            "sound:stars:constructor",
            "sound:stars:__proto__",
        ] {
            assert_eq!(resolve_alert_media(&settings(), key), None, "{key}");
        }
    }
}

mod enregistrement {
    use super::*;

    fn trigger(logins: &[&str]) -> serde_json::Value {
        json!({"type": "viewer_joined", "logins": logins, "onlyWhenLive": true, "cooldownMin": 60})
    }

    #[test]
    fn nettoie_les_pseudos_des_musiques_et_une_personne_retiree_emporte_sa_musique() {
        let mut value = default_bot_settings();
        let saved = upsert_alert_rule(
            &mut value,
            &json!({
                "name": "Stars",
                "trigger": trigger(&["@ZeratoR", "squeezie"]),
                "personalSounds": {"@ZeratoR": {"path": "z.mp3", "volume": 40}, "squeezie": {"path": "s.mp3"}, "parti": {"path": "p.mp3"}},
            }),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&saved.personal_sounds).unwrap(),
            json!({"zerator": {"path": "z.mp3", "volume": 40}, "squeezie": {"path": "s.mp3"}})
        );

        let changed = upsert_alert_rule(&mut value, &json!({"id": saved.id, "trigger": trigger(&["squeezie"])})).unwrap();
        assert_eq!(serde_json::to_value(&changed.personal_sounds).unwrap(), json!({"squeezie": {"path": "s.mp3"}}));
    }

    #[test]
    fn un_volume_ou_une_limite_invalide_est_refuse() {
        let mut value = default_bot_settings();
        let input = json!({"name": "x", "trigger": trigger(&["a"]), "personalSounds": {"a": {"path": "a.mp3", "volume": 200}}});
        assert!(upsert_alert_rule(&mut value, &input).unwrap_err().contains("Règle invalide"));
        let input = json!({"name": "x", "trigger": trigger(&["a"]), "soundMaxSec": 0});
        assert!(upsert_alert_rule(&mut value, &input).unwrap_err().contains("Règle invalide"));
    }

    #[test]
    fn une_regle_par_mot_cle_n_a_pas_de_musique_par_personne() {
        let mut value = default_bot_settings();
        let saved = upsert_alert_rule(
            &mut value,
            &json!({
                "name": "x",
                "trigger": {"type": "chat_keyword", "keywords": ["a"], "permission": "everyone", "cooldownSec": 1},
                "soundPath": "a.mp3",
                "personalSounds": {"a": {"path": "b.mp3"}},
            }),
        )
        .unwrap();
        assert_eq!(saved.personal_sounds, None);
        assert_eq!(saved.sound_path.as_deref(), Some("a.mp3"));
    }
}

mod alertes_produites_par_le_moteur {
    use super::*;

    fn bot_with(rules: Vec<AlertRule>, alerts: BTreeMap<BotEventType, AlertMedia>) -> (Arc<Fake>, BotEngine) {
        let fake = Fake::minimal();
        let mut value = default_bot_settings();
        value.alert_rules = rules;
        value.alerts = alerts;
        let bot = engine(&fake, value);
        (fake, bot)
    }

    fn who(login: &str, display_name: &str) -> Viewer {
        Viewer { login: login.to_string(), display_name: display_name.to_string(), avatar_url: None }
    }

    #[tokio::test]
    async fn une_arrivee_emporte_la_musique_de_cette_personne() {
        let (fake, bot) = bot_with(vec![with_sounds()], BTreeMap::new());
        bot.fire_alert_rule(&with_sounds(), who("zerator", "ZeratoR"), false).await.unwrap();
        bot.fire_alert_rule(&with_sounds(), who("gotaga", "Gotaga"), false).await.unwrap();
        let keys: Vec<String> = fake.state().alerts.iter().map(|alert| alert.sound.clone().unwrap().key).collect();
        assert_eq!(keys, ["sound:stars:zerator", "sound:stars"]);
    }

    #[tokio::test]
    async fn le_chemin_du_fichier_n_est_jamais_envoye_a_l_overlay() {
        let (fake, bot) = bot_with(vec![with_sounds()], BTreeMap::new());
        bot.fire_alert_rule(&with_sounds(), who("zerator", "ZeratoR"), false).await.unwrap();
        let sent = serde_json::to_string(&fake.state().alerts[0]).unwrap();
        assert!(!sent.contains("C:/musiques"), "{sent}");
    }

    #[test]
    fn un_evenement_avec_une_musique_seule_la_joue_sans_media_a_afficher() {
        let alerts = BTreeMap::from([(BotEventType::Raid, media("", Some("r.mp3")))]);
        let (_fake, bot) = bot_with(Vec::new(), alerts);
        let alert = bot.event_alert(BotEventType::Raid, "Quelqu'un".to_string(), Some(12.0), None);
        let sent = serde_json::to_value(&alert).unwrap();
        assert_eq!(sent["type"], json!("raid"));
        assert_eq!(sent["user"], json!("Quelqu'un"));
        assert_eq!(sent["amount"], json!(12));
        assert_eq!(sent["sound"]["key"], json!("event-sound:raid"));
        assert_eq!(alert.media_key, None);
    }

    #[test]
    fn un_evenement_avec_un_media_garde_sa_cle() {
        let alerts = BTreeMap::from([(BotEventType::Follow, media("f.webm", None))]);
        let (_fake, bot) = bot_with(Vec::new(), alerts);
        let alert = bot.event_alert(BotEventType::Follow, "A".to_string(), None, None);
        assert_eq!(alert.media_key.as_deref(), Some("follow"));
        assert_eq!(alert.sound, None);
    }
}
