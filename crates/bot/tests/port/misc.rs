// Port des parties de misc.test.ts qui concernent le bot.
use chrono::{DateTime, NaiveDate, Utc};
use obscontrol_bot::{
    ChatMessage, Permission, Resolution, extract_link_domains, format_duration, format_since, has_permission, random_between,
    render_template, sanitize_outgoing, to_chat_message,
};
use serde_json::json;

fn date(text: &str) -> DateTime<Utc> {
    match DateTime::parse_from_rfc3339(text) {
        Ok(date) => date.with_timezone(&Utc),
        Err(_) => NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc(),
    }
}

mod modeles_de_messages {
    use super::*;

    #[tokio::test]
    async fn resout_plusieurs_variables_y_compris_asynchrones() {
        let result = render_template("$(a) et $(b x y)", |name, argument| {
            let value = if name == "a" { "A".to_string() } else { format!("B:{argument}") };
            Resolution::Pending(Box::pin(async move { Ok(value) }))
        })
        .await
        .unwrap();
        assert_eq!(result, "A et B:x y");
    }

    #[tokio::test]
    async fn ne_reinterprete_pas_une_valeur_fournie_par_un_spectateur() {
        let result = render_template("$(args)", |_, _| Resolution::Ready("$(secret)".to_string())).await.unwrap();
        assert_eq!(result, "$(secret)");
    }

    #[tokio::test]
    async fn une_variable_sans_reponse_reste_telle_quelle() {
        let result = render_template("$(a) $(B 1)", |name, _| match name {
            "b" => Resolution::Ready("b".to_string()),
            _ => Resolution::Unknown,
        })
        .await
        .unwrap();
        assert_eq!(result, "$(a) b");
    }

    #[test]
    fn tirage_dans_les_bornes() {
        assert_eq!(random_between("1 6", || 0.0).as_deref(), Some("1"));
        assert_eq!(random_between("1 6", || 0.999).as_deref(), Some("6"));
        assert_eq!(random_between("6 1", rand::random), None);
        assert_eq!(random_between("abc", rand::random), None);
    }

    #[test]
    fn durees() {
        assert_eq!(format_duration(5.0 * 60_000.0), "5 min");
        assert_eq!(format_duration(65.0 * 60_000.0), "1 h 05");
        assert_eq!(format_since(&date("2024-01-15"), &date("2026-03-20")), "2 ans et 2 mois");
        assert_eq!(format_since(&date("2026-01-15"), &date("2026-03-20")), "2 mois");
        assert_eq!(format_since(&date("2026-03-01"), &date("2026-03-20")), "19 jours");
        assert_eq!(format_since(&date("2026-03-20T10:00:00Z"), &date("2026-03-20T12:00:00Z")), "aujourd'hui");
    }

    #[test]
    fn nettoie_les_messages_sortants() {
        assert_eq!(sanitize_outgoing("/ban toto", 500), "ban toto");
        assert_eq!(sanitize_outgoing(".timeout toto", 500), "timeout toto");
        assert_eq!(sanitize_outgoing("!autrebot", 500), "autrebot");
        assert_eq!(sanitize_outgoing("ligne\nsuivante", 500), "ligne suivante");
        assert_eq!(sanitize_outgoing(&"a".repeat(600), 500).chars().count(), 500);
    }
}

mod detection_de_liens {
    use super::*;

    #[test]
    fn trouve_les_domaines() {
        let cases: [(&str, &[&str]); 3] = [
            ("va sur https://exemple.com/page", &["exemple.com"]),
            ("site.fr, et discord.gg/abc", &["site.fr", "discord.gg"]),
            ("WWW.EXEMPLE.COM", &["exemple.com"]),
        ];
        for (text, expected) in cases {
            assert_eq!(extract_link_domains(text), expected, "{text}");
        }
    }

    #[test]
    fn pas_de_lien_dans_le_texte_ordinaire() {
        for text in ["bonjour tout le monde", "ok...super", "version 1.2.3", "a.b", "fin. Puis autre"] {
            assert!(extract_link_domains(text).is_empty(), "{text}");
        }
    }
}

#[test]
fn hierarchie_des_permissions() {
    let none = ChatMessage::default();
    assert!(has_permission(&none, Permission::Everyone));
    assert!(!has_permission(&none, Permission::Subscriber));
    assert!(has_permission(&ChatMessage { is_subscriber: true, ..none.clone() }, Permission::Subscriber));
    assert!(has_permission(&ChatMessage { is_vip: true, ..none.clone() }, Permission::Subscriber));
    assert!(!has_permission(&ChatMessage { is_subscriber: true, ..none.clone() }, Permission::Vip));
    assert!(has_permission(&ChatMessage { is_moderator: true, ..none.clone() }, Permission::Vip));
    assert!(!has_permission(&ChatMessage { is_moderator: true, ..none.clone() }, Permission::Broadcaster));
    assert!(has_permission(&ChatMessage { is_broadcaster: true, ..none }, Permission::Broadcaster));
}

mod conversion_des_messages_eventsub {
    use super::*;

    #[test]
    fn lit_les_badges() {
        let message = to_chat_message(
            &json!({
                "message_id": "m",
                "chatter_user_id": "1",
                "chatter_user_login": "bob",
                "chatter_user_name": "Bob",
                "broadcaster_user_id": "9",
                "message": {"text": "salut"},
                "badges": [{"set_id": "moderator"}, {"set_id": "subscriber"}],
                "color": "#fff",
            }),
            0,
        );
        assert_eq!(
            message,
            ChatMessage {
                id: "m".to_string(),
                user_id: "1".to_string(),
                login: "bob".to_string(),
                display_name: "Bob".to_string(),
                text: "salut".to_string(),
                is_broadcaster: false,
                is_moderator: true,
                is_vip: false,
                is_subscriber: true,
                color: Some("#fff".to_string()),
                at: 0,
            }
        );
    }

    #[test]
    fn reconnait_le_streamer_meme_sans_badge() {
        let message = to_chat_message(&json!({"chatter_user_id": "9", "broadcaster_user_id": "9", "message": {"text": "x"}}), 0);
        assert!(message.is_broadcaster);
    }

    #[test]
    fn garde_le_format_json_de_la_version_typescript() {
        let message = to_chat_message(&json!({"chatter_user_id": "1", "broadcaster_user_id": "9", "color": ""}), 42);
        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            json!({"id": "", "userId": "1", "login": "", "displayName": "", "text": "", "isBroadcaster": false, "isModerator": false, "isVip": false, "isSubscriber": false, "at": 42})
        );
    }
}
