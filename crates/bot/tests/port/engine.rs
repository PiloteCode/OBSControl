// Port de bot-engine.test.ts.
use obscontrol_bot::{AlertMedia, BotAction, BotAlertType, BotEventType, BotTimer, ChannelUpdate, ChatMessage, Permission, RewardRule};
use serde_json::json;

use crate::common::{Fake, edit, message, moderator, setup};

fn viewer(text: &str, user_id: &str) -> ChatMessage {
    ChatMessage { user_id: user_id.to_string(), ..message(text) }
}

mod commandes_personnalisees {
    use super::*;

    #[tokio::test]
    async fn repond_et_remplace_les_variables() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "salut", "response": "Salut $(touser), de la part de $(user) ! $(count)"})).unwrap();
        bot.handle_message(message("!salut @Bob")).await;
        assert_eq!(fake.texts(), ["Salut Bob, de la part de Viewer ! 1"]);
    }

    #[tokio::test]
    async fn garde_le_nom_en_minuscules_et_accepte_les_alias() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "!Discord", "response": "lien", "aliases": ["dc"], "cooldownGlobalSec": 0})).unwrap();
        bot.handle_message(message("!DISCORD")).await;
        bot.handle_message(message("!dc")).await;
        assert_eq!(fake.texts(), ["lien", "lien"]);
    }

    #[tokio::test]
    async fn respecte_les_permissions() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "secret", "response": "ok", "permission": "moderator"})).unwrap();
        bot.handle_message(message("!secret")).await;
        assert!(fake.texts().is_empty());
        bot.handle_message(moderator("!secret")).await;
        assert_eq!(fake.texts(), ["ok"]);
    }

    #[tokio::test]
    async fn respecte_le_delai_global_dont_moderateurs_et_streamer_sont_exemptes() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "c", "response": "ok", "cooldownGlobalSec": 10})).unwrap();
        bot.handle_message(message("!c")).await;
        bot.handle_message(viewer("!c", "u2")).await;
        assert_eq!(fake.texts().len(), 1);
        bot.handle_message(moderator("!c")).await;
        assert_eq!(fake.texts().len(), 2);
        fake.advance(11_000);
        bot.handle_message(viewer("!c", "u2")).await;
        assert_eq!(fake.texts().len(), 3);
    }

    #[tokio::test]
    async fn respecte_le_delai_par_spectateur() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "c", "response": "ok", "cooldownGlobalSec": 0, "cooldownUserSec": 10})).unwrap();
        bot.handle_message(message("!c")).await;
        bot.handle_message(message("!c")).await;
        bot.handle_message(viewer("!c", "u2")).await;
        assert_eq!(fake.texts().len(), 2);
    }

    #[tokio::test]
    async fn declenche_des_actions_obs_avec_rendu_des_variables() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({
            "name": "pseudo",
            "permission": "moderator",
            "actions": [{"type": "set_text", "source": "Texte", "text": "Vu : $(args)"}, {"type": "switch_scene", "scene": "Pause"}],
        }))
        .unwrap();
        bot.handle_message(moderator("!pseudo Bob et Alice")).await;
        let kinds: Vec<&str> = fake
            .state()
            .actions
            .iter()
            .map(|action| match action {
                BotAction::SetText { .. } => "set_text",
                BotAction::SwitchScene { .. } => "switch_scene",
                _ => "autre",
            })
            .collect();
        assert_eq!(kinds, ["set_text", "switch_scene"]);
        assert_eq!(fake.state().rendered, ["Vu : Bob et Alice"]);
        assert!(fake.texts().is_empty());
    }

    #[tokio::test]
    async fn continue_apres_l_echec_d_une_action() {
        let (fake, bot) = setup();
        fake.state().failing_action = Some("hotkey");
        bot.upsert_command(&json!({
            "name": "x",
            "response": "fini",
            "actions": [{"type": "hotkey", "name": "a"}, {"type": "switch_scene", "scene": "Jeu"}],
        }))
        .unwrap();
        bot.handle_message(message("!x")).await;
        assert_eq!(fake.state().actions.len(), 1);
        assert_eq!(fake.texts(), ["fini"]);
        assert!(fake.logs().contains("raté"));
    }

    #[tokio::test]
    async fn compte_les_utilisations_et_enregistre() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "c", "response": "$(count)", "cooldownGlobalSec": 0})).unwrap();
        let before = fake.state().persisted;
        bot.handle_message(message("!c")).await;
        bot.handle_message(message("!c")).await;
        assert_eq!(fake.texts(), ["1", "2"]);
        assert_eq!(fake.state().persisted, before + 2);
    }

    #[test]
    fn refuse_un_nom_de_commande_invalide() {
        let (_fake, bot) = setup();
        assert!(bot.upsert_command(&json!({"name": "a b"})).is_err());
    }

    #[tokio::test]
    async fn une_reponse_ne_peut_pas_devenir_une_commande_de_chat() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "echo", "response": "$(args)"})).unwrap();
        bot.handle_message(message("!echo /ban quelquun")).await;
        assert_eq!(fake.texts(), ["ban quelquun"]);
    }

    #[tokio::test]
    async fn variable_inconnue_laissee_telle_quelle() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "c", "response": "x $(inconnu) y"})).unwrap();
        bot.handle_message(message("!c")).await;
        assert_eq!(fake.texts(), ["x $(inconnu) y"]);
    }
}

