// Page Bot Twitch : comptes, chat en direct, journal, commandes, messages automatiques, modération, IA.
use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use slint::{Color, ComponentHandle, Model, ModelRc, VecModel};

use obscontrol_bot::{BUILTIN_COMMANDS, BotSettings, ModerationAction, Permission};
use obscontrol_twitch::TwitchRole;

use super::{Ctx, format};
use crate::runtime::BotEvent;
use crate::{
    AiConfig, App as AppGlobal, AppWindow, Bot, BuiltinRow, ChatLine, CommandForm, CommandRow, LogLine, Moderation, RuleSettings, TimerRow,
};

const MAX_LINES: usize = 200;

thread_local! {
    static CHAT: RefCell<Option<Rc<VecModel<ChatLine>>>> = const { RefCell::new(None) };
    static LOGS: RefCell<Option<Rc<VecModel<LogLine>>>> = const { RefCell::new(None) };
}

fn permission_label(permission: Permission) -> &'static str {
    match permission {
        Permission::Everyone => "Tout le monde",
        Permission::Subscriber => "Abonnés",
        Permission::Vip => "VIP",
        Permission::Moderator => "Modérateurs",
        Permission::Broadcaster => "Streamer",
    }
}

fn parse_color(value: Option<&str>) -> Color {
    let hex = value.unwrap_or_default().trim_start_matches('#');
    match (hex.len(), u32::from_str_radix(hex, 16)) {
        (6, Ok(rgb)) => Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
        _ => Color::from_rgb_u8(0xb1, 0x8c, 0xff),
    }
}

fn push_line<T: Clone + 'static>(model: &Rc<VecModel<T>>, line: T) {
    model.push(line);
    while model.row_count() > MAX_LINES {
        model.remove(0);
    }
}

fn rule(enabled: bool, action: ModerationAction, a: f64, b: f64) -> RuleSettings {
    RuleSettings { enabled, delete: action == ModerationAction::Delete, a: a.round() as i32, b: b.round() as i32 }
}

fn moderation_view(settings: &BotSettings) -> Moderation {
    let m = &settings.moderation;
    Moderation {
        enabled: m.enabled,
        exempt_vip: m.exempt_vip,
        exempt_subscribers: m.exempt_subscribers,
        escalate: m.escalate,
        warn_in_chat: m.warn_in_chat,
        timeout_sec: m.timeout_sec.round() as i32,
        links: rule(m.links.enabled, m.links.action, 0.0, 0.0),
        allow_domains: m.links.allow_domains.join(" ").into(),
        banned: rule(m.banned_words.enabled, m.banned_words.action, 0.0, 0.0),
        words: m.banned_words.words.join("\n").into(),
        caps: rule(m.caps.enabled, m.caps.action, m.caps.min_length, m.caps.percent),
        symbols: rule(m.symbols.enabled, m.symbols.action, m.symbols.min_length, m.symbols.percent),
        repetition: rule(m.repetition.enabled, m.repetition.action, m.repetition.max_repeats, m.repetition.window_sec),
    }
}

fn ai_view(settings: &BotSettings) -> AiConfig {
    let ai = &settings.ai;
    AiConfig {
        enabled: ai.enabled,
        model: ai.model.clone().into(),
        persona: ai.persona.clone().into(),
        respond_to_mentions: ai.respond_to_mentions,
        permission: ai.permission.as_str().into(),
        cooldown_user: ai.cooldown_user_sec.round() as i32,
        cooldown_global: ai.cooldown_global_sec.round() as i32,
        max_per_hour: ai.max_per_hour.round() as i32,
        context_messages: ai.context_messages.round() as i32,
    }
}

fn action(delete: bool) -> &'static str {
    if delete { "delete" } else { "timeout" }
}

