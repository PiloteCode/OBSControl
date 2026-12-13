// Page Alertes et widgets : Star tracker, réactions aux événements, overlays, widgets,
// musiques (avec le choix du passage) et aperçu natif des alertes.
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, VecModel};

use obscontrol_bot::{AlertRule, AlertTrigger, BotAlert, BotAlertType, BotEventType, CustomWidget, normalize_login};
use obscontrol_obs::ConnectionState;

use super::{Ctx, SharedPixels, choices};
use crate::media::{self, Decoded, display_name, fit_range};
use crate::overlay_sources::{OVERLAY_SOURCE_PREFIX, OverlayAudioMode, add_browser_overlay, configure_overlay_audio};
use crate::{
    AlertPreview, Alerts, App as AppGlobal, AppWindow, EventRow, Person, RuleForm, RuleRow, TemplateRow, TrimState, WidgetDraft, WidgetRow,
};

const COOLDOWNS: &[(&str, &str)] =
    &[("30", "30 minutes"), ("60", "1 heure"), ("180", "3 heures"), ("360", "6 heures"), ("720", "12 heures"), ("1440", "24 heures")];

const EVENT_LABELS: &[(BotEventType, &str)] = &[
    (BotEventType::Follow, "Follow"),
    (BotEventType::Subscribe, "Abonnement"),
    (BotEventType::Resub, "Réabonnement"),
    (BotEventType::Gift, "Abonnements offerts"),
    (BotEventType::Cheer, "Bits"),
    (BotEventType::Raid, "Raid"),
];

/// Où va le passage choisi dans le découpage.
#[derive(Clone)]
enum TrimTarget {
    RuleSound,
    PersonSound(String),
    EventSound(BotEventType),
}

struct TrimSession {
    source: PathBuf,
    audio: Arc<Decoded>,
    target: TrimTarget,
    start: f64,
    end: f64,
}

/// Règle en cours de modification : la liste des personnes et leurs musiques vivent ici.
#[derive(Default, Clone)]
pub struct RuleEditor {
    logins: Vec<String>,
    sounds: BTreeMap<String, (String, f64)>,
    users: HashMap<String, (String, Option<String>)>,
    checked: bool,
}

#[derive(Default)]
pub struct AlertsState {
    editor: RuleEditor,
    trim: Option<TrimSession>,
    selected_widget: Option<String>,
    saved_widget: Option<CustomWidget>,
    preview_serial: i32,
}

fn alerts_state(ctx: &Ctx) -> std::sync::MutexGuard<'_, AlertsState> {
    ctx.state.alerts.lock().unwrap()
}

fn cooldown_label(minutes: f64) -> String {
    COOLDOWNS
        .iter()
        .find(|(value, _)| value.parse::<f64>().ok() == Some(minutes))
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| format!("{} minutes", minutes.round() as i64))
}

fn rule_summary(rule: &AlertRule) -> String {
    match &rule.trigger {
        AlertTrigger::ViewerJoined { logins, only_when_live, cooldown_min } => format!(
            "{} personne{}, {} entre deux alertes{}",
            logins.len(),
            if logins.len() > 1 { "s" } else { "" },
            cooldown_label(*cooldown_min),
            if *only_when_live { ", pendant le direct" } else { "" }
        ),
        AlertTrigger::ChatKeyword { keywords, .. } => keywords.join(", "),
    }
}

fn image_of(pixels: Option<SharedPixels>) -> slint::Image {
    pixels.map(slint::Image::from_rgba8).unwrap_or_default()
}

/// Profils Twitch des pseudos (nom affiché, avatar). Sans chaîne connectée, on garde les pseudos seuls.
async fn lookup(ctx: &Ctx, logins: &[String]) -> Option<HashMap<String, (String, Option<String>)>> {
    if logins.is_empty() || ctx.app.store.secrets().twitch.broadcaster.is_none() {
        return None;
    }
    let users = ctx.app.helix.get_users(logins).await.ok()?;
    ctx.state.avatars.fetch_missing(users.iter().map(|u| u.avatar_url.clone())).await;
    Some(users.into_iter().map(|u| (u.login, (u.display_name, Some(u.avatar_url).filter(|url| !url.is_empty())))).collect())
}

