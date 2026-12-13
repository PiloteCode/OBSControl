// Page Direct : lancement, sorties, scènes, performances, audio et stars présentes.
use futures_util::future::join_all;
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, VecModel};

use obscontrol_obs::{ConnectionState, ObsClient, ObsError};

use super::{Ctx, format};
use crate::{Alerts, AppWindow, AudioRow, Dash, OutputRow, Star, StatValue};

/// Destinations du plugin. Il peut manquer : le tableau de bord reste utilisable sans multistream.
pub async fn destinations(obs: &ObsClient) -> Result<Value, ObsError> {
    match obs.vendor("list_destinations", Value::Null).await {
        Ok(mut value) => {
            value["pluginLoaded"] = Value::Bool(true);
            Ok(value)
        }
        Err(ObsError::PluginMissing(_)) => Ok(json!({ "pluginLoaded": false, "destinations": [], "main": null })),
        Err(error) => Err(error),
    }
}

fn stat(value: String, bad: bool) -> StatValue {
    StatValue { value: value.into(), bad }
}

fn ratio(part: f64, total: f64) -> f64 {
    if total > 0.0 { part / total } else { 0.0 }
}

pub async fn refresh_snapshot(ctx: &Ctx) {
    if ctx.app.obs.state() != ConnectionState::Connected {
        ctx.ui(|ui| ui.global::<Dash>().set_ready(false));
        return;
    }
    let obs = &ctx.app.obs;
    let (stats, stream, record, scenes, multi) = tokio::join!(
        obs.call("GetStats", None),
        obs.call("GetStreamStatus", None),
        obs.call("GetRecordStatus", None),
        obs.call("GetSceneList", None),
        destinations(obs),
    );
    let (stats, stream, record, scenes, multi) = match (stats, stream, record, scenes, multi) {
        (Ok(a), Ok(b), Ok(c), Ok(d), Ok(e)) => (a, b, c, d, e),
        (a, b, c, d, e) => {
            let error =
                [a.err(), b.err(), c.err(), d.err(), e.err()].into_iter().flatten().next().map(|e| e.to_string()).unwrap_or_default();
            ctx.ui(move |ui| ui.global::<Dash>().set_poll_error(error.into()));
            return;
        }
    };

    let live = stream["outputActive"].as_bool().unwrap_or(false);
    let main = &multi["main"];
    let mut outputs = vec![OutputRow {
        id: "main".into(),
        name: main["serviceName"].as_str().filter(|s| !s.is_empty()).unwrap_or("OBS").into(),
        platform: "".into(),
        state: if main["active"].as_bool().unwrap_or(live) { "live".into() } else { "offline".into() },
        rate: if main["active"].as_bool() == Some(true) { format::bitrate(main["kbps"].as_f64().unwrap_or(0.0)).into() } else { "".into() },
        error: "".into(),
        main: true,
    }];
    let mut missing = Vec::new();
    for destination in multi["destinations"].as_array().into_iter().flatten() {
        let state = destination["state"].as_str().unwrap_or("offline").to_string();
        if destination["enabled"].as_bool() == Some(true) && destination["hasKey"].as_bool() == Some(false) {
            missing.push(destination["name"].as_str().unwrap_or_default().to_string());
        }
        outputs.push(OutputRow {
            id: destination["id"].as_str().unwrap_or_default().into(),
            name: destination["name"].as_str().unwrap_or_default().into(),
            platform: destination["platform"].as_str().unwrap_or("custom").into(),
            rate: if state == "live" { format::bitrate(destination["kbps"].as_f64().unwrap_or(0.0)).into() } else { "".into() },
            state: state.into(),
            error: destination["lastError"].as_str().unwrap_or_default().into(),
            main: false,
        });
    }

    let f = |value: &Value, key: &str| value[key].as_f64().unwrap_or(0.0);
    let cpu = stat(format!("{} %", format::decimal(f(&stats, "cpuUsage"), 1)), false);
    let fps = stat(format!("{}", f(&stats, "activeFps").round() as i64), false);
    let memory = stat(format!("{} Go", format::decimal(f(&stats, "memoryUsage") / 1024.0, 1)), false);
    let render = stat(
        format::percent(f(&stats, "renderSkippedFrames"), f(&stats, "renderTotalFrames")),
        ratio(f(&stats, "renderSkippedFrames"), f(&stats, "renderTotalFrames")) > 0.01,
    );
    let encode = stat(
        format::percent(f(&stats, "outputSkippedFrames"), f(&stats, "outputTotalFrames")),
        ratio(f(&stats, "outputSkippedFrames"), f(&stats, "outputTotalFrames")) > 0.01,
    );
    let network = stat(
        format::percent(f(&stream, "outputSkippedFrames"), f(&stream, "outputTotalFrames")),
        ratio(f(&stream, "outputSkippedFrames"), f(&stream, "outputTotalFrames")) > 0.01,
    );

    let uptime = format::uptime(f(&stream, "outputDuration"));
    let recording = record["outputActive"].as_bool().unwrap_or(false);
    let record_time = format::uptime(f(&record, "outputDuration"));
    let current = scenes["currentProgramSceneName"].as_str().unwrap_or_default().to_string();
    let mut names: Vec<String> =
        scenes["scenes"].as_array().into_iter().flatten().filter_map(|s| s["sceneName"].as_str().map(String::from)).collect();
    names.reverse();
    let plugin_loaded = multi["pluginLoaded"].as_bool().unwrap_or(false);
    let main_service = main["serviceName"].as_str().filter(|s| !s.is_empty()).unwrap_or("OBS").to_string();
    let missing = missing.join(", ");

    ctx.ui(move |ui| {
        let dash = ui.global::<Dash>();
        dash.set_ready(true);
        dash.set_poll_error("".into());
        dash.set_live(live);
        dash.set_uptime(uptime.into());
        dash.set_recording(recording);
        dash.set_record_time(record_time.into());
        dash.set_current_scene(current.into());
        if let Some(model) = super::sync_model(dash.get_outputs(), outputs) {
            dash.set_outputs(model);
        }
        if let Some(model) = super::sync_model(dash.get_scenes(), names.into_iter().map(Into::into).collect()) {
            dash.set_scenes(model);
        }
        dash.set_main_service(main_service.into());
        dash.set_cpu(cpu);
        dash.set_fps(fps);
        dash.set_memory(memory);
        dash.set_drop_render(render);
        dash.set_drop_encode(encode);
        dash.set_drop_network(network);
        dash.set_missing_keys(missing.into());
        dash.set_plugin_loaded(plugin_loaded);
    });
}