pub async fn refresh(ctx: &Ctx) {
    let settings = ctx.app.bot.engine().settings();
    let status = ctx.app.bot.status();
    let client_id_set = !ctx.app.store.settings().twitch_client_id.is_empty();
    let key_set = ctx.app.store.secrets().anthropic_key.is_some_and(|k| !k.is_empty());
    let commands: Vec<CommandRow> = settings
        .commands
        .iter()
        .map(|command| CommandRow {
            name: command.name.clone().into(),
            response: command.response.clone().into(),
            permission: permission_label(command.permission).into(),
            count: command.count.round() as i32,
            enabled: command.enabled,
            actions: command.actions.len() as i32,
        })
        .collect();
    let builtins: Vec<BuiltinRow> = BUILTIN_COMMANDS
        .iter()
        .map(|command| BuiltinRow {
            name: command.name.into(),
            description: command.description.into(),
            permission: permission_label(command.permission).into(),
            enabled: !settings.disabled_builtins.iter().any(|name| name == command.name),
        })
        .collect();
    let timers: Vec<TimerRow> = settings
        .timers
        .iter()
        .map(|timer| TimerRow {
            id: timer.id.clone().into(),
            message: timer.message.clone().into(),
            summary: format!(
                "Toutes les {} min, après {} messages du chat{}",
                timer.interval_min.round() as i64,
                timer.min_chat_lines.round() as i64,
                if timer.only_when_live { ", pendant le direct" } else { "" }
            )
            .into(),
            enabled: timer.enabled,
        })
        .collect();
    let moderation = moderation_view(&settings);
    let ai = ai_view(&settings);
    let prefix = settings.prefix.clone();
    ctx.ui(move |ui| {
        let bot = ui.global::<Bot>();
        bot.set_client_id_set(client_id_set);
        bot.set_broadcaster(status.broadcaster.unwrap_or_default().into());
        bot.set_bot_account(status.bot.unwrap_or_default().into());
        bot.set_running(status.running);
        bot.set_chat_connected(status.chat_connected);
        bot.set_events_connected(status.events_connected);
        bot.set_last_error(status.last_error.unwrap_or_default().into());
        bot.set_prefix(prefix.into());
        if let Some(model) = super::sync_model(bot.get_commands(), commands) {
            bot.set_commands(model);
        }
        if let Some(model) = super::sync_model(bot.get_builtins(), builtins) {
            bot.set_builtins(model);
        }
        if let Some(model) = super::sync_model(bot.get_timers(), timers) {
            bot.set_timers(model);
        }
        // Les réglages ne sont remplacés que s'ils ont changé : un champ en cours de saisie n'est pas écrasé.
        if bot.get_moderation() != moderation {
            bot.set_moderation(moderation);
        }
        if bot.get_ai() != ai {
            bot.set_ai(ai);
        }
        bot.set_anthropic_key_set(key_set);
        ui.global::<AppGlobal>().set_bot_active(status.chat_connected);
    });
}

pub fn on_event(ctx: &Ctx, event: BotEvent) {
    match event {
        BotEvent::Status | BotEvent::Accounts => {
            let ctx = ctx.clone();
            let task = ctx.clone();
            ctx.spawn(async move { refresh(&task).await });
        }
        BotEvent::Chat(message) => {
            let line = (message.display_name, message.color, message.text);
            ctx.ui(move |_| {
                if let Some(model) = CHAT.with(|cell| cell.borrow().clone()) {
                    push_line(&model, ChatLine { name: line.0.into(), color: parse_color(line.1.as_deref()), text: line.2.into() });
                }
            });
        }
        BotEvent::Log(level, message) => {
            let entry = LogLine {
                time: format::clock(chrono::Utc::now().timestamp_millis()).into(),
                level: level.as_str().into(),
                message: message.into(),
            };
            ctx.ui(move |_| {
                if let Some(model) = LOGS.with(|cell| cell.borrow().clone()) {
                    push_line(&model, entry);
                }
            });
        }
        BotEvent::Alert(alert) => super::alerts::show_preview(ctx, &alert),
        BotEvent::Presence(_) => {
            let ctx = ctx.clone();
            let task = ctx.clone();
            ctx.spawn(async move { super::dashboard::refresh_present(&task).await });
        }
    }
}