pub async fn refresh(ctx: &Ctx) {
    let settings = ctx.app.bot.engine().settings();
    let status = ctx.app.bot.status();

    // Règles et avatars.
    let all_logins: Vec<String> = settings
        .alert_rules
        .iter()
        .flat_map(|rule| match &rule.trigger {
            AlertTrigger::ViewerJoined { logins, .. } => logins.iter().take(12).cloned().collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    let users = lookup(ctx, &all_logins).await.unwrap_or_default();
    ctx.state.avatars.fetch_missing(status.presence.present.iter().filter_map(|s| s.avatar_url.clone())).await;

    let present_logins: Vec<String> = status.presence.present.iter().map(|s| s.login.clone()).collect();
    let mut rules = Vec::new();
    for rule in &settings.alert_rules {
        let logins = match &rule.trigger {
            AlertTrigger::ViewerJoined { logins, .. } => logins.clone(),
            _ => Vec::new(),
        };
        let people: Vec<(String, String, Option<SharedPixels>, bool)> = logins
            .iter()
            .take(12)
            .map(|login| {
                let (name, avatar) = users.get(login).cloned().unwrap_or((login.clone(), None));
                let pixels = avatar.as_deref().and_then(|url| ctx.state.avatars.get(url));
                let has_sound = rule.personal_sounds.as_ref().is_some_and(|sounds| sounds.contains_key(login));
                (login.clone(), name, pixels, has_sound)
            })
            .collect();
        let musics =
            rule.personal_sounds.as_ref().map_or(0, |s| s.len()) + usize::from(rule.sound_path.as_deref().is_some_and(|p| !p.is_empty()));
        rules.push((
            rule.id.clone(),
            rule.name.clone(),
            rule.enabled,
            matches!(rule.trigger, AlertTrigger::ViewerJoined { .. }),
            rule_summary(rule),
            logins.iter().filter(|login| present_logins.contains(login)).count() as i32,
            !rule.media_path.is_empty(),
            musics as i32,
            people,
            logins.len().saturating_sub(12) as i32,
        ));
    }

    let (presence_kind, presence_text) = if !status.running {
        ("stopped", String::new())
    } else if status.presence.missing_scope {
        ("missing-scope", String::new())
    } else if let Some(error) = status.presence.error.clone() {
        ("error", error)
    } else {
        let last = status.presence.last_poll_at.map(|at| format!(", dernier relevé à {}", super::format::clock(at))).unwrap_or_default();
        ("active", format!("Surveillance active{last}"))
    };

    let events: Vec<EventRow> = EVENT_LABELS
        .iter()
        .map(|(kind, label)| {
            let template = settings.events.get(*kind);
            let media = settings.alerts.get(kind);
            let sound = media.and_then(|m| m.sound_path.clone()).unwrap_or_default();
            EventRow {
                kind: kind.as_str().into(),
                label: (*label).into(),
                enabled: template.enabled,
                message: template.message.clone().into(),
                media_file: media
                    .map(|m| display_name(&m.media_path))
                    .filter(|_| media.is_some_and(|m| !m.media_path.is_empty()))
                    .unwrap_or_default()
                    .into(),
                sound_file: if sound.is_empty() { "".into() } else { display_name(&sound).into() },
                sound_path: sound.into(),
            }
        })
        .collect();

    let widgets: Vec<WidgetRow> = settings
        .widgets
        .iter()
        .map(|w| WidgetRow { id: w.id.clone().into(), name: w.name.clone().into(), url: ctx.app.widget_url(&w.id).into() })
        .collect();
    let templates: Vec<TemplateRow> = obscontrol_bot::widget_templates()
        .into_iter()
        .map(|t| TemplateRow { id: t.id.into(), name: t.name.into(), description: t.description.into() })
        .collect();

    // Widget sélectionné : on garde le brouillon en cours tant qu'il existe encore.
    let selected = {
        let mut state = alerts_state(ctx);
        let id = state.selected_widget.clone().filter(|id| settings.widgets.iter().any(|w| &w.id == id));
        let chosen = id.or_else(|| settings.widgets.first().map(|w| w.id.clone()));
        let saved = chosen.as_ref().and_then(|id| settings.widgets.iter().find(|w| &w.id == id).cloned());
        let changed = state.saved_widget.as_ref().map(|w| &w.id) != saved.as_ref().map(|w| &w.id);
        state.selected_widget = chosen;
        state.saved_widget = saved.clone();
        if changed { saved } else { None }
    };
    let alerts_url = ctx.app.server().overlay_url("alerts");
    let chat_url = ctx.app.server().overlay_url("chat");
    let present = super::dashboard::stars(ctx, &status.presence.present);
    let auto_shoutout = settings.auto_shoutout_on_raid;

    ctx.ui(move |ui| {
        let alerts = ui.global::<Alerts>();
        let rule_rows: Vec<RuleRow> = rules
            .into_iter()
            .map(|(id, name, enabled, viewer, summary, here, has_media, musics, people, more)| RuleRow {
                id: id.into(),
                name: name.into(),
                enabled,
                viewer,
                summary: summary.into(),
                here,
                has_media,
                musics,
                people: ModelRc::new(VecModel::from(
                    people
                        .into_iter()
                        .map(|(login, name, pixels, has_sound)| Person {
                            login: login.into(),
                            initials: super::format::initials(&name).into(),
                            name: name.into(),
                            avatar: image_of(pixels),
                            has_sound,
                            sound_file: "".into(),
                            sound_path: "".into(),
                            volume: 100.0,
                            unknown: false,
                        })
                        .collect::<Vec<_>>(),
                )),
                more,
            })
            .collect();
        alerts.set_rules(ModelRc::new(VecModel::from(rule_rows)));
        alerts.set_present(super::dashboard::star_model(present));
        alerts.set_presence_kind(presence_kind.into());
        alerts.set_presence_text(presence_text.into());
        if let Some(model) = super::sync_model(alerts.get_events(), events) {
            alerts.set_events(model);
        }
        alerts.set_auto_shoutout(auto_shoutout);
        alerts.set_alerts_url(alerts_url.into());
        alerts.set_chat_url(chat_url.into());
        if let Some(model) = super::sync_model(alerts.get_widgets(), widgets) {
            alerts.set_widgets(model);
        }
        if let Some(model) = super::sync_model(alerts.get_templates(), templates) {
            alerts.set_templates(model);
        }
        if let Some(widget) = selected {
            alerts.set_widget(widget_draft(&widget, &alerts.get_widget().url.to_string()));
            alerts.set_widget_dirty(false);
        }
        alerts.set_cooldowns(choices(COOLDOWNS.iter().map(|(v, l)| (v.to_string(), l.to_string()))));
    });
    // L'adresse du widget dépend du port du serveur local.
    if let Some(id) = alerts_state(ctx).selected_widget.clone() {
        let url = ctx.app.widget_url(&id);
        ctx.ui(move |ui| {
            let alerts = ui.global::<Alerts>();
            let mut widget = alerts.get_widget();
            if widget.url != url.as_str() {
                widget.url = url.into();
                alerts.set_widget(widget);
            }
        });
    }
}

fn widget_draft(widget: &CustomWidget, url: &str) -> WidgetDraft {
    WidgetDraft {
        id: widget.id.clone().into(),
        name: widget.name.clone().into(),
        html: widget.html.clone().into(),
        css: widget.css.clone().into(),
        js: widget.js.clone().into(),
        width: widget.width.round() as i32,
        height: widget.height.round() as i32,
        url: url.into(),
    }
}

/// Aperçu d'un widget : la capture de sa source dans OBS, quand elle y est.
pub async fn refresh_widget_preview(ctx: &Ctx, due: bool) {
    if !due || ctx.app.obs.state() != ConnectionState::Connected {
        return;
    }
    let tab = {
        let weak = ctx.window.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let _ = sender.send(ui.global::<Alerts>().get_tab());
        });
        receiver.await.unwrap_or(0)
    };
    if tab != 2 {
        return;
    }
    let Some(widget) = alerts_state(ctx).saved_widget.clone() else { return };
    let source = format!("{OVERLAY_SOURCE_PREFIX}{}", widget.name);
    let width = (widget.width.round() as i64).clamp(16, 1280);
    let shot = ctx.app.obs.request("GetSourceScreenshot", json!({ "sourceName": source, "imageFormat": "png", "imageWidth": width })).await;
    let pixels = shot.ok().and_then(|value| {
        let data = value["imageData"].as_str()?.split_once(',')?.1.to_string();
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
        super::images::decode_full(&bytes)
    });
    let note = if pixels.is_some() {
        String::new()
    } else {
        "Ajoute ce widget à une scène pour voir ici ce qu'OBS affiche. Tu peux aussi l'ouvrir dans ton navigateur.".to_string()
    };
    ctx.ui(move |ui| {
        let alerts = ui.global::<Alerts>();
        alerts.set_widget_preview(image_of(pixels));
        alerts.set_widget_preview_note(note.into());
    });
}

