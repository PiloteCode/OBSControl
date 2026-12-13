// Page Claude : conversation, outils en cours, captures d'OBS et validations.
use std::cell::RefCell;
use std::rc::Rc;

use base64::Engine;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::Ctx;
use crate::chat::ChatEvent;
use crate::{AppWindow, ChatItem, Claude};

thread_local! {
    static ITEMS: RefCell<Option<Rc<VecModel<ChatItem>>>> = const { RefCell::new(None) };
}

fn items() -> Option<Rc<VecModel<ChatItem>>> {
    ITEMS.with(|cell| cell.borrow().clone())
}

fn item(kind: &str) -> ChatItem {
    ChatItem { kind: kind.into(), ..Default::default() }
}

fn pretty(value: &serde_json::Value) -> String {
    if value.as_object().is_some_and(|map| map.is_empty()) {
        return String::new();
    }
    serde_json::to_string_pretty(value).unwrap_or_default()
}

pub async fn refresh(ctx: &Ctx) {
    let ready = ctx.app.chat().has_key();
    let busy = ctx.app.chat().is_busy();
    let auto = ctx.app.store.settings().chat.autonomy == "auto";
    ctx.ui(move |ui| {
        let claude = ui.global::<Claude>();
        claude.set_ready(ready);
        claude.set_busy(busy);
        claude.set_auto(auto);
    });
}

pub fn on_event(ctx: &Ctx, event: ChatEvent) {
    // Les images se décodent hors du fil de l'interface.
    if let ChatEvent::ToolResult { id, is_error, text, image: Some((data, _)) } = &event {
        let (id, is_error, text, data) = (id.clone(), *is_error, text.clone(), data.clone());
        let ctx2 = ctx.clone();
        ctx.spawn(async move {
            let pixels = base64::engine::general_purpose::STANDARD.decode(data).ok().and_then(|bytes| super::images::decode_full(&bytes));
            ctx2.ui(move |_| apply_result(&id, is_error, &text, pixels.map(slint::Image::from_rgba8)));
        });
        return;
    }
    ctx.ui(move |ui| {
        let Some(model) = items() else { return };
        match event {
            ChatEvent::Status { busy } => ui.global::<Claude>().set_busy(busy),
            ChatEvent::Text(delta) => {
                let last = model.row_count().checked_sub(1).and_then(|i| model.row_data(i).map(|row| (i, row)));
                match last {
                    Some((index, mut row)) if row.kind == "assistant" => {
                        row.text = format!("{}{}", row.text, delta).into();
                        model.set_row_data(index, row);
                    }
                    _ => {
                        let mut row = item("assistant");
                        row.text = delta.into();
                        model.push(row);
                    }
                }
            }
            ChatEvent::ToolStart { id, name, title, input, .. } => {
                let mut row = item("tool");
                row.id = id.into();
                row.name = name.into();
                row.title = title.into();
                row.input = pretty(&input).into();
                row.state = "pending".into();
                model.push(row);
            }
            ChatEvent::ToolResult { id, is_error, text, image: None } => apply_result(&id, is_error, &text, None),
            ChatEvent::ToolResult { .. } => {}
            ChatEvent::Approval { id, title, input, .. } => {
                let mut row = item("approval");
                row.id = id.into();
                row.title = title.into();
                row.input = pretty(&input).into();
                row.state = "pending".into();
                model.push(row);
            }
            ChatEvent::ApprovalDone { id, approved } => {
                for index in 0..model.row_count() {
                    if let Some(mut row) = model.row_data(index) {
                        if row.kind == "approval" && row.id == id.as_str() {
                            row.state = if approved { "approved".into() } else { "refused".into() };
                            model.set_row_data(index, row);
                        }
                    }
                }
            }
            ChatEvent::Error(message) => {
                let mut row = item("error");
                row.text = message.into();
                model.push(row);
            }
            ChatEvent::TurnEnd => ui.global::<Claude>().set_busy(false),
        }
    });
}

fn apply_result(id: &str, is_error: bool, text: &str, image: Option<slint::Image>) {
    let Some(model) = items() else { return };
    for index in 0..model.row_count() {
        if let Some(mut row) = model.row_data(index) {
            if row.kind == "tool" && row.id == id {
                row.state = if is_error { "error".into() } else { "done".into() };
                row.result = text.into();
                if let Some(image) = image.clone() {
                    row.image = image;
                }
                model.set_row_data(index, row);
            }
        }
    }
}

pub fn bind(ui: &AppWindow, ctx: &Ctx) {
    let claude = ui.global::<Claude>();
    let model = Rc::new(VecModel::<ChatItem>::default());
    ITEMS.with(|cell| *cell.borrow_mut() = Some(model.clone()));
    claude.set_items(ModelRc::from(model));
    claude.set_ready(ctx.app.chat().has_key());
    claude.set_auto(ctx.app.store.settings().chat.autonomy == "auto");

    {
        let ctx = ctx.clone();
        claude.on_send(move |text| {
            let text = text.trim().to_string();
            if text.is_empty() {
                return;
            }
            if let Some(model) = items() {
                let mut row = item("user");
                row.text = text.clone().into();
                model.push(row);
            }
            ctx.ui(|ui| ui.global::<Claude>().set_busy(true));
            ctx.app.chat().send(text);
        });
    }
    {
        let ctx = ctx.clone();
        claude.on_stop(move || ctx.app.chat().stop());
    }
    {
        let ctx = ctx.clone();
        claude.on_reset(move || {
            ctx.app.chat().reset();
            if let Some(model) = items() {
                model.set_vec(Vec::new());
            }
        });
    }
    {
        let ctx = ctx.clone();
        claude.on_respond(move |id, approved| ctx.app.chat().respond_approval(&id, approved));
    }
    {
        let ctx = ctx.clone();
        claude.on_set_auto(move |auto| {
            ctx.app.store.update_settings(|s| s.chat.autonomy = if auto { "auto".into() } else { "ask".into() });
            ctx.ui(move |ui| ui.global::<Claude>().set_auto(auto));
        });
    }
}