mod commandes_integrees {
    use super::*;

    #[tokio::test]
    async fn uptime() {
        let (fake, bot) = setup();
        bot.handle_message(message("!uptime")).await;
        assert_eq!(fake.texts(), ["En direct depuis 1 h 01."]);
    }

    #[tokio::test]
    async fn uptime_hors_ligne() {
        let (fake, bot) = setup();
        fake.state().stream = obscontrol_bot::StreamInfo { live: false, viewers: 0, started_at: None };
        bot.handle_message(message("!uptime")).await;
        assert_eq!(fake.texts(), ["La chaîne est hors ligne."]);
    }

    #[tokio::test]
    async fn un_spectateur_ne_peut_pas_changer_le_titre() {
        let (fake, bot) = setup();
        bot.handle_message(message("!title Piraté")).await;
        assert!(fake.state().updates.is_empty());
        assert_eq!(fake.texts(), ["Titre : Mon titre"]);
    }

    #[tokio::test]
    async fn un_moderateur_peut_changer_le_titre() {
        let (fake, bot) = setup();
        bot.handle_message(moderator("!title Nouveau titre")).await;
        assert_eq!(fake.state().updates, [ChannelUpdate { title: Some("Nouveau titre".to_string()), game: None }]);
    }

    #[tokio::test]
    async fn scene_reservee_aux_moderateurs_insensible_a_la_casse() {
        let (fake, bot) = setup();
        bot.handle_message(message("!scene pause")).await;
        assert!(fake.state().switched.is_empty());
        bot.handle_message(moderator("!scene pause")).await;
        assert_eq!(fake.state().switched, ["Pause"]);
        bot.handle_message(moderator("!scene nimportequoi")).await;
        assert_eq!(fake.state().switched, ["Pause"]);
        assert!(fake.texts().last().unwrap().contains("Scène inconnue"));
    }

    #[tokio::test]
    async fn addcom_editcom_et_delcom() {
        let (fake, bot) = setup();
        bot.handle_message(moderator("!addcom !discord Rejoins-nous $(user)")).await;
        bot.handle_message(message("!discord")).await;
        assert_eq!(fake.texts().last().unwrap(), "Rejoins-nous Viewer");
        bot.handle_message(moderator("!addcom discord doublon")).await;
        assert!(fake.texts().last().unwrap().contains("existe déjà"));
        bot.handle_message(moderator("!editcom discord Nouveau")).await;
        fake.advance(10_000);
        bot.handle_message(message("!discord")).await;
        assert_eq!(fake.texts().last().unwrap(), "Nouveau");
        bot.handle_message(moderator("!delcom discord")).await;
        assert!(bot.settings().commands.is_empty());
    }

    #[tokio::test]
    async fn addcom_reserve_aux_moderateurs() {
        let (_fake, bot) = setup();
        bot.handle_message(message("!addcom x y")).await;
        assert!(bot.settings().commands.is_empty());
    }