/// Joue l'alerte dans l'aperçu natif de l'application.
pub fn show_preview(ctx: &Ctx, alert: &BotAlert) {
    let serial = {
        let mut state = alerts_state(ctx);
        state.preview_serial += 1;
        state.preview_serial
    };
    let label = match alert.kind {
        BotAlertType::Follow => "Nouveau follow",
        BotAlertType::Subscribe => "Nouvel abonné",
        BotAlertType::Resub => "Réabonnement",
        BotAlertType::Gift => "Abonnements offerts",
        BotAlertType::Cheer => "Bits",
        BotAlertType::Raid => "Raid",
        BotAlertType::Custom => "Alerte",
    };
    let kind = alert.label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| label.to_string());
    let amount = alert.amount.map(|a| a.round() as i64).unwrap_or(0);
    let detail = match alert.kind {
        BotAlertType::Resub => format!("{amount} mois"),
        BotAlertType::Gift => format!("{amount} abonnements"),
        BotAlertType::Cheer => format!("{amount} bits"),
        BotAlertType::Raid => format!("{amount} spectateurs"),
        _ => String::new(),
    };
    let duration_ms = (alert.duration_sec.or(alert.media.as_ref().map(|m| m.duration_sec)).unwrap_or(6.0) * 1000.0) as i32;
    let name = alert.user.clone();
    let message = alert.message.clone().unwrap_or_default();
    let avatar_url = alert.avatar_url.clone().filter(|url| url.starts_with("https://"));
    let ctx2 = ctx.clone();
    ctx.spawn(async move {
        if let Some(url) = avatar_url.clone() {
            ctx2.state.avatars.fetch_missing([url]).await;
        }
        let pixels = avatar_url.as_deref().and_then(|url| ctx2.state.avatars.get(url));
        ctx2.ui(move |ui| {
            ui.global::<Alerts>().set_preview(AlertPreview {
                serial,
                kind: kind.into(),
                name: name.into(),
                detail: detail.into(),
                message: message.into(),
                avatar: image_of(pixels),
                duration_ms,
            });
        });
    });
}

fn people_rows(ctx: &Ctx, editor: &RuleEditor) -> Vec<(String, String, Option<SharedPixels>, Option<(String, f64)>, bool)> {
    editor
        .logins
        .iter()
        .map(|login| {
            let (name, avatar) = editor.users.get(login).cloned().unwrap_or((login.clone(), None));
            let pixels = avatar.as_deref().and_then(|url| ctx.state.avatars.get(url));
            let unknown = editor.checked && !editor.users.contains_key(login);
            (login.clone(), name, pixels, editor.sounds.get(login).cloned(), unknown)
        })
        .collect()
}

fn push_people(ctx: &Ctx) {
    let rows = people_rows(ctx, &alerts_state(ctx).editor);
    ctx.ui(move |ui| {
        let people: Vec<Person> = rows
            .into_iter()
            .map(|(login, name, pixels, sound, unknown)| Person {
                login: login.into(),
                initials: super::format::initials(&name).into(),
                name: name.into(),
                avatar: image_of(pixels),
                has_sound: sound.is_some(),
                sound_file: sound.as_ref().map(|(path, _)| display_name(path)).unwrap_or_default().into(),
                sound_path: sound.as_ref().map(|(path, _)| path.clone()).unwrap_or_default().into(),
                volume: sound.map(|(_, volume)| volume as f32).unwrap_or(100.0),
                unknown,
            })
            .collect();
        ui.global::<Alerts>().set_people(ModelRc::new(VecModel::from(people)));
    });
}