pub async fn refresh_scenes(ctx: &Ctx) {
    if ctx.app.obs.state() != ConnectionState::Connected {
        return;
    }
    let Ok(list) = ctx.app.obs.call("GetSceneList", None).await else { return };
    let mut names: Vec<String> =
        list["scenes"].as_array().into_iter().flatten().filter_map(|s| s["sceneName"].as_str().map(String::from)).collect();
    names.reverse();
    ctx.ui(move |ui| {
        let dash = ui.global::<Dash>();
        if let Some(model) = super::sync_model(dash.get_scenes(), names.iter().cloned().map(Into::into).collect()) {
            dash.set_scenes(model);
        }
        let alerts = ui.global::<Alerts>();
        let options: Vec<crate::Choice> =
            names.into_iter().map(|name| crate::Choice { value: name.clone().into(), label: name.into() }).collect();
        if let Some(model) = super::sync_model(alerts.get_scene_options(), options) {
            alerts.set_scene_options(model);
        }
    });
}

pub async fn refresh_audio(ctx: &Ctx) {
    if ctx.app.obs.state() != ConnectionState::Connected {
        return;
    }
    let obs = ctx.app.obs.clone();
    let Ok(list) = obs.call("GetInputList", None).await else { return };
    let names: Vec<String> =
        list["inputs"].as_array().into_iter().flatten().filter_map(|i| i["inputName"].as_str().map(String::from)).collect();
    let rows = join_all(names.into_iter().map(|name| {
        let obs = obs.clone();
        async move {
            let target = json!({ "inputName": name });
            let (volume, mute) = tokio::join!(obs.request("GetInputVolume", target.clone()), obs.request("GetInputMute", target));
            // Une source sans audio refuse ces requêtes : elle n'apparaît pas.
            match (volume, mute) {
                (Ok(volume), Ok(mute)) => Some(AudioRow {
                    name: name.into(),
                    volume_db: volume["inputVolumeDb"].as_f64().unwrap_or(-100.0) as f32,
                    muted: mute["inputMuted"].as_bool().unwrap_or(false),
                }),
                _ => None,
            }
        }
    }))
    .await;
    let rows: Vec<AudioRow> = rows.into_iter().flatten().collect();
    ctx.ui(move |ui| {
        let dash = ui.global::<Dash>();
        if let Some(model) = super::sync_model(dash.get_audio(), rows) {
            dash.set_audio(model);
        }
    });
}

