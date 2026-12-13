// Port de bot-settings.test.ts.
use obscontrol_bot::{
    AlertMedia, BotCommand, BotEventType, Permission, apply_bot_settings_patch, deep_merge, default_bot_settings, merge_bot_settings,
};
use serde_json::json;

fn command(name: &str) -> BotCommand {
    BotCommand {
        name: name.to_string(),
        aliases: Vec::new(),
        response: String::new(),
        permission: Permission::Everyone,
        cooldown_global_sec: 5.0,
        cooldown_user_sec: 0.0,
        enabled: true,
        actions: Vec::new(),
        count: 0.0,
        description: None,
    }
}

mod fusion_des_reglages {
    use super::*;

    #[test]
    fn une_modification_partielle_garde_le_reste_de_la_section() {
        let mut current = default_bot_settings();
        current.moderation.banned_words.words = vec!["mot".to_string()];
        current.moderation.timeout_sec = 300.0;

        let next = apply_bot_settings_patch(&current, &json!({"moderation": {"enabled": true}})).unwrap();

        assert!(next.moderation.enabled);
        assert_eq!(next.moderation.timeout_sec, 300.0);
        assert_eq!(next.moderation.banned_words.words, ["mot"]);
    }

    #[test]
    fn fusionne_aussi_les_sous_sections() {
        let patch = json!({"moderation": {"links": {"allowDomains": ["exemple.com"]}}});
        let next = apply_bot_settings_patch(&default_bot_settings(), &patch).unwrap();
        assert_eq!(next.moderation.links.allow_domains, ["exemple.com"]);
        assert!(next.moderation.links.enabled);
        assert_eq!(next.moderation.links.permit_sec, 60.0);
    }

    #[test]
    fn les_listes_se_remplacent() {
        assert_eq!(deep_merge(&json!({"a": [1, 2]}), &json!({"a": [3]})), json!({"a": [3]}));
    }

    #[test]
    fn ne_touche_ni_aux_commandes_ni_aux_messages_automatiques() {
        let mut current = default_bot_settings();
        current.commands = vec![command("a")];
        let patch = json!({"commands": [], "timers": [{"id": "x"}], "prefix": "?"});
        let next = apply_bot_settings_patch(&current, &patch).unwrap();
        assert_eq!(next.commands.len(), 1);
        assert!(next.timers.is_empty());
        assert_eq!(next.prefix, "?");
    }

    #[test]
    fn une_alerte_retiree_disparait() {
        let mut current = default_bot_settings();
        let media = |path: &str| AlertMedia { media_path: path.to_string(), duration_sec: 5.0, sound_path: None };
        current.alerts.insert(BotEventType::Follow, media("a.webm"));
        current.alerts.insert(BotEventType::Raid, media("b.webm"));
        let patch = json!({"alerts": {"raid": {"mediaPath": "b.webm", "durationSec": 5}}});
        let next = apply_bot_settings_patch(&current, &patch).unwrap();
        assert_eq!(next.alerts.keys().copied().collect::<Vec<_>>(), [BotEventType::Raid]);
    }

    #[test]
    fn refuse_une_valeur_invalide_avec_un_message_lisible_sans_modifier_les_reglages() {
        let current = default_bot_settings();
        let error = apply_bot_settings_patch(&current, &json!({"moderation": {"bannedWords": {"words": "pas une liste"}}})).unwrap_err();
        assert!(error.contains("invalides"), "{error}");
        assert!(current.moderation.banned_words.words.is_empty());
        let error = apply_bot_settings_patch(&current, &json!({"ai": {"permission": "admin"}})).unwrap_err();
        assert!(error.contains("invalides"), "{error}");
        let error = apply_bot_settings_patch(&current, &json!({"moderation": {"timeoutSec": -5}})).unwrap_err();
        assert!(error.contains("invalides"), "{error}");
    }

    #[test]
    fn refuse_une_action_de_recompense_hors_de_la_liste_fermee() {
        let rewards =
            json!([{"reward": "x", "message": "", "enabled": true, "actions": [{"type": "obs_request", "requestType": "StopStream"}]}]);
        let error = apply_bot_settings_patch(&default_bot_settings(), &json!({"rewards": rewards})).unwrap_err();
        assert!(error.contains("invalides"), "{error}");
    }

    #[test]
    fn ignore_une_tentative_de_pollution_de_prototype() {
        let patch: serde_json::Value = serde_json::from_str(r#"{"__proto__": {"pirate": true}, "b": 2}"#).unwrap();
        assert_eq!(deep_merge(&json!({"a": 1}), &patch), json!({"a": 1, "b": 2}));
    }

    #[test]
    fn messages_d_erreur_en_francais() {
        let current = default_bot_settings();
        let error = apply_bot_settings_patch(&current, &json!({"moderation": {"timeoutSec": -5}})).unwrap_err();
        assert_eq!(error, "Réglages du bot invalides : ✖ Trop petit : nombre doit être >=1\n  → à moderation.timeoutSec");
        let error = apply_bot_settings_patch(&current, &json!({"ai": {"permission": "admin"}})).unwrap_err();
        assert_eq!(
            error,
            "Réglages du bot invalides : ✖ Option invalide : une valeur parmi \"everyone\"|\"subscriber\"|\"vip\"|\"moderator\"|\"broadcaster\" attendue\n  → à ai.permission"
        );
        let rewards = json!([{"reward": "x", "message": "", "enabled": true, "actions": [{"type": "obs_request"}]}]);
        let error = apply_bot_settings_patch(&current, &json!({"rewards": rewards})).unwrap_err();
        assert_eq!(error, "Réglages du bot invalides : ✖ Entrée invalide\n  → à rewards[0].actions[0].type");
        let error = apply_bot_settings_patch(&current, &json!({"alerts": {"custom": {}}})).unwrap_err();
        assert_eq!(error, "Réglages du bot invalides : ✖ Clé non reconnue : \"custom\"\n  → à alerts");
    }
}

mod lecture_depuis_le_disque {
    use super::*;

    #[test]
    fn sans_fichier_valeurs_par_defaut() {
        assert_eq!(merge_bot_settings(None).unwrap(), default_bot_settings());
        assert_eq!(merge_bot_settings(Some(&json!(null))).unwrap(), default_bot_settings());
    }

    #[test]
    fn complete_un_ancien_fichier_auquel_il_manque_des_reglages() {
        let merged = merge_bot_settings(Some(&json!({"prefix": "?", "moderation": {"enabled": true}}))).unwrap();
        assert_eq!(merged.prefix, "?");
        assert!(merged.moderation.enabled);
        assert_eq!(merged.moderation.links.permit_sec, 60.0);
        assert_eq!(merged.ai.model, "claude-opus-5-5");
    }

    #[test]
    fn relit_ce_qu_il_ecrit_au_format_de_la_version_typescript() {
        let mut settings = default_bot_settings();
        settings.commands = vec![command("discord")];
        let written = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            written["commands"][0],
            json!({"name": "discord", "aliases": [], "response": "", "permission": "everyone", "cooldownGlobalSec": 5, "cooldownUserSec": 0, "enabled": true, "actions": [], "count": 0})
        );
        assert_eq!(merge_bot_settings(Some(&written)).unwrap(), settings);
    }
}