    #[tokio::test]
    async fn addcom_ne_peut_pas_masquer_une_commande_integree() {
        let (_fake, bot) = setup();
        bot.handle_message(moderator("!addcom scene hack")).await;
        assert!(bot.settings().commands.is_empty());
    }

    #[tokio::test]
    async fn une_commande_integree_desactivee_ne_repond_plus() {
        let (fake, bot) = setup();
        edit(&bot, |settings| settings.disabled_builtins = vec!["uptime".to_string()]);
        bot.handle_message(message("!uptime")).await;
        assert!(fake.texts().is_empty());
    }

    #[tokio::test]
    async fn ignore_ses_propres_messages() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "c", "response": "ok"})).unwrap();
        bot.handle_message(viewer("!c", "bot")).await;
        assert!(fake.texts().is_empty());
    }

    #[tokio::test]
    async fn ne_fait_rien_quand_le_bot_est_desactive() {
        let (fake, bot) = setup();
        bot.upsert_command(&json!({"name": "c", "response": "ok"})).unwrap();
        edit(&bot, |settings| settings.enabled = false);
        bot.handle_message(message("!c")).await;
        assert!(fake.texts().is_empty());
    }

    #[tokio::test]
    async fn so_gere_une_chaine_inconnue() {
        let (fake, bot) = setup();
        bot.handle_message(moderator("!so @amie")).await;
        assert_eq!(fake.state().shoutouts, ["amie"]);
        bot.handle_message(moderator("!so inconnu")).await;
        assert!(fake.texts().last().unwrap().contains("introuvable"));
    }
}

mod moderation {
    use super::*;
    use obscontrol_bot::BotEngine;
    use std::sync::Arc;

    fn moderated() -> (Arc<Fake>, BotEngine) {
        let (fake, bot) = setup();
        edit(&bot, |settings| {
            settings.moderation.enabled = true;
            settings.moderation.warn_in_chat = false;
        });
        (fake, bot)
    }

    fn with_id(id: &str, text: &str) -> ChatMessage {
        ChatMessage { id: id.to_string(), ..message(text) }
    }

    #[tokio::test]
    async fn efface_un_lien_non_autorise_sans_executer_de_commande() {
        let (fake, bot) = moderated();
        bot.upsert_command(&json!({"name": "c", "response": "ok"})).unwrap();
        bot.handle_message(with_id("m1", "!c va sur http://arnaque.xyz/x")).await;
        assert_eq!(fake.state().deleted, ["m1"]);
        assert!(fake.texts().is_empty());
    }

    #[tokio::test]
    async fn autorise_les_domaines_de_la_liste() {
        let (fake, bot) = moderated();
        bot.handle_message(message("regarde https://www.youtube.com/watch?v=1")).await;
        bot.handle_message(message("et https://clips.twitch.tv/abc")).await;
        assert!(fake.state().deleted.is_empty());
    }

    #[tokio::test]
    async fn ne_confond_pas_un_domaine_autorise_avec_un_domaine_piege() {
        let (fake, bot) = moderated();
        bot.handle_message(with_id("piege", "https://youtube.com.arnaque.xyz/x")).await;
        assert_eq!(fake.state().deleted, ["piege"]);
    }

    #[tokio::test]
    async fn permit_accorde_un_seul_lien_et_expire() {
        let (fake, bot) = moderated();
        bot.handle_message(moderator("!permit @Viewer")).await;
        bot.handle_message(with_id("ok", "voici site.com")).await;
        assert!(fake.state().deleted.is_empty());
        bot.handle_message(with_id("non", "encore site.com")).await;
        assert_eq!(fake.state().deleted, ["non"]);

        bot.handle_message(moderator("!permit viewer")).await;
        fake.advance(61_000);
        bot.handle_message(with_id("tard", "site.com")).await;
        assert_eq!(fake.state().timeouts.len(), 1); // récidive : exclusion temporaire
    }

    #[tokio::test]
    async fn la_recidive_allonge_la_sanction() {
        let (fake, bot) = moderated();
        bot.handle_message(with_id("a", "site.com")).await;
        bot.handle_message(with_id("b", "site.com")).await;
        bot.handle_message(with_id("c", "site.com")).await;
        assert_eq!(fake.state().deleted, ["a"]);
        let seconds: Vec<u32> = fake.state().timeouts.iter().map(|(_, seconds)| *seconds).collect();
        assert_eq!(seconds, [120, 240]);
    }