fn refresh_people(ctx: &Ctx) {
    push_people(ctx);
    let ctx = ctx.clone();
    let logins = alerts_state(&ctx).editor.logins.clone();
    let task = ctx.clone();
    ctx.spawn(async move {
        if let Some(users) = lookup(&task, &logins).await {
            {
                let mut state = alerts_state(&task);
                state.editor.users.extend(users);
                state.editor.checked = true;
            }
            push_people(&task);
        }
    });
}

fn open_rule(ctx: &Ctx, rule: Option<AlertRule>, viewer: bool) {
    let mut editor = RuleEditor::default();
    let form = match &rule {
        Some(rule) => {
            if let AlertTrigger::ViewerJoined { logins, .. } = &rule.trigger {
                editor.logins = logins.clone();
            }
            for (login, sound) in rule.personal_sounds.clone().unwrap_or_default() {
                editor.sounds.insert(login, (sound.path, sound.volume.unwrap_or(100.0)));
            }
            let (cooldown_min, only_live, keywords, permission, cooldown_sec) = match &rule.trigger {
                AlertTrigger::ViewerJoined { only_when_live, cooldown_min, .. } => {
                    (*cooldown_min, *only_when_live, String::new(), "everyone".to_string(), 30.0)
                }
                AlertTrigger::ChatKeyword { keywords, permission, cooldown_sec } => {
                    (180.0, true, keywords.join("\n"), permission.as_str().to_string(), *cooldown_sec)
                }
            };
            let sound = rule.sound_path.clone().unwrap_or_default();
            RuleForm {
                id: rule.id.clone().into(),
                name: rule.name.clone().into(),
                viewer: matches!(rule.trigger, AlertTrigger::ViewerJoined { .. }),
                cooldown_min: format!("{}", cooldown_min.round() as i64).into(),
                only_live,
                keywords: keywords.into(),
                permission: permission.into(),
                cooldown_sec: cooldown_sec.round() as i32,
                label: rule.label.clone().into(),
                duration: rule.duration_sec.round() as i32,
                message: rule.message.clone().into(),
                chat_message: rule.chat_message.clone().into(),
                media_path: rule.media_path.clone().into(),
                media_file: display_name(&rule.media_path).into(),
                sound_file: if sound.is_empty() { "".into() } else { display_name(&sound).into() },
                sound_path: sound.into(),
                sound_volume: rule.sound_volume.unwrap_or(100.0) as f32,
            }
        }
        None => RuleForm {
            id: "".into(),
            name: if viewer { "Stars".into() } else { "Mot-clé".into() },
            viewer,
            cooldown_min: "180".into(),
            only_live: true,
            keywords: "".into(),
            permission: "everyone".into(),
            cooldown_sec: 30,
            label: if viewer { "Une star est là".into() } else { "".into() },
            duration: 6,
            message: if viewer { "$(user) regarde le stream !".into() } else { "$(user) a dit le mot magique".into() },
            chat_message: "".into(),
            media_path: "".into(),
            media_file: "".into(),
            sound_path: "".into(),
            sound_file: "".into(),
            sound_volume: 100.0,
        },
    };
    // Un délai personnalisé reste choisi même s'il n'est pas dans la liste.
    let mut cooldowns: Vec<(String, String)> = COOLDOWNS.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
    if !cooldowns.iter().any(|(value, _)| *value == form.cooldown_min.as_str()) {
        cooldowns.push((form.cooldown_min.to_string(), format!("{} minutes", form.cooldown_min)));
    }
    alerts_state(ctx).editor = editor;
    ctx.ui(move |ui| {
        let alerts = ui.global::<Alerts>();
        alerts.set_cooldowns(choices(cooldowns));
        alerts.set_rule(form);
        ui.global::<AppGlobal>().set_dialog("rule".into());
    });
    refresh_people(ctx);
}

fn rule_json(form: &RuleForm, editor: &RuleEditor) -> Value {
    let trigger = if form.viewer {
        json!({ "type": "viewer_joined", "logins": editor.logins, "onlyWhenLive": form.only_live, "cooldownMin": form.cooldown_min.parse::<f64>().unwrap_or(180.0) })
    } else {
        let keywords: Vec<String> = form.keywords.lines().map(str::trim).filter(|k| !k.is_empty()).map(String::from).collect();
        json!({ "type": "chat_keyword", "keywords": keywords, "permission": form.permission.as_str(), "cooldownSec": form.cooldown_sec })
    };
    let mut rule = json!({
        "name": form.name.as_str(),
        "trigger": trigger,
        "label": form.label.as_str(),
        "message": form.message.as_str(),
        "chatMessage": form.chat_message.as_str(),
        "mediaPath": form.media_path.as_str(),
        "durationSec": form.duration,
        "soundPath": form.sound_path.as_str(),
        "soundVolume": form.sound_volume.round(),
    });
    if !form.id.is_empty() {
        rule["id"] = Value::String(form.id.to_string());
    }
    if form.viewer {
        let sounds: serde_json::Map<String, Value> = editor
            .sounds
            .iter()
            .map(|(login, (path, volume))| (login.clone(), json!({ "path": path, "volume": volume.round() })))
            .collect();
        rule["personalSounds"] = Value::Object(sounds);
    }
    rule
}

/// Choisit un fichier sur le disque (fenêtre de Windows), hors du fil de l'interface.
async fn pick_file(title: &str, name: &str, extensions: &[&str]) -> Option<PathBuf> {
    let title = title.to_string();
    let name = name.to_string();
    let extensions: Vec<String> = extensions.iter().map(|e| e.to_string()).collect();
    tokio::task::spawn_blocking(move || rfd::FileDialog::new().set_title(title).add_filter(name, &extensions).pick_file())
        .await
        .ok()
        .flatten()
}

const MEDIA_EXTENSIONS: &[&str] = &["webm", "mp4", "mov", "png", "jpg", "jpeg", "gif", "webp"];

