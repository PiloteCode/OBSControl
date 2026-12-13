// Widgets personnalisés : de petites pages (HTML, CSS, JS) affichées dans OBS par une source navigateur.
// Chaque page reçoit les événements du bot en direct grâce à l'objet global OBSControl.
import type { CustomWidget } from './types.js';

/** Fourni à chaque widget avant son propre code. */
const WIDGET_SDK = `window.OBSControl=(function(){
const es=new EventSource('/overlay/events');
return{
on(type,cb){es.addEventListener(type,function(e){cb(JSON.parse(e.data))})},
esc(s){return String(s==null?'':s).replace(/[&<>"']/g,function(c){return{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]})}
}})();`;

const BASE_CSS = `*{box-sizing:border-box;margin:0}
html,body{background:transparent;overflow:hidden;height:100%;color:#fafafa;font-family:'Geist','Inter','Segoe UI Variable','Segoe UI',system-ui,sans-serif}`;

/** Empêche le contenu d'un champ de fermer prématurément sa balise. */
function guard(code: string, tag: 'script' | 'style'): string {
	return code.replace(new RegExp(`</${tag}`, 'gi'), `<\\/${tag}`);
}

export function renderWidgetPage(widget: Pick<CustomWidget, 'name' | 'html' | 'css' | 'js'>): string {
	const title = widget.name.replace(/[<>&"]/g, '');
	return `<!doctype html><html lang="fr"><head><meta charset="utf-8"><title>${title}</title><style>${BASE_CSS}
${guard(widget.css, 'style')}</style></head><body>${widget.html}<script>${WIDGET_SDK}</script><script>${guard(widget.js, 'script')}</script></body></html>`;
}

export interface WidgetTemplate {
	id: string;
	name: string;
	description: string;
	width: number;
	height: number;
	html: string;
	css: string;
	js: string;
}

export const WIDGET_TEMPLATES: WidgetTemplate[] = [
	{
		id: 'stars',
		name: 'Stars présentes',
		description: 'La liste des personnes de tes listes qui regardent en ce moment.',
		width: 420,
		height: 500,
		html: '<div id="list"></div>',
		css: `#list{display:flex;flex-direction:column;gap:8px;padding:12px}
.star{display:flex;align-items:center;gap:12px;padding:10px 14px;border-radius:10px;background:rgba(17,17,19,.9);border:1px solid rgba(255,255,255,.1);font-size:22px;font-weight:600}
.star img{width:40px;height:40px;border-radius:50%}
.star .dot{width:8px;height:8px;border-radius:50%;background:#ff7a2b;margin-left:auto}`,
		js: `const list=document.getElementById('list');
OBSControl.on('presence',function(data){
  list.innerHTML=data.present.map(function(p){
    const avatar=/^https:/.test(p.avatarUrl||'')?'<img src="'+OBSControl.esc(p.avatarUrl)+'" alt="" onerror="this.remove()">':'';
    return '<div class="star">'+avatar+'<span>'+OBSControl.esc(p.displayName)+'</span><i class="dot"></i></div>';
  }).join('');
});`,
	},
	{
		id: 'latest',
		name: 'Dernier événement',
		description: 'Affiche en continu le dernier follow, abonnement, raid ou arrivée.',
		width: 560,
		height: 110,
		html: '<div id="box"><small id="kind">Dernier événement</small><strong id="who">En attente</strong></div>',
		css: `#box{display:flex;flex-direction:column;gap:4px;padding:16px 20px;border-radius:10px;background:rgba(17,17,19,.9);border:1px solid rgba(255,255,255,.1)}
small{font:600 13px/1 'Geist Mono',Consolas,monospace;letter-spacing:.12em;text-transform:uppercase;color:#ff7a2b}
strong{font-size:30px;font-weight:700;letter-spacing:-.02em}`,
		js: `const LABELS={follow:'Dernier follow',subscribe:'Dernier abonné',resub:'Réabonnement',gift:'Abonnements offerts',cheer:'Bits',raid:'Dernier raid'};
OBSControl.on('alert',function(alert){
  document.getElementById('kind').textContent=alert.label||LABELS[alert.type]||'Événement';
  document.getElementById('who').textContent=alert.user;
});`,
	},
	{
		id: 'counter',
		name: 'Compteur de follows',
		description: 'Compte les follows reçus depuis le chargement de la scène.',
		width: 320,
		height: 110,
		html: '<div id="box"><strong id="n">0</strong><small>follows sur ce live</small></div>',
		css: `#box{display:flex;align-items:baseline;gap:12px;padding:16px 20px;border-radius:10px;background:rgba(17,17,19,.9);border:1px solid rgba(255,255,255,.1)}
strong{font-size:44px;font-weight:700;font-variant-numeric:tabular-nums}
small{font-size:16px;color:#a1a1aa}`,
		js: `let n=0;
OBSControl.on('alert',function(alert){
  if(alert.type==='follow')document.getElementById('n').textContent=++n;
});`,
	},
	{
		id: 'blank',
		name: 'Widget vide',
		description: 'Une base à compléter, ou à faire écrire par Claude.',
		width: 600,
		height: 200,
		html: '<div id="box">Mon widget</div>',
		css: `#box{padding:16px;font-size:28px;font-weight:600}`,
		js: `// Événements : 'alert', 'chat' et 'presence'. OBSControl.esc() protège le texte des spectateurs.
OBSControl.on('alert',function(alert){
  document.getElementById('box').textContent=alert.user;
});`,
	},
];