fn settings_call(ctx: &Ctx, patch: Value) {
    let app = ctx.app.clone();
    ctx.run(None, async move {
        app.call("bot.settings", json!({ "settings": patch })).await?;
        Ok(())
    });
}

pub fn bind(ui: &AppWindow, ctx: &Ctx) {
    let bot = ui.global::<Bot>();
    let chat = Rc::new(VecModel::<ChatLine>::default());
    let logs = Rc::new(VecModel::<LogLine>::default());
    CHAT.with(|cell| *cell.borrow_mut() = Some(chat.clone()));
    LOGS.with(|cell| *cell.borrow_mut() = Some(logs.clone()));
    bot.set_chat(ModelRc::from(chat.clone()));
    bot.set_logs(ModelRc::from(logs));
    // Le chat déjà reçu avant l'ouverture de la fenêtre.
    for message in ctx.app.bot.engine().recent_messages() {
        push_line(
            &chat,
            ChatLine { name: message.display_name.into(), color: parse_color(message.color.as_deref()), text: message.text.into() },
        );
    }

    {
        let ctx = ctx.clone();
        bot.on_tab_changed(move |_| ctx.refresh_now());
    }
    {
        let ctx = ctx.clone();
        bot.on_save_client_id(move |id| {
            ctx.app.store.update_settings(|s| s.twitch_client_id = id.trim().to_string());
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_login(move |role| {
            let role = if role == "bot" { TwitchRole::Bot } else { TwitchRole::Broadcaster };
            let app = ctx.app.clone();
            let done = ctx.clone();
            ctx.ui(|ui| ui.global::<Bot>().set_busy(true));
            ctx.spawn(async move {
                let result = app.twitch_login(role).await;
                done.ui(|ui| ui.global::<Bot>().set_busy(false));
                match result {
                    Ok(code) => done.ui(move |ui| {
                        let bot = ui.global::<Bot>();
                        bot.set_device_code(code.user_code.into());
                        bot.set_verification_uri(code.verification_uri.into());
                        ui.global::<AppGlobal>().set_dialog("device-code".into());
                    }),
                    Err(error) => done.toast("error", error.to_string()),
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_logout(move |role| {
            let role = if role == "bot" { TwitchRole::Bot } else { TwitchRole::Broadcaster };
            if let Err(error) = ctx.app.twitch_logout(role) {
                ctx.toast("error", error.to_string());
            }
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_start(move || {
            if let Err(error) = ctx.app.bot.start() {
                ctx.toast("error", error.to_string());
            }
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_stop(move || ctx.app.bot.stop());
    }
    {
        let ctx = ctx.clone();
        bot.on_say(move |message| {
            let app = ctx.app.clone();
            let message = message.trim().to_string();
            if message.is_empty() {
                return;
            }
            ctx.run(None, async move {
                app.call("bot.say", json!({ "message": message })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_new_command(move || {
            ctx.ui(|ui| {
                ui.global::<Bot>().set_command(CommandForm {
                    editing: false,
                    name: "".into(),
                    response: "".into(),
                    permission: "everyone".into(),
                    cooldown_global: 5,
                    cooldown_user: 0,
                    aliases: "".into(),
                });
                ui.global::<AppGlobal>().set_dialog("command".into());
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_edit_command(move |name| {
            let Some(command) = ctx.app.bot.engine().settings().commands.into_iter().find(|c| c.name == name.as_str()) else { return };
            ctx.ui(move |ui| {
                ui.global::<Bot>().set_command(CommandForm {
                    editing: true,
                    name: command.name.into(),
                    response: command.response.into(),
                    permission: command.permission.as_str().into(),
                    cooldown_global: command.cooldown_global_sec.round() as i32,
                    cooldown_user: command.cooldown_user_sec.round() as i32,
                    aliases: command.aliases.join(" ").into(),
                });
                ui.global::<AppGlobal>().set_dialog("command".into());
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_save_command(move |form| {
            let aliases: Vec<String> = form.aliases.split_whitespace().map(str::to_lowercase).collect();
            let params = json!({
                "name": form.name.as_str(),
                "response": form.response.as_str(),
                "permission": form.permission.as_str(),
                "cooldownGlobalSec": form.cooldown_global,
                "cooldownUserSec": form.cooldown_user,
                "aliases": aliases,
            });
            let app = ctx.app.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                match app.call("bot.setCommand", params).await {
                    Ok(_) => done.ui(|ui| ui.global::<AppGlobal>().set_dialog("".into())),
                    Err(error) => done.toast("error", error.to_string()),
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_remove_command(move |name| {
            let app = ctx.app.clone();
            let name = name.to_string();
            ctx.run(None, async move {
                app.call("bot.removeCommand", json!({ "name": name })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_set_command_enabled(move |name, enabled| {
            let app = ctx.app.clone();
            let name = name.to_string();
            ctx.run(None, async move {
                app.call("bot.setCommand", json!({ "name": name, "enabled": enabled })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_set_builtin_enabled(move |name, enabled| {
            let mut disabled = ctx.app.bot.engine().settings().disabled_builtins;
            disabled.retain(|entry| entry != name.as_str());
            if !enabled {
                disabled.push(name.to_string());
            }
            settings_call(&ctx, json!({ "disabledBuiltins": disabled }));
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_add_timer(move |message, interval, lines| {
            let app = ctx.app.clone();
            let message = message.to_string();
            ctx.run(None, async move {
                app.call("bot.timers", json!({ "action": "set", "message": message, "intervalMin": interval, "minChatLines": lines }))
                    .await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_set_timer_enabled(move |id, enabled| {
            let app = ctx.app.clone();
            let id = id.to_string();
            ctx.run(None, async move {
                app.call("bot.timers", json!({ "action": "set", "id": id, "enabled": enabled })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_remove_timer(move |id| {
            let app = ctx.app.clone();
            let id = id.to_string();
            ctx.run(None, async move {
                app.call("bot.timers", json!({ "action": "remove", "id": id })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_save_moderation(move |m| {
            let words: Vec<String> = m.words.lines().map(str::trim).filter(|w| !w.is_empty()).map(String::from).collect();
            let domains: Vec<String> = m.allow_domains.split_whitespace().map(String::from).collect();
            settings_call(
                &ctx,
                json!({ "moderation": {
                    "enabled": m.enabled,
                    "exemptVip": m.exempt_vip,
                    "exemptSubscribers": m.exempt_subscribers,
                    "escalate": m.escalate,
                    "warnInChat": m.warn_in_chat,
                    "timeoutSec": m.timeout_sec,
                    "links": { "enabled": m.links.enabled, "action": action(m.links.delete), "allowDomains": domains },
                    "bannedWords": { "enabled": m.banned.enabled, "action": action(m.banned.delete), "words": words },
                    "caps": { "enabled": m.caps.enabled, "action": action(m.caps.delete), "minLength": m.caps.a, "percent": m.caps.b },
                    "symbols": { "enabled": m.symbols.enabled, "action": action(m.symbols.delete), "minLength": m.symbols.a, "percent": m.symbols.b },
                    "repetition": { "enabled": m.repetition.enabled, "action": action(m.repetition.delete), "maxRepeats": m.repetition.a, "windowSec": m.repetition.b },
                } }),
            );
        });
    }
    {
        let ctx = ctx.clone();
        bot.on_save_ai(move |ai| {
            settings_call(
                &ctx,
                json!({ "ai": {
                    "enabled": ai.enabled,
                    "model": ai.model.as_str(),
                    "persona": ai.persona.as_str(),
                    "respondToMentions": ai.respond_to_mentions,
                    "permission": ai.permission.as_str(),
                    "cooldownUserSec": ai.cooldown_user,
                    "cooldownGlobalSec": ai.cooldown_global,
                    "maxPerHour": ai.max_per_hour,
                    "contextMessages": ai.context_messages,
                } }),
            );
        });
    }
}
