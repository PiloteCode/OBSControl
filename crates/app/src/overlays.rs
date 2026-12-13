// Pages d'overlay servies aux sources navigateur d'OBS. Elles reçoivent les événements par SSE.
// Aucun secret ici : ces pages sont accessibles sans jeton depuis la machine locale.
// Ce sont les seules pages web du projet : OBS affiche des sources navigateur, l'application, elle, est native.

pub const ALERTS_PAGE: &str = r###"<!doctype html><html lang="fr"><head><meta charset="utf-8"><title>Alertes</title><style>
*{box-sizing:border-box;margin:0}
html,body{background:transparent;overflow:hidden;height:100%;font-family:'Inter','Segoe UI Variable','Segoe UI',system-ui,sans-serif;color:#f3f4f5}

#stage{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;flex-direction:column}
.alert{display:flex;flex-direction:column;align-items:center;gap:12px;animation:in .45s cubic-bezier(.2,.9,.3,1.2) both}
.alert.out{animation:out .35s ease-in both}
.alert video,.alert .media{max-width:900px;max-height:420px;display:block}
.avatar{width:84px;height:84px;border-radius:50%;margin:0 auto 12px;display:block;border:2px solid #ff7a2b}
.card{min-width:520px;max-width:900px;padding:22px 34px;border-radius:18px;background:rgba(18,15,13,.92);border:1px solid rgba(255,122,43,.45);box-shadow:0 18px 60px rgba(0,0,0,.55);text-align:center}
.kind{font:600 15px/1 'JetBrains Mono','Cascadia Code',Consolas,monospace;letter-spacing:.14em;text-transform:uppercase;color:#ff7a2b;margin-bottom:10px}
.name{font-size:46px;font-weight:800;letter-spacing:-.02em;line-height:1.05}
.detail{font-size:20px;color:#b9b8b2;margin-top:8px}
.message{font-size:20px;margin-top:10px;color:#e8e6e1}
@keyframes in{from{opacity:0;transform:translateY(26px) scale(.96)}to{opacity:1;transform:none}}
@keyframes out{to{opacity:0;transform:translateY(-14px)}}
</style></head><body><div id="stage"></div><script>
function esc(s){return String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))}
const LABELS={follow:'Nouveau follow',subscribe:'Nouvel abonné',resub:'Réabonnement',gift:'Abonnements offerts',cheer:'Bits',raid:'Raid'};
const queue=[];let playing=false;const stage=document.getElementById('stage');
// Aperçu dans l'application : muet, pour ne pas doubler le son qui part déjà dans OBS.
const PREVIEW=new URLSearchParams(location.search).has('apercu');
function startSound(s){const audio=document.createElement('audio');audio.src='/overlay/media/'+encodeURIComponent(s.key);audio.volume=Math.min(1,Math.max(0,s.volume==null?1:s.volume));audio.muted=PREVIEW;document.body.appendChild(audio);const started=audio.play();if(started)started.catch(()=>{});return audio}
function stopSound(audio){if(audio.ended||audio.paused){audio.remove();return}let v=audio.volume;const step=v/16;const fade=setInterval(()=>{v-=step;if(v<=0){clearInterval(fade);audio.pause();audio.remove();return}audio.volume=v},50)}
function detail(a){if(a.type==='resub')return a.amount+' mois';if(a.type==='gift')return a.amount+' abonnements';if(a.type==='cheer')return a.amount+' bits';if(a.type==='raid')return a.amount+' spectateurs';return ''}
function play(){if(playing||!queue.length)return;playing=true;const a=queue.shift();const el=document.createElement('div');el.className='alert';
let media='';const base=(a.durationSec||(a.media&&a.media.durationSec)||6)*1000;const silent=PREVIEW||!!a.sound;
if(a.media&&a.media.mediaPath){const src='/overlay/media/'+encodeURIComponent(a.mediaKey||a.type);media=/\.(webm|mp4|mov)$/i.test(a.media.mediaPath)?'<video src="'+src+'" autoplay'+(silent?' muted':'')+' playsinline></video>':'<img class="media" src="'+src+'" alt="">'}
const d=detail(a);const avatar=/^https:/.test(a.avatarUrl||'')?'<img class="avatar" src="'+esc(a.avatarUrl)+'" alt="" onerror="this.remove()">':'';
el.innerHTML=media+'<div class="card">'+avatar+'<div class="kind">'+esc(a.label||LABELS[a.type]||'Alerte')+'</div><div class="name">'+esc(a.user)+'</div>'+(d?'<div class="detail">'+esc(d)+'</div>':'')+(a.message?'<div class="message">'+esc(a.message)+'</div>':'')+'</div>';
stage.appendChild(el);
const audio=a.sound&&a.sound.key?startSound(a.sound):null;const shownAt=Date.now();let timer=null;
function finish(){el.classList.add('out');if(audio)stopSound(audio);setTimeout(()=>{el.remove();playing=false;play()},380)}
function planFor(ms){clearTimeout(timer);timer=setTimeout(finish,Math.max(0,ms-(Date.now()-shownAt)))}
planFor(base);
// L'alerte reste affichée tant que la musique joue, jusqu'à la limite de la règle.
if(audio)audio.addEventListener('loadedmetadata',()=>{if(isFinite(audio.duration))planFor(Math.max(base,Math.min(audio.duration*1000,(a.sound.maxSec||30)*1000)))})}
const es=new EventSource('/overlay/events');es.addEventListener('alert',e=>{queue.push(JSON.parse(e.data));play()});
</script></body></html>"###;

pub const CHAT_PAGE: &str = r###"<!doctype html><html lang="fr"><head><meta charset="utf-8"><title>Chat</title><style>
*{box-sizing:border-box;margin:0}
html,body{background:transparent;overflow:hidden;height:100%;font-family:'Inter','Segoe UI Variable','Segoe UI',system-ui,sans-serif;color:#f3f4f5}

#list{position:absolute;left:0;right:0;bottom:0;padding:14px;display:flex;flex-direction:column;gap:8px}
.m{background:rgba(18,15,13,.82);border:1px solid rgba(255,255,255,.07);border-radius:12px;padding:9px 13px;font-size:20px;line-height:1.3;animation:in .25s ease-out both;overflow-wrap:anywhere}
.u{font-weight:700;margin-right:7px}
@keyframes in{from{opacity:0;transform:translateX(-14px)}to{opacity:1;transform:none}}
</style></head><body><div id="list"></div><script>
function esc(s){return String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))}
const MAX=12;const list=document.getElementById('list');
const es=new EventSource('/overlay/events');
es.addEventListener('chat',e=>{const m=JSON.parse(e.data);const el=document.createElement('div');el.className='m';
const color=/^#[0-9a-fA-F]{6}$/.test(m.color||'')?m.color:'#ff7a2b';
el.innerHTML='<span class="u" style="color:'+color+'">'+esc(m.displayName)+'</span>'+esc(m.text);
list.appendChild(el);while(list.children.length>MAX)list.firstChild.remove();
setTimeout(()=>el.remove(),60000)});
</script></body></html>"###;