    #[tokio::test]
    async fn mots_interdits_insensible_a_la_casse_et_aux_accents_mots_entiers() {
        let (fake, bot) = moderated();
        edit(&bot, |settings| settings.moderation.banned_words.words = vec!["interdit".to_string()]);
        bot.handle_message(message("c est INTERDÎT ici")).await;
        assert_eq!(fake.state().timeouts.len(), 1);
        let other = ChatMessage { user_id: "u9".to_string(), login: "autre".to_string(), ..message("interdite et interdits") };
        bot.handle_message(other).await;
        assert_eq!(fake.state().timeouts.len(), 1);
    }

    #[tokio::test]
    async fn exempte_streamer_moderateurs_et_vip() {
        let (fake, bot) = moderated();
        bot.handle_message(ChatMessage { is_broadcaster: true, ..message("site.com") }).await;
        bot.handle_message(ChatMessage { is_moderator: true, ..message("site.com") }).await;
        bot.handle_message(ChatMessage { is_vip: true, ..message("site.com") }).await;
        assert!(fake.state().deleted.is_empty());
    }

    #[tokio::test]
    async fn majuscules_seulement_a_partir_de_la_longueur_minimale() {
        let (fake, bot) = moderated();
        edit(&bot, |settings| settings.moderation.caps.enabled = true);
        bot.handle_message(message("OK SUPER")).await;
        assert!(fake.state().deleted.is_empty());
        bot.handle_message(with_id("cri", "JE CRIE TRES FORT DANS LE CHAT")).await;
        assert_eq!(fake.state().deleted, ["cri"]);
    }

    #[tokio::test]
    async fn repetitions() {
        let (fake, bot) = moderated();
        edit(&bot, |settings| settings.moderation.repetition.enabled = true);
        bot.handle_message(with_id("1", "Salut  tout le monde")).await;
        bot.handle_message(with_id("2", "salut tout le monde")).await;
        assert!(fake.state().deleted.is_empty());
        bot.handle_message(with_id("3", "SALUT tout le monde")).await;
        assert_eq!(fake.state().deleted, ["3"]);
    }

    #[tokio::test]
    async fn un_echec_de_sanction_ne_fait_pas_tomber_le_bot() {
        let (fake, bot) = moderated();
        fake.state().delete_error = Some("le bot n'est pas modérateur".to_string());
        bot.handle_message(message("site.com")).await;
        assert!(fake.logs().contains("pas modérateur"));
    }

    #[tokio::test]
    async fn avertit_dans_le_chat_si_active() {
        let (fake, bot) = moderated();
        edit(&bot, |settings| settings.moderation.warn_in_chat = true);
        bot.handle_message(message("site.com")).await;
        assert!(fake.texts()[0].contains("@Viewer"));
    }
}

mod reponses_ia {
    use super::*;
    use obscontrol_bot::{BotEngine, ChatLine};
    use std::sync::Arc;

    fn with_ai() -> (Arc<Fake>, BotEngine) {
        let (fake, bot) = setup();
        edit(&bot, |settings| settings.ai.enabled = true);
        (fake, bot)
    }

    #[tokio::test]
    async fn repond_a_une_mention_en_reponse_au_message() {
        let (fake, bot) = with_ai();
        bot.handle_message(ChatMessage { id: "q".to_string(), ..message("@MonBot quelle heure est-il ?") }).await;
        assert_eq!(fake.state().ai_requests[0].question, "quelle heure est-il ?");
        assert_eq!(fake.state().said[0], ("@Viewer Réponse IA".to_string(), Some("q".to_string())));
    }

    #[tokio::test]
    async fn repond_a_ask() {
        let (fake, bot) = with_ai();
        bot.handle_message(message("!ask ça va ?")).await;
        assert_eq!(fake.state().ai_requests[0].question, "ça va ?");
    }

    #[tokio::test]
    async fn n_appelle_pas_l_ia_quand_elle_est_desactivee() {
        let (fake, bot) = with_ai();
        edit(&bot, |settings| settings.ai.enabled = false);
        bot.handle_message(message("!ask ça va ?")).await;
        bot.handle_message(message("@monbot ça va ?")).await;
        assert!(fake.state().ai_requests.is_empty());
    }

