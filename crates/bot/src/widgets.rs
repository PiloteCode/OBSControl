// Widgets personnalisés : de petites pages (HTML, CSS, JS) affichées dans OBS par une source navigateur.
// Chaque page reçoit les événements du bot en direct grâce à l'objet global OBSControl.
use serde::{Deserialize, Serialize};

use crate::types::{CustomWidget, num};

/// Fourni à chaque widget avant son propre code.
const WIDGET_SDK: &str = r#"window.OBSControl=(function(){
const es=new EventSource('/overlay/events');
return{
on(type,cb){es.addEventListener(type,function(e){cb(JSON.parse(e.data))})},
esc(s){return String(s==null?'':s).replace(/[&<>"']/g,function(c){return{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]})}
}})();"#;

const BASE_CSS: &str = r#"*{box-sizing:border-box;margin:0}
html,body{background:transparent;overflow:hidden;height:100%;color:#fafafa;font-family:'Geist','Inter','Segoe UI Variable','Segoe UI',system-ui,sans-serif}"#;

/// Empêche le contenu d'un champ de fermer prématurément sa balise.
fn guard(code: &str, tag: &str) -> String {
    let closing = format!("</{tag}");
    let mut result = String::with_capacity(code.len());
    let mut last = 0;
    let mut at = 0;
    while at < code.len() {
        let end = at + closing.len();
        if code.get(at..end).is_some_and(|candidate| candidate.eq_ignore_ascii_case(&closing)) {
            result.push_str(&code[last..at]);
            result.push_str(&format!("<\\/{tag}"));
            last = end;
            at = end;
        } else {
            at += code[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    result.push_str(&code[last..]);
    result
}

pub fn render_widget_page(widget: &CustomWidget) -> String {
    let title: String = widget.name.chars().filter(|c| !matches!(c, '<' | '>' | '&' | '"')).collect();
    format!(
        "<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\"><title>{title}</title><style>{BASE_CSS}\n{}</style></head><body>{}<script>{WIDGET_SDK}</script><script>{}</script></body></html>",
        guard(&widget.css, "style"),
        widget.html,
        guard(&widget.js, "script"),
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetTemplate {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(serialize_with = "num")]
    pub width: f64,
    #[serde(serialize_with = "num")]
    pub height: f64,
    pub html: String,
    pub css: String,
    pub js: String,
}

fn template(id: &str, name: &str, description: &str, size: (f64, f64), html: &str, css: &str, js: &str) -> WidgetTemplate {
    WidgetTemplate {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        width: size.0,
        height: size.1,
        html: html.to_string(),
        css: css.to_string(),
        js: js.to_string(),
    }
}

/// Modèles prêts à l'emploi.
pub fn widget_templates() -> Vec<WidgetTemplate> {
    vec![
        template(
            "stars",
            "Stars présentes",
            "La liste des personnes de tes listes qui regardent en ce moment.",
            (420.0, 500.0),
            r#"<div id="list"></div>"#,
            r#"#list{display:flex;flex-direction:column;gap:8px;padding:12px}
.star{display:flex;align-items:center;gap:12px;padding:10px 14px;border-radius:10px;background:rgba(17,17,19,.9);border:1px solid rgba(255,255,255,.1);font-size:22px;font-weight:600}
.star img{width:40px;height:40px;border-radius:50%}
.star .dot{width:8px;height:8px;border-radius:50%;background:#ff7a2b;margin-left:auto}"#,
            r#"const list=document.getElementById('list');
OBSControl.on('presence',function(data){
  list.innerHTML=data.present.map(function(p){
    const avatar=/^https:/.test(p.avatarUrl||'')?'<img src="'+OBSControl.esc(p.avatarUrl)+'" alt="" onerror="this.remove()">':'';
    return '<div class="star">'+avatar+'<span>'+OBSControl.esc(p.displayName)+'</span><i class="dot"></i></div>';
  }).join('');
});"#,
        ),
        template(
            "latest",
            "Dernier événement",
            "Affiche en continu le dernier follow, abonnement, raid ou arrivée.",
            (560.0, 110.0),
            r#"<div id="box"><small id="kind">Dernier événement</small><strong id="who">En attente</strong></div>"#,
            r#"#box{display:flex;flex-direction:column;gap:4px;padding:16px 20px;border-radius:10px;background:rgba(17,17,19,.9);border:1px solid rgba(255,255,255,.1)}
small{font:600 13px/1 'Geist Mono',Consolas,monospace;letter-spacing:.12em;text-transform:uppercase;color:#ff7a2b}
strong{font-size:30px;font-weight:700;letter-spacing:-.02em}"#,
            r#"const LABELS={follow:'Dernier follow',subscribe:'Dernier abonné',resub:'Réabonnement',gift:'Abonnements offerts',cheer:'Bits',raid:'Dernier raid'};
OBSControl.on('alert',function(alert){
  document.getElementById('kind').textContent=alert.label||LABELS[alert.type]||'Événement';
  document.getElementById('who').textContent=alert.user;
});"#,
        ),
        template(
            "counter",
            "Compteur de follows",
            "Compte les follows reçus depuis le chargement de la scène.",
            (320.0, 110.0),
            r#"<div id="box"><strong id="n">0</strong><small>follows sur ce live</small></div>"#,
            r#"#box{display:flex;align-items:baseline;gap:12px;padding:16px 20px;border-radius:10px;background:rgba(17,17,19,.9);border:1px solid rgba(255,255,255,.1)}
strong{font-size:44px;font-weight:700;font-variant-numeric:tabular-nums}
small{font-size:16px;color:#a1a1aa}"#,
            r#"let n=0;
OBSControl.on('alert',function(alert){
  if(alert.type==='follow')document.getElementById('n').textContent=++n;
});"#,
        ),
        template(
            "blank",
            "Widget vide",
            "Une base à compléter, ou à faire écrire par Claude.",
            (600.0, 200.0),
            r#"<div id="box">Mon widget</div>"#,
            r#"#box{padding:16px;font-size:28px;font-weight:600}"#,
            r#"// Événements : 'alert', 'chat' et 'presence'. OBSControl.esc() protège le texte des spectateurs.
OBSControl.on('alert',function(alert){
  document.getElementById('box').textContent=alert.user;
});"#,
        ),
    ]
}