fn open_trim(ctx: &Ctx, source: PathBuf, title: String, target: TrimTarget) {
    ctx.ui({
        let title = title.clone();
        move |ui| {
            let alerts = ui.global::<Alerts>();
            alerts.set_trim(TrimState {
                title: title.into(),
                loading: true,
                duration: 0.0,
                start: 0.0,
                end: 0.0,
                playing: false,
                playhead: 0.0,
                saving: false,
            });
            alerts.set_trim_bars(ModelRc::new(VecModel::<f32>::default()));
            alerts.set_trim_open(true);
        }
    });
    let ctx = ctx.clone();
    let task = ctx.clone();
    ctx.spawn(async move {
        let path = source.clone();
        let decoded = tokio::task::spawn_blocking(move || media::decode_file(&path)).await;
        let audio = match decoded {
            Ok(Ok(audio)) => Arc::new(audio),
            Ok(Err(error)) => {
                task.toast("error", format!("Ce fichier ne peut pas être lu. {error}"));
                task.ui(|ui| ui.global::<Alerts>().set_trim_open(false));
                return;
            }
            Err(_) => return,
        };
        let duration = audio.duration();
        let end = duration.min(media::DEFAULT_CLIP_SEC);
        let bars = audio.peaks(200);
        alerts_state(&task).trim = Some(TrimSession { source, audio, target, start: 0.0, end });
        task.ui(move |ui| {
            let alerts = ui.global::<Alerts>();
            alerts.set_trim_bars(ModelRc::new(VecModel::from(bars)));
            alerts.set_trim(TrimState {
                title: title.into(),
                loading: false,
                duration: duration as f32,
                start: 0.0,
                end: end as f32,
                playing: false,
                playhead: 0.0,
                saving: false,
            });
        });
    });
}

fn set_trim_range(ctx: &Ctx, start: f64, end: f64) {
    let range = {
        let mut state = alerts_state(ctx);
        let Some(session) = state.trim.as_mut() else { return };
        let duration = session.audio.duration();
        let moving_start = (start - session.start).abs() > 1e-9;
        let (from, to) = fit_range(start, end, moving_start, duration);
        session.start = from;
        session.end = to;
        (from, to)
    };
    ctx.ui(move |ui| {
        let alerts = ui.global::<Alerts>();
        let mut trim = alerts.get_trim();
        trim.start = range.0 as f32;
        trim.end = range.1 as f32;
        alerts.set_trim(trim);
    });
}

fn apply_trim(ctx: &Ctx, target: TrimTarget, stored: String) {
    match target {
        TrimTarget::RuleSound => ctx.ui(move |ui| {
            let alerts = ui.global::<Alerts>();
            let mut rule = alerts.get_rule();
            rule.sound_file = display_name(&stored).into();
            rule.sound_path = stored.into();
            alerts.set_rule(rule);
        }),
        TrimTarget::PersonSound(login) => {
            {
                let mut state = alerts_state(ctx);
                let volume = state.editor.sounds.get(&login).map(|(_, v)| *v).unwrap_or(100.0);
                state.editor.sounds.insert(login, (stored, volume));
            }
            push_people(ctx);
        }
        TrimTarget::EventSound(kind) => {
            let app = ctx.app.clone();
            ctx.run(None, async move {
                let mut alerts = serde_json::to_value(&app.bot.engine().settings().alerts)?;
                let entry = alerts
                    .as_object_mut()
                    .map(|map| map.entry(kind.as_str()).or_insert_with(|| json!({ "mediaPath": "", "durationSec": 6 })));
                if let Some(entry) = entry {
                    entry["soundPath"] = Value::String(stored);
                }
                app.call("bot.settings", json!({ "settings": { "alerts": alerts } })).await?;
                Ok(())
            });
        }
    }
}

fn set_event_media(ctx: &Ctx, kind: String, media_path: Option<String>, sound_path: Option<String>) {
    let app = ctx.app.clone();
    ctx.run(None, async move {
        let mut alerts = serde_json::to_value(&app.bot.engine().settings().alerts)?;
        let map = alerts.as_object_mut().ok_or_else(|| anyhow::anyhow!("réglages des alertes illisibles"))?;
        let mut entry = map.get(&kind).cloned().unwrap_or_else(|| json!({ "mediaPath": "", "durationSec": 6 }));
        if let Some(path) = media_path {
            entry["mediaPath"] = Value::String(path);
        }
        if let Some(path) = sound_path {
            if path.is_empty() {
                if let Some(object) = entry.as_object_mut() {
                    object.remove("soundPath");
                }
            } else {
                entry["soundPath"] = Value::String(path);
            }
        }
        let keep = entry["mediaPath"].as_str().is_some_and(|p| !p.is_empty()) || entry["soundPath"].as_str().is_some_and(|p| !p.is_empty());
        if keep {
            map.insert(kind, entry);
        } else {
            map.remove(&kind);
        }
        app.call("bot.settings", json!({ "settings": { "alerts": alerts } })).await?;
        Ok(())
    });
}

fn toggle_sound(ctx: &Ctx, path: String, volume: f32) {
    let player = ctx.app.audio.clone();
    if player.state().tag.as_deref() == Some(path.as_str()) {
        player.stop();
        ctx.ui(|ui| ui.global::<Alerts>().set_playing_sound("".into()));
        return;
    }
    let ctx2 = ctx.clone();
    ctx.spawn(async move {
        let file = PathBuf::from(&path);
        match tokio::task::spawn_blocking(move || media::decode_file(&file)).await {
            Ok(Ok(audio)) => {
                player.play(audio, volume, &path);
                let shown = path.clone();
                ctx2.ui(move |ui| ui.global::<Alerts>().set_playing_sound(shown.into()));
                // Fin de l'écoute : le bouton revient à « Écouter ».
                loop {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    if player.state().tag.as_deref() != Some(path.as_str()) {
                        break;
                    }
                }
                ctx2.ui(move |ui| {
                    let alerts = ui.global::<Alerts>();
                    if alerts.get_playing_sound() == path.as_str() {
                        alerts.set_playing_sound("".into());
                    }
                });
            }
            _ => ctx2.toast("error", "Ce fichier ne peut pas être lu."),
        }
    });
}