    #[tokio::test]
    async fn limite_par_spectateur_et_globalement() {
        let (fake, bot) = with_ai();
        bot.handle_message(message("!ask un")).await;
        bot.handle_message(message("!ask deux")).await;
        assert_eq!(fake.state().ai_requests.len(), 1);
        bot.handle_message(viewer("!ask trois", "u2")).await;
        assert_eq!(fake.state().ai_requests.len(), 1); // délai global
        fake.advance(6_000);
        bot.handle_message(viewer("!ask quatre", "u2")).await;
        assert_eq!(fake.state().ai_requests.len(), 2);
    }

    #[tokio::test]
    async fn plafonne_les_appels_par_heure_pour_borner_le_cout() {
        let (fake, bot) = with_ai();
        edit(&bot, |settings| {
            settings.ai.max_per_hour = 2.0;
            settings.ai.cooldown_global_sec = 0.0;
            settings.ai.cooldown_user_sec = 0.0;
        });
        for i in 0..5 {
            bot.handle_message(viewer(&format!("!ask {i}"), &format!("u{i}"))).await;
        }
        assert_eq!(fake.state().ai_requests.len(), 2);
        fake.advance(3_600_001);
        bot.handle_message(viewer("!ask encore", "z")).await;
        assert_eq!(fake.state().ai_requests.len(), 3);
    }

    #[tokio::test]
    async fn fournit_le_contexte_recent_sans_la_question_ni_les_messages_du_bot() {
        let (fake, bot) = with_ai();
        bot.handle_message(ChatMessage { id: "a".to_string(), display_name: "Alice".to_string(), ..message("premier") }).await;
        bot.handle_message(ChatMessage { id: "b".to_string(), user_id: "bot".to_string(), ..message("du bot") }).await;
        bot.handle_message(ChatMessage { id: "c".to_string(), ..message("!ask question") }).await;
        assert_eq!(fake.state().ai_requests[0].recent_chat, [ChatLine { user: "Alice".to_string(), text: "premier".to_string() }]);
    }

    #[tokio::test]
    async fn une_reponse_ia_ne_peut_pas_lancer_de_commande() {
        let (fake, bot) = with_ai();
        fake.state().ai_answer = Ok("ok".to_string());
        bot.handle_message(message("!ask x")).await;
        fake.advance(60_000);
        fake.state().ai_answer = Ok("\n/ban toto".to_string());
        bot.handle_message(viewer("!ask y", "u2")).await;
        // Le préfixe @pseudo empêche le message de commencer par une commande.
        assert_eq!(fake.texts()[1], "@Viewer /ban toto");
    }

    #[tokio::test]
    async fn retire_les_liens_d_une_reponse_ia() {
        let (fake, bot) = with_ai();
        fake.state().ai_answer = Ok("Va voir https://arnaque.xyz/x vite".to_string());
        bot.handle_message(message("!ask lien ?")).await;
        assert_eq!(fake.texts()[0], "@Viewer Va voir [lien retiré] vite");
    }

    #[tokio::test]
    async fn ecarte_une_reponse_ia_contenant_un_mot_interdit() {
        let (fake, bot) = with_ai();
        edit(&bot, |settings| settings.moderation.banned_words.words = vec!["interdit".to_string()]);
        fake.state().ai_answer = Ok("Voici un mot INTERDIT".to_string());
        bot.handle_message(message("!ask répète")).await;
        assert!(fake.texts().is_empty());
        assert!(fake.logs().contains("écartée"));
    }

    #[tokio::test]
    async fn un_echec_de_l_ia_ne_fait_pas_tomber_le_bot() {
        let (fake, bot) = with_ai();
        fake.state().ai_answer = Err("API indisponible".to_string());
        bot.handle_message(message("!ask x")).await;
        assert!(fake.logs().contains("API indisponible"));
    }
}

mod messages_automatiques {
    use super::*;

    fn timer(min_chat_lines: f64, only_when_live: bool) -> BotTimer {
        BotTimer {
            id: "t".to_string(),
            message: "Rejoins le Discord".to_string(),
            interval_min: 10.0,
            min_chat_lines,
            enabled: true,
            only_when_live,
        }
    }

