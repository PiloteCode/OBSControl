// Page Multistream : stream principal d'OBS et destinations du plugin natif.
use serde_json::{Value, json};
use slint::ComponentHandle;

use obscontrol_obs::ConnectionState;
use obscontrol_tools::platform_server;
use obscontrol_twitch::TwitchRole;

use super::{Ctx, choices, format};
use crate::{App as AppGlobal, AppWindow, Destination, DestinationForm, MainStream, Multi};

fn destination_row(value: &Value) -> Destination {
    let s = |key: &str| value[key].as_str().unwrap_or_default().to_string();
    let f = |key: &str| value[key].as_f64().unwrap_or(0.0);
    Destination {
        id: s("id").into(),
        name: s("name").into(),
        platform: value["platform"].as_str().unwrap_or("custom").into(),
        server: s("server").into(),
        has_key: value["hasKey"].as_bool().unwrap_or(false),
        enabled: value["enabled"].as_bool().unwrap_or(true),
        shared: value["encoderMode"].as_str() != Some("dedicated"),
        video_bitrate: f("videoBitrate") as i32,
        state: value["state"].as_str().unwrap_or("offline").into(),
        last_error: s("lastError").into(),
        warning: s("warning").into(),
        rate: format::bitrate(f("kbps")).into(),
        uptime: format::uptime(f("uptimeSec") * 1000.0).into(),
        dropped: f("framesDropped") as i32,
    }
}

pub async fn refresh(ctx: &Ctx) {
    if ctx.app.obs.state() != ConnectionState::Connected {
        return;
    }
    let Ok(data) = super::dashboard::destinations(&ctx.app.obs).await else { return };
    let plugin_loaded = data["pluginLoaded"].as_bool().unwrap_or(false);
    let rows: Vec<Destination> = data["destinations"].as_array().into_iter().flatten().map(destination_row).collect();
    let main = &data["main"];
    let active = main["active"].as_bool().unwrap_or(false);
    let keyint = main["keyintSec"].as_f64();
    let keyint_warning = match keyint {
        Some(seconds) if active && seconds != 2.0 => format!(
            "Intervalle d'images clés : {}. Twitch et YouTube demandent 2 s : règle-le dans OBS (Paramètres, Sortie), sinon ils peuvent refuser le flux ou le dégrader.",
            if seconds == 0.0 { "automatique".to_string() } else { format!("{seconds} s") }
        ),
        _ => String::new(),
    };
    let main = MainStream {
        active,
        service: main["serviceName"].as_str().unwrap_or_default().into(),
        server: main["server"].as_str().unwrap_or_default().into(),
        has_key: main["hasKey"].as_bool().unwrap_or(false),
        rate: format::bitrate(main["kbps"].as_f64().unwrap_or(0.0)).into(),
        codec: main["videoCodec"].as_str().unwrap_or_default().to_uppercase().into(),
        dropped: main["framesDropped"].as_f64().unwrap_or(0.0) as i32,
        keyint_warning: keyint_warning.into(),
    };
    ctx.ui(move |ui| {
        let multi = ui.global::<Multi>();
        multi.set_plugin_loaded(plugin_loaded);
        multi.set_main(main);
        if let Some(model) = super::sync_model(multi.get_destinations(), rows) {
            multi.set_destinations(model);
        }
    });
}

async fn load_encoders(ctx: &Ctx) {
    let Ok(encoders) = ctx.app.obs.vendor("list_encoders", Value::Null).await else { return };
    let mut options = vec![(String::new(), "Le même que le stream principal".to_string())];
    for encoder in encoders["video"].as_array().into_iter().flatten() {
        if encoder["deprecated"].as_bool() == Some(true) {
            continue;
        }
        options.push((encoder["id"].as_str().unwrap_or_default().into(), encoder["displayName"].as_str().unwrap_or_default().into()));
    }
    ctx.ui(move |ui| ui.global::<Multi>().set_encoders(choices(options)));
}