pub fn bind(ui: &AppWindow, ctx: &Ctx) {
    let alerts = ui.global::<Alerts>();

    {
        let ctx = ctx.clone();
        alerts.on_tab_changed(move |_| ctx.refresh_now());
    }
    {
        let ctx = ctx.clone();
        alerts.on_new_rule(move |viewer| open_rule(&ctx, None, viewer));
    }
    {
        let ctx = ctx.clone();
        alerts.on_edit_rule(move |id| {
            let rule = ctx.app.bot.engine().settings().alert_rules.into_iter().find(|rule| rule.id == id.as_str());
            if let Some(rule) = rule {
                let viewer = matches!(rule.trigger, AlertTrigger::ViewerJoined { .. });
                open_rule(&ctx, Some(rule), viewer);
            }
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_save_rule(move |form| {
            let rule = rule_json(&form, &alerts_state(&ctx).editor);
            let app = ctx.app.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                match app.call("bot.alertRules", json!({ "action": "set", "rule": rule })).await {
                    Ok(_) => {
                        done.toast("success", "Règle enregistrée.");
                        done.ui(|ui| ui.global::<AppGlobal>().set_dialog("".into()));
                    }
                    Err(error) => done.toast("error", error.to_string()),
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_remove_rule(move |id| {
            let app = ctx.app.clone();
            let id = id.to_string();
            let done = ctx.clone();
            ctx.spawn(async move {
                if let Err(error) = app.call("bot.alertRules", json!({ "action": "remove", "id": id })).await {
                    done.toast("error", error.to_string());
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_set_rule_enabled(move |id, enabled| {
            let app = ctx.app.clone();
            let id = id.to_string();
            let done = ctx.clone();
            ctx.spawn(async move {
                if let Err(error) = app.call("bot.alertRules", json!({ "action": "set", "rule": { "id": id, "enabled": enabled } })).await {
                    done.toast("error", error.to_string());
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_test_rule(move |id, login| {
            let app = ctx.app.clone();
            let mut params = json!({ "action": "test", "id": id.as_str() });
            if !login.is_empty() {
                params["login"] = Value::String(login.to_string());
            }
            ctx.run(None, async move {
                app.call("bot.alertRules", params).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_add_people(move |text| {
            {
                let mut state = alerts_state(&ctx);
                for login in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').map(normalize_login).filter(|l| !l.is_empty())
                {
                    if !state.editor.logins.contains(&login) {
                        state.editor.logins.push(login);
                    }
                }
            }
            refresh_people(&ctx);
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_remove_person(move |login| {
            {
                let mut state = alerts_state(&ctx);
                state.editor.logins.retain(|l| l != login.as_str());
                state.editor.sounds.remove(login.as_str());
            }
            push_people(&ctx);
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_pick_person_sound(move |login, name| {
            let ctx = ctx.clone();
            let login = login.to_string();
            let name = name.to_string();
            let task = ctx.clone();
            ctx.spawn(async move {
                if let Some(path) = pick_file("Choisir une musique", "Musique", media::AUDIO_EXTENSIONS).await {
                    open_trim(&task, path, name, TrimTarget::PersonSound(login));
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_recut_person_sound(move |login, name| {
            let path = alerts_state(&ctx).editor.sounds.get(login.as_str()).map(|(p, _)| p.clone());
            if let Some(path) = path {
                open_trim(&ctx, PathBuf::from(path), name.to_string(), TrimTarget::PersonSound(login.to_string()));
            }
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_clear_person_sound(move |login| {
            alerts_state(&ctx).editor.sounds.remove(login.as_str());
            push_people(&ctx);
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_set_person_volume(move |login, volume| {
            let path = {
                let mut state = alerts_state(&ctx);
                state.editor.sounds.get_mut(login.as_str()).map(|entry| {
                    entry.1 = volume as f64;
                    entry.0.clone()
                })
            };
            if let Some(path) = path {
                ctx.app.audio.set_volume(&path, volume);
            }
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_pick_rule_media(move || {
            let task = ctx.clone();
            ctx.spawn(async move {
                if let Some(path) = pick_file("Choisir un média", "Média", MEDIA_EXTENSIONS).await {
                    let path = path.to_string_lossy().into_owned();
                    task.ui(move |ui| {
                        let alerts = ui.global::<Alerts>();
                        let mut rule = alerts.get_rule();
                        rule.media_file = display_name(&path).into();
                        rule.media_path = path.into();
                        alerts.set_rule(rule);
                    });
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_pick_rule_sound(move || {
            let task = ctx.clone();
            ctx.spawn(async move {
                if let Some(path) = pick_file("Choisir une musique", "Musique", media::AUDIO_EXTENSIONS).await {
                    open_trim(&task, path, "Musique de la liste".into(), TrimTarget::RuleSound);
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_recut_rule_sound(move || {
            let weak = ctx.window.clone();
            if let Some(ui) = weak.upgrade() {
                let path = ui.global::<Alerts>().get_rule().sound_path.to_string();
                if !path.is_empty() {
                    open_trim(&ctx, PathBuf::from(path), "Musique de la liste".into(), TrimTarget::RuleSound);
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_toggle_sound(move |path, volume| toggle_sound(&ctx, path.to_string(), volume));
    }
    {
        let ctx = ctx.clone();
        alerts.on_set_preview_volume(move |path, volume| ctx.app.audio.set_volume(&path, volume));
    }

    // --- Réactions aux événements -----------------------------------------------------------
    {
        let ctx = ctx.clone();
        alerts.on_set_event_enabled(move |kind, enabled| {
            let app = ctx.app.clone();
            let kind = kind.to_string();
            ctx.run(None, async move {
                app.call("bot.settings", json!({ "settings": { "events": { kind: { "enabled": enabled } } } })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_set_event_message(move |kind, message| {
            let app = ctx.app.clone();
            let kind = kind.to_string();
            let message = message.to_string();
            ctx.run(None, async move {
                app.call("bot.settings", json!({ "settings": { "events": { kind: { "message": message } } } })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_pick_event_media(move |kind| {
            let kind = kind.to_string();
            let task = ctx.clone();
            ctx.spawn(async move {
                if let Some(path) = pick_file("Choisir un média", "Média", MEDIA_EXTENSIONS).await {
                    set_event_media(&task, kind, Some(path.to_string_lossy().into_owned()), None);
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_clear_event_media(move |kind| set_event_media(&ctx, kind.to_string(), Some(String::new()), None));
    }
    {
        let ctx = ctx.clone();
        alerts.on_pick_event_sound(move |kind| {
            let Some(kind) = BotEventType::parse(&kind) else { return };
            let label = EVENT_LABELS.iter().find(|(k, _)| *k == kind).map(|(_, l)| l.to_string()).unwrap_or_default();
            let task = ctx.clone();
            ctx.spawn(async move {
                if let Some(path) = pick_file("Choisir une musique", "Musique", media::AUDIO_EXTENSIONS).await {
                    open_trim(&task, path, label, TrimTarget::EventSound(kind));
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_clear_event_sound(move |kind| set_event_media(&ctx, kind.to_string(), None, Some(String::new())));
    }
    {
        let ctx = ctx.clone();
        alerts.on_test_event(move |kind| {
            let app = ctx.app.clone();
            let amount = match kind.as_str() {
                "raid" => 42,
                "cheer" => 100,
                _ => 3,
            };
            let kind = kind.to_string();
            ctx.run(None, async move {
                app.call("bot.testAlert", json!({ "type": kind, "user": "Spectateur", "amount": amount })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_set_auto_shoutout(move |enabled| {
            let app = ctx.app.clone();
            ctx.run(None, async move {
                app.call("bot.settings", json!({ "settings": { "autoShoutoutOnRaid": enabled } })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_add_overlay(move |kind, scene| {
            let app = ctx.app.clone();
            let kind = kind.to_string();
            let scene = scene.to_string();
            let done = ctx.clone();
            ctx.spawn(async move {
                let result: anyhow::Result<Option<OverlayAudioMode>> = async {
                    let video = app.obs.call("GetVideoSettings", None).await?;
                    let width = video["baseWidth"].as_f64().unwrap_or(1920.0);
                    let height = video["baseHeight"].as_f64().unwrap_or(1080.0);
                    if kind == "alerts" {
                        let name = add_browser_overlay(
                            &app.obs,
                            &scene,
                            &crate::overlay_sources::alerts_source(),
                            &app.server().overlay_url("alerts"),
                            width as u32,
                            height as u32,
                        )
                        .await?;
                        Ok(Some(configure_overlay_audio(&app.obs, &name).await?))
                    } else {
                        add_browser_overlay(
                            &app.obs,
                            &scene,
                            &format!("{OVERLAY_SOURCE_PREFIX}Chat"),
                            &app.server().overlay_url("chat"),
                            (width / 3.5).round() as u32,
                            (height * 0.7).round() as u32,
                        )
                        .await?;
                        Ok(None)
                    }
                }
                .await;
                match result {
                    Ok(Some(OverlayAudioMode::Obs)) => {
                        done.toast("success", format!("Ajouté à {scene}. Le son part dans le stream et dans ton casque."))
                    }
                    Ok(Some(OverlayAudioMode::Desktop)) => {
                        done.toast("success", format!("Ajouté à {scene}. Le son passe par ta capture de l'audio du bureau."))
                    }
                    Ok(None) => done.toast("success", format!("Ajouté à {scene}.")),
                    Err(error) => done.toast("error", error.to_string()),
                }
            });
        });
    }

    // --- Widgets -------------------------------------------------------------------------------
    {
        let ctx = ctx.clone();
        alerts.on_select_widget(move |id| {
            {
                let mut state = alerts_state(&ctx);
                state.selected_widget = Some(id.to_string());
                state.saved_widget = None;
            }
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_edit_widget(move |draft| {
            let dirty = alerts_state(&ctx).saved_widget.as_ref().is_some_and(|saved| {
                saved.name != draft.name.as_str()
                    || saved.html != draft.html.as_str()
                    || saved.css != draft.css.as_str()
                    || saved.js != draft.js.as_str()
                    || saved.width.round() as i32 != draft.width
                    || saved.height.round() as i32 != draft.height
            });
            ctx.ui(move |ui| ui.global::<Alerts>().set_widget_dirty(dirty));
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_save_widget(move || {
            let Some(ui) = ctx.window.upgrade() else { return };
            let draft = ui.global::<Alerts>().get_widget();
            let widget = json!({
                "id": draft.id.as_str(),
                "name": draft.name.as_str(),
                "html": draft.html.as_str(),
                "css": draft.css.as_str(),
                "js": draft.js.as_str(),
                "width": draft.width,
                "height": draft.height,
            });
            let app = ctx.app.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                match app.call("bot.widgets", json!({ "action": "set", "widget": widget })).await {
                    Ok(_) => {
                        done.toast("success", "Widget enregistré.");
                        alerts_state(&done).saved_widget = None;
                        // La source dans OBS recharge la page enregistrée.
                        if let Some(saved) = app.bot.engine().settings().widgets.iter().find(|w| w.id == draft.id.as_str()) {
                            let _ = app.obs.request("PressInputPropertiesButton", json!({ "inputName": format!("{OVERLAY_SOURCE_PREFIX}{}", saved.name), "propertyName": "refreshnocache" })).await;
                        }
                    }
                    Err(error) => done.toast("error", error.to_string()),
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_remove_widget(move |id| {
            let app = ctx.app.clone();
            let id = id.to_string();
            let done = ctx.clone();
            ctx.spawn(async move {
                if let Err(error) = app.call("bot.widgets", json!({ "action": "remove", "id": id })).await {
                    done.toast("error", error.to_string());
                }
                {
                    let mut state = alerts_state(&done);
                    state.selected_widget = None;
                    state.saved_widget = None;
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_create_from_template(move |template_id| {
            let Some(template) = obscontrol_bot::widget_templates().into_iter().find(|t| t.id == template_id.as_str()) else { return };
            let app = ctx.app.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                let widget = json!({ "name": template.name, "html": template.html, "css": template.css, "js": template.js, "width": template.width, "height": template.height });
                match app.call("bot.widgets", json!({ "action": "set", "widget": widget })).await {
                    Ok(saved) => {
                        {
                            let mut state = alerts_state(&done);
                            state.selected_widget = saved["id"].as_str().map(String::from);
                            state.saved_widget = None;
                        }
                        done.ui(|ui| {
                            if ui.global::<AppGlobal>().get_dialog() == "templates" {
                                ui.global::<AppGlobal>().set_dialog("".into());
                            }
                        });
                    }
                    Err(error) => done.toast("error", error.to_string()),
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_add_widget_to_scene(move |id, scene| {
            let app = ctx.app.clone();
            let id = id.to_string();
            let scene = scene.to_string();
            let done = ctx.clone();
            ctx.spawn(async move {
                match app.call("bot.widgets", json!({ "action": "add_to_scene", "id": id, "scene": scene })).await {
                    Ok(_) => done.toast("success", format!("Ajouté à {scene}.")),
                    Err(error) => done.toast("error", error.to_string()),
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_test_follow(move || {
            let app = ctx.app.clone();
            ctx.run(None, async move {
                app.call("bot.testAlert", json!({ "type": "follow", "user": "Spectateur" })).await?;
                Ok(())
            });
        });
    }

    // --- Choix du passage ----------------------------------------------------------------------
    {
        let ctx = ctx.clone();
        alerts.on_trim_set(move |start, end| set_trim_range(&ctx, start as f64, end as f64));
    }
    {
        let ctx = ctx.clone();
        alerts.on_trim_play(move || {
            let player = ctx.app.audio.clone();
            if player.state().tag.as_deref() == Some("trim") {
                player.stop();
                ctx.ui(|ui| {
                    let alerts = ui.global::<Alerts>();
                    let mut trim = alerts.get_trim();
                    trim.playing = false;
                    alerts.set_trim(trim);
                });
                return;
            }
            let session = alerts_state(&ctx).trim.as_ref().map(|s| (s.audio.clone(), s.start, s.end));
            let Some((audio, start, end)) = session else { return };
            // Les mêmes fondus que dans le fichier enregistré.
            player.play(audio.clip(start, end), 100.0, "trim");
            let task = ctx.clone();
            ctx.spawn(async move {
                let begun = std::time::Instant::now();
                loop {
                    let playing = player.state().tag.as_deref() == Some("trim");
                    let head = start + begun.elapsed().as_secs_f64();
                    task.ui(move |ui| {
                        let alerts = ui.global::<Alerts>();
                        let mut trim = alerts.get_trim();
                        trim.playing = playing;
                        trim.playhead = head as f32;
                        alerts.set_trim(trim);
                    });
                    if !playing || head > end {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(33)).await;
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_trim_save(move || {
            let session = alerts_state(&ctx).trim.take();
            let Some(session) = session else { return };
            ctx.app.audio.stop();
            ctx.ui(|ui| {
                let alerts = ui.global::<Alerts>();
                let mut trim = alerts.get_trim();
                trim.saving = true;
                alerts.set_trim(trim);
            });
            let library = ctx.app.library.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                let name = session.source.file_stem().and_then(|s| s.to_str()).unwrap_or("musique").to_string();
                let base = regex::Regex::new(r"(?i)-[0-9a-f]{8}$").expect("regex valide").replace(&name, "").into_owned();
                let audio = session.audio.clone();
                let (start, end) = (session.start, session.end);
                let saved = tokio::task::spawn_blocking(move || library.save_clip(&audio.clip(start, end), &base)).await;
                match saved {
                    Ok(Ok(stored)) => {
                        apply_trim(&done, session.target, stored);
                        done.ui(|ui| ui.global::<Alerts>().set_trim_open(false));
                    }
                    Ok(Err(error)) => done.toast("error", error.to_string()),
                    Err(_) => {}
                }
            });
        });
    }
    {
        let ctx = ctx.clone();
        alerts.on_trim_cancel(move || {
            alerts_state(&ctx).trim = None;
            if ctx.app.audio.state().tag.as_deref() == Some("trim") {
                ctx.app.audio.stop();
            }
            ctx.ui(|ui| ui.global::<Alerts>().set_trim_open(false));
        });
    }
}