    #[tokio::test]
    async fn n_envoie_pas_au_demarrage_puis_respecte_l_intervalle() {
        let (fake, bot) = setup();
        edit(&bot, |settings| settings.timers = vec![timer(0.0, false)]);
        bot.tick_timers().await;
        assert!(fake.texts().is_empty());
        fake.advance(9 * 60_000);
        bot.tick_timers().await;
        assert!(fake.texts().is_empty());
        fake.advance(2 * 60_000);
        bot.tick_timers().await;
        assert_eq!(fake.texts(), ["Rejoins le Discord"]);
    }

    #[tokio::test]
    async fn attend_assez_de_messages_dans_le_chat() {
        let (fake, bot) = setup();
        edit(&bot, |settings| settings.timers = vec![timer(2.0, false)]);
        bot.tick_timers().await;
        fake.advance(11 * 60_000);
        bot.tick_timers().await;
        assert!(fake.texts().is_empty());
        bot.handle_message(message("a")).await;
        bot.handle_message(message("b")).await;
        bot.tick_timers().await;
        assert_eq!(fake.texts(), ["Rejoins le Discord"]);
    }

    #[tokio::test]
    async fn peut_se_limiter_au_direct() {
        let (fake, bot) = setup();
        edit(&bot, |settings| settings.timers = vec![timer(0.0, true)]);
        bot.tick_timers().await;
        fake.advance(11 * 60_000);
        bot.tick_timers().await;
        assert!(fake.texts().is_empty());
        bot.handle_channel_event("stream.online", &json!({})).await;
        bot.tick_timers().await;
        bot.tick_timers().await;
        fake.advance(11 * 60_000);
        bot.tick_timers().await;
        assert_eq!(fake.texts(), ["Rejoins le Discord"]);
    }
}

mod evenements_de_chaine {
    use super::*;

    #[tokio::test]
    async fn follow_message_et_alerte() {
        let (fake, bot) = setup();
        bot.handle_channel_event("channel.follow", &json!({"user_name": "Bob"})).await;
        assert_eq!(fake.texts(), ["Merci pour le follow Bob !"]);
        let alert = fake.state().alerts[0].clone();
        assert_eq!((alert.kind, alert.user.as_str()), (BotAlertType::Follow, "Bob"));
    }

    #[tokio::test]
    async fn un_abonnement_offert_n_est_pas_annonce_deux_fois() {
        let (fake, bot) = setup();
        bot.handle_channel_event("channel.subscribe", &json!({"user_name": "Bob", "is_gift": true})).await;
        assert!(fake.texts().is_empty());
        assert!(fake.state().alerts.is_empty());
    }

    #[tokio::test]
    async fn re_abonnement_avec_le_nombre_de_mois() {
        let (fake, bot) = setup();
        let event = json!({"user_name": "Bob", "cumulative_months": 12, "message": {"text": "coucou"}});
        bot.handle_channel_event("channel.subscription.message", &event).await;
        assert_eq!(fake.texts(), ["Merci Bob pour tes 12 mois d'abonnement !"]);
        let alert = fake.state().alerts[0].clone();
        assert_eq!(alert.kind, BotAlertType::Resub);
        assert_eq!(alert.amount, Some(12.0));
        assert_eq!(alert.message.as_deref(), Some("coucou"));
    }

    #[tokio::test]
    async fn cadeau_anonyme() {
        let (fake, bot) = setup();
        let event = json!({"user_name": "Caché", "is_anonymous": true, "total": 5});
        bot.handle_channel_event("channel.subscription.gift", &event).await;
        assert_eq!(fake.texts(), ["Merci Anonyme pour les 5 abonnements offerts !"]);
    }

    #[tokio::test]
    async fn raid_message_alerte_et_dedicace_automatique() {
        let (fake, bot) = setup();
        let event = json!({"from_broadcaster_user_name": "Amie", "from_broadcaster_user_login": "amie", "viewers": 30});
        bot.handle_channel_event("channel.raid", &event).await;
        assert_eq!(fake.texts(), ["Bienvenue au raid de Amie et à ses 30 spectateurs !"]);
        assert_eq!(fake.state().shoutouts, ["amie"]);
    }