fn new_form() -> DestinationForm {
    DestinationForm {
        id: "".into(),
        name: "YouTube".into(),
        platform: "youtube".into(),
        server: "".into(),
        key: "".into(),
        enabled: true,
        shared: true,
        video_encoder: "".into(),
        video_bitrate: 6000,
        audio_bitrate: 160,
        keyint_sec: 2,
        preset: "".into(),
        width: 0,
        height: 0,
    }
}

fn main_service(platform: &str, key: &str, server: &str) -> anyhow::Result<Value> {
    Ok(match platform {
        "twitch" => {
            json!({ "streamServiceType": "rtmp_common", "streamServiceSettings": { "service": "Twitch", "server": "auto", "key": key } })
        }
        "youtube" => json!({
            "streamServiceType": "rtmp_common",
            "streamServiceSettings": { "service": "YouTube - RTMPS", "server": platform_server("youtube").unwrap_or_default(), "key": key }
        }),
        _ => {
            if server.is_empty() {
                anyhow::bail!("Indique le serveur RTMP.");
            }
            json!({ "streamServiceType": "rtmp_custom", "streamServiceSettings": { "server": server, "key": key, "use_auth": false } })
        }
    })
}

pub fn bind(ui: &AppWindow, ctx: &Ctx) {
    let multi = ui.global::<Multi>();
    multi.set_twitch_server(platform_server("twitch").unwrap_or_default().into());
    multi.set_youtube_server(platform_server("youtube").unwrap_or_default().into());
    let busy = |ctx: &Ctx, value: bool| ctx.ui(move |ui| ui.global::<Multi>().set_busy(value));

    {
        let ctx = ctx.clone();
        multi.on_new_destination(move || {
            ctx.ui(|ui| {
                ui.global::<Multi>().set_form(new_form());
                ui.global::<AppGlobal>().set_dialog("destination".into());
            });
            let loader = ctx.clone();
            ctx.spawn(async move { load_encoders(&loader).await });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_edit_destination(move |id| {
            let id = id.to_string();
            let loader = ctx.clone();
            ctx.spawn(async move {
                load_encoders(&loader).await;
                let Ok(data) = super::dashboard::destinations(&loader.app.obs).await else { return };
                let Some(found) = data["destinations"].as_array().into_iter().flatten().find(|d| d["id"] == id.as_str()).cloned() else {
                    return;
                };
                let s = |key: &str| found[key].as_str().unwrap_or_default().to_string();
                let i = |key: &str| found[key].as_f64().unwrap_or(0.0) as i32;
                let form = DestinationForm {
                    id: s("id").into(),
                    name: s("name").into(),
                    platform: found["platform"].as_str().unwrap_or("custom").into(),
                    server: s("server").into(),
                    key: "".into(),
                    enabled: found["enabled"].as_bool().unwrap_or(true),
                    shared: found["encoderMode"].as_str() != Some("dedicated"),
                    video_encoder: s("videoEncoder").into(),
                    video_bitrate: i("videoBitrate"),
                    audio_bitrate: i("audioBitrate"),
                    keyint_sec: i("keyintSec"),
                    preset: s("preset").into(),
                    width: i("width"),
                    height: i("height"),
                };
                loader.ui(move |ui| {
                    ui.global::<Multi>().set_form(form);
                    ui.global::<AppGlobal>().set_dialog("destination".into());
                });
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_save_destination(move |form| {
            busy(&ctx, true);
            let obs = ctx.app.obs.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                let platform = form.platform.to_string();
                let server = if form.server.is_empty() {
                    platform_server(&platform).unwrap_or_default().to_string()
                } else {
                    form.server.to_string()
                };
                let mut payload = json!({
                    "name": form.name.as_str(),
                    "platform": platform,
                    "server": server,
                    "enabled": form.enabled,
                    "encoderMode": if form.shared { "shared" } else { "dedicated" },
                    "videoEncoder": form.video_encoder.as_str(),
                    "videoBitrate": form.video_bitrate,
                    "audioBitrate": form.audio_bitrate,
                    "keyintSec": form.keyint_sec,
                    "preset": form.preset.as_str(),
                    "width": form.width,
                    "height": form.height,
                });
                let result: anyhow::Result<()> = async {
                    if form.id.is_empty() {
                        if !form.key.is_empty() {
                            payload["key"] = Value::String(form.key.to_string());
                        }
                        obs.vendor("add_destination", payload).await?;
                    } else {
                        payload["id"] = Value::String(form.id.to_string());
                        obs.vendor("update_destination", payload).await?;
                        if !form.key.is_empty() {
                            obs.vendor("set_destination_key", json!({ "id": form.id.as_str(), "key": form.key.as_str() })).await?;
                        }
                    }
                    Ok(())
                }
                .await;
                busy(&done, false);
                match result {
                    Ok(()) => done.ui(|ui| ui.global::<AppGlobal>().set_dialog("".into())),
                    Err(error) => done.toast("error", error.to_string()),
                }
                done.refresh_now();
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_remove_destination(move |id| {
            let obs = ctx.app.obs.clone();
            let id = id.to_string();
            ctx.run(None, async move {
                obs.vendor("remove_destination", json!({ "id": id })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_toggle_destination(move |id, start| {
            let obs = ctx.app.obs.clone();
            let id = id.to_string();
            ctx.run(None, async move {
                obs.vendor(if start { "start_destination" } else { "stop_destination" }, json!({ "id": id })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_set_enabled(move |id, enabled| {
            let obs = ctx.app.obs.clone();
            let id = id.to_string();
            ctx.run(None, async move {
                obs.vendor("update_destination", json!({ "id": id, "enabled": enabled })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_import_key(move |id, platform| {
            let app = ctx.app.clone();
            let id = id.to_string();
            let platform = platform.to_string();
            ctx.run(Some("Clé récupérée et enregistrée."), async move {
                // La clé va directement de la plateforme au plugin, sans passer par l'interface.
                let key = if platform == "twitch" {
                    let _ = app.helix.require_account(TwitchRole::Broadcaster)?;
                    app.helix.get_stream_key().await?
                } else {
                    app.youtube.get_stream_key().await?.1
                };
                app.obs.vendor("set_destination_key", json!({ "id": id, "key": key })).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_save_main(move |platform, key, server| {
            let obs = ctx.app.obs.clone();
            let done = ctx.clone();
            ctx.spawn(async move {
                let result: anyhow::Result<()> = async {
                    let settings = main_service(&platform, &key, &server)?;
                    obs.request("SetStreamServiceSettings", settings).await?;
                    Ok(())
                }
                .await;
                match result {
                    Ok(()) => {
                        done.toast("success", "Stream principal enregistré.");
                        done.ui(|ui| ui.global::<AppGlobal>().set_dialog("".into()));
                    }
                    Err(error) => done.toast("error", error.to_string()),
                }
                done.refresh_now();
            });
        });
    }
    {
        let ctx = ctx.clone();
        multi.on_import_main(move |platform| {
            let app = ctx.app.clone();
            let done = ctx.clone();
            let platform = platform.to_string();
            ctx.spawn(async move {
                let result: anyhow::Result<()> = async {
                    let key = if platform == "twitch" { app.helix.get_stream_key().await? } else { app.youtube.get_stream_key().await?.1 };
                    app.obs.request("SetStreamServiceSettings", main_service(&platform, &key, "")?).await?;
                    Ok(())
                }
                .await;
                match result {
                    Ok(()) => {
                        done.toast("success", "Stream principal enregistré.");
                        done.ui(|ui| ui.global::<AppGlobal>().set_dialog("".into()));
                    }
                    Err(error) => done.toast("error", error.to_string()),
                }
                done.refresh_now();
            });
        });
    }
}