pub fn stars(ctx: &Ctx, present: &[crate::runtime::PresentStar]) -> Vec<(String, String, Option<super::SharedPixels>)> {
    present
        .iter()
        .map(|star| {
            let pixels = star.avatar_url.as_deref().and_then(|url| ctx.state.avatars.get(url));
            (star.login.clone(), star.display_name.clone(), pixels)
        })
        .collect()
}

pub fn star_model(rows: Vec<(String, String, Option<super::SharedPixels>)>) -> ModelRc<Star> {
    ModelRc::new(VecModel::from(
        rows.into_iter()
            .map(|(login, name, pixels)| Star {
                login: login.into(),
                initials: super::format::initials(&name).into(),
                name: name.into(),
                avatar: pixels.map(slint::Image::from_rgba8).unwrap_or_default(),
            })
            .collect::<Vec<_>>(),
    ))
}

pub async fn refresh_present(ctx: &Ctx) {
    let present = ctx.app.bot.present_stars();
    ctx.state.avatars.fetch_missing(present.iter().filter_map(|s| s.avatar_url.clone())).await;
    let rows = stars(ctx, &present);
    ctx.ui(move |ui| {
        let rows_alerts = rows.clone();
        ui.global::<Dash>().set_present(star_model(rows));
        ui.global::<Alerts>().set_present(star_model(rows_alerts));
    });
}

pub fn bind(ui: &AppWindow, ctx: &Ctx) {
    let dash = ui.global::<Dash>();
    {
        let ctx = ctx.clone();
        dash.on_set_scene(move |scene| {
            let obs = ctx.app.obs.clone();
            let scene = scene.to_string();
            ctx.run(None, async move {
                obs.request("SetCurrentProgramScene", json!({ "sceneName": scene })).await?;
                Ok(())
            });
        });
    }
    let busy = |ctx: &Ctx, value: bool| ctx.ui(move |ui| ui.global::<Dash>().set_busy(value));
    {
        let ctx = ctx.clone();
        dash.on_start_stream(move || {
            busy(&ctx, true);
            let obs = ctx.app.obs.clone();
            let done = ctx.clone();
            ctx.run(None, async move {
                let result = match obs.vendor("start_all", Value::Null).await {
                    Err(ObsError::PluginMissing(_)) => obs.call("StartStream", None).await.map(|_| Value::Null),
                    other => other,
                };
                busy(&done, false);
                result?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        dash.on_stop_stream(move || {
            busy(&ctx, true);
            let obs = ctx.app.obs.clone();
            let done = ctx.clone();
            ctx.run(None, async move {
                let result = match obs.vendor("stop_all", json!({ "includeMain": true })).await {
                    Err(ObsError::PluginMissing(_)) => obs.call("StopStream", None).await.map(|_| Value::Null),
                    other => other,
                };
                busy(&done, false);
                result?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        dash.on_toggle_record(move || {
            let obs = ctx.app.obs.clone();
            ctx.run(None, async move {
                obs.call("ToggleRecord", None).await?;
                Ok(())
            });
        });
    }
    {
        let ctx = ctx.clone();
        dash.on_set_volume(move |input, db| {
            let obs = ctx.app.obs.clone();
            let input = input.to_string();
            ctx.spawn(async move {
                let _ = obs.request("SetInputVolume", json!({ "inputName": input, "inputVolumeDb": db })).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        dash.on_set_mute(move |input, muted| {
            let obs = ctx.app.obs.clone();
            let input = input.to_string();
            let after = ctx.clone();
            ctx.spawn(async move {
                if let Err(error) = obs.request("SetInputMute", json!({ "inputName": input, "inputMuted": muted })).await {
                    after.toast("error", error.to_string());
                }
                refresh_audio(&after).await;
            });
        });
    }
}