    #[tokio::test]
    async fn modele_desactive_alerte_quand_meme_sans_message() {
        let (fake, bot) = setup();
        edit(&bot, |settings| settings.events.follow.enabled = false);
        bot.handle_channel_event("channel.follow", &json!({"user_name": "Bob"})).await;
        assert!(fake.texts().is_empty());
        assert_eq!(fake.state().alerts.len(), 1);
    }

    #[tokio::test]
    async fn alerte_avec_son_media_configure() {
        let (fake, bot) = setup();
        edit(&bot, |settings| {
            let media = AlertMedia { media_path: "C:/alerte.webm".to_string(), duration_sec: 5.0, sound_path: None };
            settings.alerts.insert(BotEventType::Follow, media);
        });
        bot.handle_channel_event("channel.follow", &json!({"user_name": "Bob"})).await;
        let media = fake.state().alerts[0].media.clone().unwrap();
        assert_eq!(media.media_path, "C:/alerte.webm");
    }

    #[tokio::test]
    async fn point_de_chaine_lance_les_actions_de_la_recompense() {
        let (fake, bot) = setup();
        edit(&bot, |settings| {
            settings.rewards = vec![RewardRule {
                reward: "Hydrate-toi".to_string(),
                message: "$(user) dit : $(input)".to_string(),
                actions: vec![BotAction::SetText { source: "T".to_string(), text: "$(input)".to_string() }],
                enabled: true,
            }];
        });
        let event = json!({"user_name": "Bob", "user_input": "bois", "reward": {"title": "hydrate-TOI"}});
        bot.handle_channel_event("channel.channel_points_custom_reward_redemption.add", &event).await;
        assert_eq!(fake.state().rendered, ["bois"]);
        assert_eq!(fake.texts(), ["Bob dit : bois"]);
    }

    #[tokio::test]
    async fn recompense_inconnue_ou_desactivee_aucune_action() {
        let (fake, bot) = setup();
        edit(&bot, |settings| {
            settings.rewards = vec![RewardRule { reward: "A".to_string(), message: "x".to_string(), actions: Vec::new(), enabled: false }];
        });
        let kind = "channel.channel_points_custom_reward_redemption.add";
        bot.handle_channel_event(kind, &json!({"user_name": "Bob", "reward": {"title": "A"}})).await;
        bot.handle_channel_event(kind, &json!({"user_name": "Bob", "reward": {"title": "B"}})).await;
        assert!(fake.texts().is_empty());
    }
}

mod partage_entre_taches {
    use super::*;
    use obscontrol_bot::{BotEngine, PresenceTracker, Viewer};
    use std::sync::Arc;

    fn assert_send<T: Send>(_: &T) {}
    fn assert_shared<T: Send + Sync>() {}

    #[test]
    fn le_moteur_et_ses_traitements_passent_d_une_tache_a_l_autre() {
        assert_shared::<BotEngine>();
        assert_shared::<PresenceTracker>();
        let (_fake, bot) = setup();
        let event = json!({});
        assert_send(&bot.handle_message(message("x")));
        assert_send(&bot.tick_timers());
        assert_send(&bot.handle_channel_event("channel.follow", &event));
        let rule: obscontrol_bot::AlertRule = serde_json::from_value(json!({
            "id": "r",
            "name": "R",
            "trigger": {"type": "chat_keyword", "keywords": ["a"], "permission": "everyone", "cooldownSec": 0},
        }))
        .unwrap();
        assert_send(&bot.fire_alert_rule(&rule, Viewer::default(), true));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn messages_traites_en_parallele() {
        let (fake, bot) = setup();
        let bot = Arc::new(bot);
        bot.upsert_command(&json!({"name": "c", "response": "$(count)", "cooldownGlobalSec": 0})).unwrap();
        let tasks: Vec<_> = (0..20)
            .map(|i| {
                let bot = bot.clone();
                tokio::spawn(async move { bot.handle_message(viewer("!c", &format!("u{i}"))).await })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(fake.texts().len(), 20);
        assert_eq!(bot.settings().commands[0].count, 20.0);
        assert_eq!(bot.recent_messages().len(), 20);
        assert_eq!(bot.settings().commands[0].permission, Permission::Everyone);
    }
}
