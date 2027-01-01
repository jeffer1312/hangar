(()=>{"use strict";
const $=(s,r=document)=>r.querySelector(s),$$=(s,r=document)=>[...r.querySelectorAll(s)];
const read=id=>{const el=document.getElementById(id);try{return el?JSON.parse(el.textContent):null}catch(_){return null}};
const D=read("hangar-presentation")||{},S=Object.assign({scene:null,values:{},answers:{},ok:{},notes:{},order:{},out:{},more:{}},read("hangar-state")||{});
const pt=/^pt/i.test(navigator.language||""),T=(p,e)=>pt?p:e;
const still=matchMedia("(prefers-reduced-motion:reduce)").matches;
const esc=s=>String(s??"").replace(/[&<>"]/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
const list=v=>Array.isArray(v)?v:v==null?[]:[v];

/* Ponte: cada pedido leva a chave da apresentação; sem resposta do app no prazo, ele não a conhece. */
// O id parte do relógio: a resposta a um documento anterior nesta mesma tela não casa com pedido deste.
const waiting=new Map();let seq=Date.now()*1000;const doc=Math.random().toString(36).slice(2);
/* Vai ao servidor o que mudou nesta tela e ainda não foi confirmado: outro aparelho pode ter respondido o resto. */
const flat=v=>{const t=JSON.stringify(v);return t==="{}"?undefined:t};
const view=()=>{const m=new Map([['["scene"]',flat(S.scene)]]);for(const s of["values","answers","ok","notes","order","out","more"])for(const k in S[s]){const t=flat(S[s][k]);if(t!==undefined)m.set(JSON.stringify([s,k]),t)}return m};
let seen=view();const pending=new Map(),ever=new Set();
const stamp=id=>{const now=view();for(const k of new Set([...seen.keys(),...now.keys()]))if(seen.get(k)!==now.get(k)){pending.set(k,id);ever.add(k)}seen=now;S.turn={doc,n:id};
 S.touched=[...pending.keys()].map(k=>JSON.parse(k)).map(p=>p[0]==="more"&&!placed[p[1]]?.keys.some(k=>ever.has(k))?[...p,true]:p)};
const post=m=>{const s=JSON.stringify(m);if(window.hangarHost)window.hangarHost(s);else if(window.ReactNativeWebView)window.ReactNativeWebView.postMessage(s);else if(parent!==window)parent.postMessage(m,"*")};
const ask=(op,params={})=>new Promise((ok,no)=>{const id=++seq;if(params.state)stamp(id);const late=setTimeout(()=>{waiting.delete(id);no(new Error("no-host"))},1500);waiting.set(id,{ok:d=>{if(op==="state")for(const[k,n]of pending)if(n<=id)pending.delete(k);ok(d)},no,late});post({jsonrpc:"2.0",method:"ui/presentation",params:{key:D.key,id,op,...params}})});
// `ok` nulo: o pedido chegou e ainda anda.
window.__hangarReply=(id,ok,data)=>{reached(true);const w=waiting.get(id);if(!w)return;clearTimeout(w.late);if(ok===null)return;waiting.delete(id);ok?w.ok(data):w.no(new Error(String(data||"")))};
/* A escolha sai na hora, sem esperar a gravação anterior: a tela pode fechar em seguida, e `turn` diz ao servidor qual é a mais nova.
   Só o que vem em rajada, como a digitação, se junta. */
let saving=0,due=false,unsaved=()=>{};
/* `false`: ninguém atendeu a ponte. É o app anterior à apresentação, que a mostra dentro da conversa, ou o navegador. */
let host=null,hostChanged=()=>{};const reached=ok=>{if(host!==ok){host=ok;hostChanged()}};
const put=()=>{due=false;for(const k in placed)S.more[k]=placed[k].lines();return ask("state",{state:S}).catch(e=>{e.message==="no-host"?reached(false):unsaved()})};
const flush=()=>{if(due)put()};
const save=()=>{due=true;if(!saving){saving=setTimeout(()=>{saving=0;flush()},150);queueMicrotask(flush)}};
addEventListener("pagehide",flush);

const subs={};const emit=(n,v)=>list(subs[n]).forEach(f=>{try{f(v)}catch(e){console.error(e)}});
/* O que cada peça interativa responde. As chaves saem da posição, não do texto: ele muda com {{id}} e se repete. */
const ASKED={decisions:d=>list(d.items).map(x=>{const c=chosen(x).map(o=>o.label).join(", "),mine=S.values[x._k]!=null,free=S.values["f:"+x._k];return`${x.question} ${c||(free?"":T("(sem resposta)","(no answer)"))}${c&&!mine?T(" (sugestão mantida)"," (suggestion kept)"):""}${free?(c?" — ":"")+free:""}`}),
 checklist:d=>list(d.items).filter(c=>c.question).map(c=>{const a=S.values[c._k];return`${c.title}: ${c.question} ${a==null?T("(sem resposta)","(no answer)"):opt(list(c.options)[a]).label}`}),
 steps:d=>{const out=S.out[d._p]||{},l=ordered(d),later=l.filter(x=>out[x._k]);return[T("Ordem: ","Order: ")+l.filter(x=>!out[x._k]).map(x=>x.title).join(", "),...(later.length?[T("Para depois: ","Later: ")+later.map(x=>x.title).join(", ")]:[])]}};
const tag=(kind,d,p)=>ASKED[kind]?{...d,_p:p,items:list(d.items).map((x,n)=>{const o=typeof x==="string"?{title:x}:x;return{...o,_k:kind==="decisions"&&o.id!=null?"d:"+o.id:kind==="steps"?String(n):`${kind[0]}:${p}.${n}`}})}:d;
const scenes=list(D.scenes).map((s,i)=>tag(s.kind,s,s.id??i));
const name=(s,i)=>s.title||s.headline||T("Cena ","Scene ")+(i+1);
/* {{id}} no texto vira a opção escolhida na decisão de mesmo id, ou o valor de hangar.set. */
const picks=()=>{const out={};for(const s of scenes)if(s.kind==="decisions")for(const d of s.items)out[d.id??d.question]=chosen(d).map(o=>o.label).join(", ")||S.values["f:"+d._k]||"";return Object.assign(out,S.values)};
const fill=(v,p=picks())=>typeof v==="string"?v.replace(/\{\{\s*([^{}]+?)\s*\}\}/g,(a,k)=>k in p?String(p[k]):a):Array.isArray(v)?v.map(x=>fill(x,p)):v&&typeof v==="object"?Object.fromEntries(Object.entries(v).map(([k,x])=>[k,k==="html"||k==="js"||k==="css"?x:fill(x,p)])):v;
const opt=o=>typeof o==="string"?{label:o}:o;
const chosen=d=>{const ops=list(d.options).map(opt),mine=S.values[d._k];if(mine!=null)return list(mine).map(i=>ops[i]).filter(Boolean);/* Quem escreveu a própria resposta não ficou com a sugestão. */if(S.values["f:"+d._k])return[];const s=ops.filter(o=>o.suggested);return d.multiple?s:s.slice(0,1)};

/* Peça montada pelo agente com `hangar.decisions(...)` e afins: o que ela responde vai junto com as escolhas gravadas. */
const placed={},seats={};
/* Peças iguais à vista ao mesmo tempo ganham número, na ordem em que entram; a redesenhada volta ao lugar dela. */
const seat=(el,base)=>{const at=n=>n?`${base}#${n}`:base;let n=0;while(seats[at(n)]&&seats[at(n)]!==el)n++;if(!seats[at(n)])for(n=0;seats[at(n)]?.isConnected;)n++;seats[at(n)]=el;return at(n)};
/* A cena que a pessoa já deixou pode seguir rodando depois de um `await`: a peça dela não entra na resposta. */
const place=kind=>(el,data)=>{const own=el.closest("[data-scene]");if(own&&!own.isConnected)return;const d=tag(kind,data,data.id??seat(el,`${own?.dataset.scene??S.scene??""}:${kind}:${list(data.items).map(x=>x.question??x.title??x).join("|")}`));if(!el.closest(".hp"))el.classList.add("hp-in","hp-body");if(ASKED[kind]){placed[d._p]={lines:()=>ASKED[kind](fill(d)),keys:[["order",d._p],["out",d._p],...d.items.flatMap(x=>[["values",x._k],["values","f:"+x._k]])].map(k=>JSON.stringify(k))};S.more[d._p]=placed[d._p].lines()}KINDS[kind](el,d)};
const response=()=>{const out=[T("Resposta à apresentação","Reply to the presentation")+` "${D.title}"`,""],shown=scenes.map(s=>fill(s));
 for(const s of shown)if(ASKED[s.kind])out.push(...ASKED[s.kind](s));
 for(const k in placed)S.more[k]=placed[k].lines();
 for(const l of Object.values(S.more))out.push(...l);
 for(const[k,v]of Object.entries(S.answers))out.push(`${k}: ${v}`);
 const ok=shown.map((s,i)=>S.ok[i]?name(s,i):null).filter(Boolean);if(ok.length)out.push(T("Cenas aprovadas: ","Approved: ")+ok.join(", "));
 shown.forEach((s,i)=>S.notes[i]&&out.push(T("Comentário em ","Comment on ")+`"${name(s,i)}": ${S.notes[i]}`));
 /* Lista: na conversa, linhas soltas virariam um parágrafo só. */
 return out.map((l,i)=>i<2?l:"- "+l).join("\n")};
const ordered=s=>{const its=list(s.items),o=S.order[s._p];return o?o.map(k=>its.find(x=>x._k===k)).filter(Boolean).concat(its.filter(x=>!o.includes(x._k))):its};

const send=async text=>{const t=String(text??response());flush();/* Aceitar só as sugestões também é responder, e isso nenhuma escolha gravada mostra. */ask("keep",{state:S}).catch(()=>{});try{await ask("message",{text:t});emit("sent",t);return true}catch(e){if(e.message!=="no-host")throw e;reached(false);await navigator.clipboard.writeText(t);return false}};
const at=i=>typeof i==="number"?i:scenes.findIndex(s=>i!=null&&(s.id===i||s.title===i));
const hangar=window.hangar={data:D,get state(){return S},get(k,d){return k in S.values?S.values[k]:d},set(k,v){S.values[k]=v;save();emit("change",k)},
 answer(label,value){value==null?delete S.answers[label]:S.answers[label]=typeof value==="string"?value:JSON.stringify(value);save()},
 response,send,save:()=>ask("keep",{state:S}),on(n,f){(subs[n]??=[]).push(f)},go(i){if(D.scenes&&!D.draft)show(at(i))},next(){hangar.go(S.scene+1)},prev(){hangar.go(S.scene-1)},
 fill,map:place("map"),flow:place("flow"),checklist:place("checklist"),decisions:place("decisions"),steps:place("steps"),reducedMotion:still};
/* HTML do agente: `innerHTML` não roda script, então cada um é refeito na ordem. */
async function mount(el,html){el.innerHTML=html;for(const old of $$("script",el)){const s=document.createElement("script");for(const a of old.attributes)s.setAttribute(a.name,a.value);s.textContent=old.textContent;/* Criado por script, ele nasce assíncrono e correria fora de ordem. */s.async=old.hasAttribute("async");const wait=s.src&&!s.async?new Promise(r=>{s.onload=s.onerror=r}):null;old.replaceWith(s);if(wait)await wait}}

function map(el,data){let trail=[],sel=null,vb=[0,0,1,1],T0=vb;const W=218,H=92,GX=72,GY=40;
 el.innerHTML=`<div class="hp-split"><div class="hp-pit hp-map"><svg preserveAspectRatio="xMidYMid meet"></svg><div class="hp-crumb"></div><div class="hp-ctl"><button class="hp-b s" data-z=".8" aria-label="${T("Aproximar","Zoom in")}">+</button><button class="hp-b s" data-z="1.25" aria-label="${T("Afastar","Zoom out")}">−</button><button class="hp-b s" data-z="0">${T("Ajustar","Fit")}</button></div></div><aside class="hp-side" aria-live="polite"></aside></div>`;
 const svg=$("svg",el),level=()=>trail.length?trail[trail.length-1]:data;
 const place=g=>{const ns=list(g.nodes||g.children).map((n,i)=>({...(typeof n==="string"?{label:n}:n),i})).map(n=>({...n,id:n.id??n.label})),ls=list(g.links).map(l=>Array.isArray(l)?{from:l[0],to:l[1],label:l[2]}:l);
  // Sem `col`, a coluna sai das ligações; sem ligação, uma grade de três.
  const depth={};if(ls.length){for(let k=0;k<ns.length;k++)for(const l of ls){const d=(depth[l.from]??0)+1;if(d>(depth[l.to]??0)&&d<ns.length)depth[l.to]=d}}
  const cols={};ns.forEach((n,i)=>{const c=n.col??(ls.length?depth[n.id]??0:i%3);(cols[c]??=[]).push(n)});
  const keys=Object.keys(cols).map(Number).sort((a,b)=>a-b),tall=Math.max(...keys.map(k=>cols[k].length));
  keys.forEach((k,x)=>{const c=cols[k];if(c.every(n=>n.row!=null))c.sort((a,b)=>a.row-b.row);c.forEach((n,y)=>{n.x=x*(W+GX);n.y=(y+(tall-c.length)/2)*(H+GY)})});
  return{ns,ls,w:keys.length*(W+GX)-GX,h:tall*(H+GY)-GY}};
 const cut=(s,n)=>{s=String(s??"");return s.length>n?s.slice(0,n-1)+"…":s};
 const setv=v=>{vb=v;svg.setAttribute("viewBox",v.join(" "))};
 const glide=(to,ms)=>{const from=vb;if(still)return setv(to);const t0=performance.now(),f=t=>{const k=Math.min(1,(t-t0)/ms),q=1-(1-k)**3;setv(from.map((x,i)=>x+(to[i]-x)*q));if(k<1&&svg.isConnected)requestAnimationFrame(f)};requestAnimationFrame(f)};
 const draw=()=>{const g=place(level()),by=Object.fromEntries(g.ns.map(n=>[n.id,n]));T0=[-14,trail.length?-56:-14,g.w+28,g.h+(trail.length?112:70)];
  if(!by[sel])sel=(g.ns.find(n=>n.highlight)||g.ns[0]||{}).id;
  svg.innerHTML=g.ls.filter(l=>by[l.from]&&by[l.to]).map(l=>{const a=by[l.from],b=by[l.to],back=b.x<=a.x,x1=back&&b.x<a.x?a.x:a.x+W,x2=back&&b.x<a.x?b.x+W:back?b.x+W:b.x,y1=a.y+H/2,y2=b.y+H/2,m=back&&b.x===a.x?x1+40:(x1+x2)/2;return`<path class="hp-link ${sel===a.id||sel===b.id?"on":""}" d="M${x1} ${y1}C${m} ${y1} ${m} ${y2} ${x2} ${y2}"/>${l.label?`<text x="${(x1+x2)/2}" y="${(y1+y2)/2-7}" text-anchor="middle" fill="var(--muted-foreground)" font-size="14">${esc(l.label)}</text>`:""}`}).join("")
   +g.ns.map(n=>`<g class="hp-node ${n.highlight?"hi":""} ${sel===n.id?"sel":""}" data-n="${esc(n.id)}" tabindex="0" role="button" aria-label="${esc(n.label)}"><rect x="${n.x}" y="${n.y}" width="${W}" height="${H}" rx="14"/><text x="${n.x+16}" y="${n.y+(n.note?41:53)}">${esc(cut(n.label,21))}</text>${n.note?`<text class="b" x="${n.x+16}" y="${n.y+65}">${esc(cut(n.note,25))}</text>`:""}</g>`).join("");
  $(".hp-crumb",el).innerHTML=trail.length?`<button class="hp-b s">← ${T("Voltar","Back")}</button><span>${esc(level().label)}</span>`:"";
  const n=by[sel]||{};$(".hp-side",el).innerHTML=`<h4>${esc(n.label)}</h4>${n.text?`<p>${esc(n.text)}</p>`:""}${n.items?`<ul>${list(n.items).map(x=>typeof x==="string"?`<li>${esc(x)}</li>`:`<li>${esc(x.title)}${x.detail?`<code>${esc(x.detail)}</code>`:""}</li>`).join("")}</ul>`:""}${list(n.children).length?`<p style="margin-top:12px"><button class="hp-b p" data-in>${T("Abrir","Open")} ${esc(n.label)}</button></p>`:""}`;
  const into=()=>{trail.push(n);sel=null;draw();setv([T0[0]-T0[2]*.25,T0[1]-T0[3]*.25,T0[2]*1.5,T0[3]*1.5]);glide(T0,260)};
  const b=$("[data-in]",el);if(b)b.onclick=into;
  const up=$(".hp-crumb button",el);if(up)up.onclick=()=>{sel=trail.pop().id??null;draw();setv([T0[0]+T0[2]*.25,T0[1]+T0[3]*.25,T0[2]*.5,T0[3]*.5]);glide(T0,260)};
  $$(".hp-node",svg).forEach(node=>{const pick=()=>{if(sel===node.dataset.n&&list(by[sel]?.children).length)return into();sel=node.dataset.n;draw();$$(".hp-node",svg).find(x=>x.dataset.n===sel)?.focus()};node.onclick=()=>{if(!moved)pick()};node.onkeydown=e=>{if(e.key==="Enter"||e.key===" "){e.preventDefault();e.stopPropagation();moved=false;pick()}}})};
 $$("[data-z]",el).forEach(b=>b.onclick=()=>{const z=+b.dataset.z;glide(z?[vb[0]+vb[2]*(1-z)/2,vb[1]+vb[3]*(1-z)/2,vb[2]*z,vb[3]*z]:T0,180)});
 let from=null,moved=false;svg.onpointerdown=e=>{from=[e.clientX,e.clientY,vb];moved=false};svg.onpointermove=e=>{if(!from||!e.buttons)return;const dx=e.clientX-from[0],dy=e.clientY-from[1];if(Math.abs(dx)+Math.abs(dy)>5)moved=true;if(moved){const v=from[2],k=Math.max(v[2]/svg.clientWidth,v[3]/svg.clientHeight);setv([v[0]-dx*k,v[1]-dy*k,v[2],v[3]])}};svg.onpointerup=svg.onpointerleave=()=>{from=null};
 draw();setv(T0)}

function flow(el,data){const cases=list(data.cases||data);let c=0,i=0,playing=false,timer=0;
 el.innerHTML=`<div class="hp-tabs"></div><div class="hp-split"><div class="hp-pit"><svg preserveAspectRatio="xMidYMid meet"></svg></div><aside class="hp-side" aria-live="polite"></aside></div><div class="hp-play"><button class="hp-b" data-p></button><button class="hp-b s" data-a aria-label="${T("Passo anterior","Previous step")}">←</button><input type="range" min="0" step="1" aria-label="${T("Passo","Step")}"><button class="hp-b s" data-n aria-label="${T("Próximo passo","Next step")}">→</button><span class="hp-mono"></span></div>`;
 const svg=$("svg",el),X=k=>86+k*166,stop=()=>{playing=false;clearTimeout(timer)};
 const draw=move=>{const s=cases[c],L=list(s.lanes),P=list(s.steps),at=v=>typeof v==="number"?v:Math.max(0,L.indexOf(v)),n=P.length,gap=Math.max(44,Math.min(58,270/n)),tall=96+n*gap;
  svg.setAttribute("viewBox",`0 0 ${X(L.length-1)+86} ${tall}`);
  $(".hp-tabs",el).innerHTML=cases.length>1?cases.map((x,k)=>`<button class="hp-b ${k===c?"on":""}">${esc(x.name)}</button>`).join(""):"";$$(".hp-tabs button",el).forEach((b,k)=>b.onclick=()=>{c=k;i=0;stop();draw(1)});
  const now=P[i]||{},touch=[at(now.from),at(now.to)];
  svg.innerHTML=L.map((t,k)=>`<path d="M${X(k)} 58V${tall-14}" stroke="var(--border)" stroke-width="1.5"/><rect x="${X(k)-78}" y="14" width="156" height="42" rx="12" fill="${touch.includes(k)?"color-mix(in srgb,var(--accent) 20%,var(--card))":"var(--card)"}" stroke="${touch.includes(k)?"var(--accent)":"var(--border)"}" stroke-width="1.5"/><text x="${X(k)}" y="41" text-anchor="middle" fill="var(--foreground)" font-size="15.5" font-weight="600">${esc(String(t).slice(0,19))}</text>`).join("")
   +P.slice(0,i+1).map((p,k)=>{const y=100+k*gap,a=X(at(p.from)),b0=X(at(p.to)),self=a===b0,b=self?a+54:p.fail?(a+b0)/2:b0,d=b>a?-9:9,col=p.fail?"var(--danger)":k===i?"var(--accent)":"var(--muted-foreground)";return`<g opacity="${k===i?1:.6}"><path d="M${a} ${y}H${b}" stroke="${col}" stroke-width="2.2"/>${p.fail?`<path d="M${b-7} ${y-7}l14 14m0-14l-14 14" stroke="${col}" stroke-width="2.6"/>`:self?`<circle cx="${b}" cy="${y}" r="5" fill="${col}"/>`:`<path d="M${b+d} ${y-6}L${b} ${y}L${b+d} ${y+6}" fill="none" stroke="${col}" stroke-width="2.2"/>`}<text x="${self?a+8:(a+b0)/2}" y="${y-10}" text-anchor="${self?"start":"middle"}" fill="var(--foreground)" font-size="15" paint-order="stroke" stroke="var(--well)" stroke-width="5">${esc(p.label)}</text></g>`}).join("")+`<circle r="7" fill="var(--foreground)" opacity="0"/>`;
  $(".hp-side",el).innerHTML=`<h4>${esc(now.label)}</h4>${now.text?`<p>${esc(now.text)}</p>`:""}${now.code?`<pre>${esc(now.code)}</pre>`:""}`;
  const r=$("input",el);r.max=n-1;r.value=i;$(".hp-play .hp-mono",el).textContent=`${i+1}/${n}`;$("[data-p]",el).textContent=playing?T("Pausar","Pause"):i===n-1?T("Ver de novo","Replay"):T("Assistir","Play");$("[data-a]",el).disabled=!i;$("[data-n]",el).disabled=i===n-1;
  if(move&&!still){const dot=svg.lastElementChild,y=100+i*gap,a=X(touch[0]),b=now.fail?(a+X(touch[1]))/2:X(touch[1]),t0=performance.now(),f=t=>{const k=Math.min(1,(t-t0)/650),q=1-(1-k)**3;dot.setAttribute("cx",a+(b-a)*q);dot.setAttribute("cy",y);dot.setAttribute("opacity",k<1?1:0);if(k<1&&dot.isConnected)requestAnimationFrame(f)};requestAnimationFrame(f)}};
 const run=()=>{timer=setTimeout(()=>{if(!svg.isConnected)return stop();const n=list(cases[c].steps).length;if(i<n-1){i++;if(i===n-1)playing=false;draw(1);if(playing)run()}},1700)};
 $("[data-p]",el).onclick=()=>{if(playing){stop();return draw()}if(i===list(cases[c].steps).length-1)i=0;playing=true;draw(1);run()};
 $("[data-a]",el).onclick=()=>{stop();i--;draw(1)};$("[data-n]",el).onclick=()=>{stop();i++;draw(1)};$("input",el).oninput=e=>{stop();i=+e.target.value;draw(1)};if(cases.length)draw()}

function checklist(el,data){const its=list(data.items),cols=list(data.columns),W=Object.assign({ok:T("Coberto","Covered"),pending:T("Falta decidir","To decide"),no:T("Falta","Missing")},data.labels);let f="all",q="",sel=null;
 const st=c=>c.question?(S.values[c._k]!=null?"ok":"pending"):c.status||"ok";
 el.innerHTML=`<div class="hp-sum"></div><div class="hp-tiles"></div><div class="hp-tabs"><button class="hp-b" data-f="all">${T("Todos","All")}</button><button class="hp-b" data-f="open">${T("Em aberto","Open")}</button><input type="search" style="flex:1;min-width:150px" placeholder="${T("Buscar","Search")}" aria-label="${T("Buscar","Search")}"></div><div class="hp-scroll"></div>`;
 const draw=()=>{const open=its.filter(c=>st(c)!=="ok");
  $(".hp-sum",el).innerHTML=`<div><b>${its.length-open.length}/${its.length}</b><span class="hp-muted">${esc(W.ok)}</span></div>${open.length?`<div><b>${open.length}</b><span class="hp-muted">${T("Em aberto","Open")}</span></div>`:""}`;
  $(".hp-tiles",el).innerHTML=[...new Set(its.map(c=>c.group||""))].map(g=>`<div><small class="hp-muted">${esc(g)}</small><p>${its.map((c,i)=>(c.group||"")===g?`<button data-i="${i}" class="${st(c)} ${sel===i?"sel":""}" title="${esc(c.title)}" aria-label="${esc(c.title)}: ${esc(W[st(c)])}"></button>`:"").join("")}</p></div>`).join("");
  $$("[data-f]",el).forEach(b=>b.classList.toggle("on",b.dataset.f===f));
  const rows=its.map((c,i)=>[c,i]).filter(([c,i])=>(f==="all"||st(c)!=="ok"||i===sel)&&JSON.stringify([c.title,c.text,c.group,c.cells,c.question]).toLowerCase().includes(q));
  $(".hp-scroll",el).innerHTML=rows.length?`<table><thead><tr><th>${esc(data.item_label||"Item")}</th>${cols.map(c=>`<th>${esc(c)}</th>`).join("")}<th>${T("Situação","Status")}</th></tr></thead><tbody>${rows.map(([c,i])=>`<tr data-l="${i}" class="${sel===i?"sel":""}"><td><strong>${esc(c.title)}</strong>${c.text?`<br><span class="hp-muted">${esc(c.text)}</span>`:""}</td>${cols.map((_,k)=>`<td><code>${esc(list(c.cells)[k]||"—")}</code></td>`).join("")}<td class="st ${st(c)}">${esc(W[st(c)])}</td></tr>${c.question?`<tr><td colspan="${cols.length+2}"><div class="hp-ask">${esc(c.question)}<div>${list(c.options).map((o,k)=>`<button class="hp-b s ${S.values[c._k]===k?"on":""}" data-r="${i},${k}">${esc(opt(o).label)}</button>`).join("")}</div></div></td></tr>`:""}`).join("")}</tbody></table>`:`<p class="hp-muted">${T("Nada aqui.","Nothing here.")}</p>`;
  $$("[data-r]",el).forEach(b=>b.onclick=()=>{const[i,k]=b.dataset.r.split(",").map(Number),key=its[i]._k;S.values[key]===k?delete S.values[key]:S.values[key]=k;sel=i;save();draw();emit("change",key)});
  $$("[data-i]",el).forEach(b=>b.onclick=()=>{sel=+b.dataset.i;f="all";q=$("input",el).value="";draw();$(`[data-l="${sel}"]`,el).scrollIntoView({block:"center",behavior:still?"auto":"smooth"})})};
 $$("[data-f]",el).forEach(b=>b.onclick=()=>{f=b.dataset.f;sel=null;draw()});$("input",el).oninput=e=>{q=e.target.value.toLowerCase();draw()};draw()}

function decisions(el,data){const draw=()=>{el.innerHTML=`<div class="hp-dec">${list(data.items).map((d,n)=>{const ops=list(d.options).map(opt),on=chosen(d);return`<section><h4>${esc(d.question)}</h4>${d.text?`<p class="txt">${esc(d.text)}</p>`:""}<div class="hp-ops">${ops.map((o,k)=>`<button class="hp-op" data-k="${n},${k}" aria-pressed="${on.some(x=>x.label===o.label)}">${o.image?`<img src="${esc(o.image)}" alt="">`:""}<strong>${esc(o.label)}</strong>${o.text?`<small>${esc(o.text)}</small>`:""}${o.suggested?`<em>${T("Sugestão do agente","Agent's suggestion")}</em>`:""}</button>`).join("")}</div>${d.free?`<input type="text" data-free="${n}" style="width:100%;margin-top:8px" placeholder="${T("Outra resposta ou detalhe","Another answer or detail")}" value="${esc(S.values["f:"+d._k]||"")}">`:""}</section>`}).join("")}</div>`;
 $$("[data-k]",el).forEach(b=>b.onclick=()=>{const[n,k]=b.dataset.k.split(",").map(Number),d=data.items[n],key=d._k;if(d.multiple){const cur=S.values[key]??list(d.options).map((o,i)=>opt(o).suggested?i:-1).filter(i=>i>=0);S.values[key]=cur.includes(k)?cur.filter(x=>x!==k):[...cur,k].sort((a,b)=>a-b)}else S.values[key]=list(S.values[key]).includes(k)?[]:k;save();draw();emit("change",key);$(`[data-k="${n},${k}"]`,el)?.focus()});
 $$("[data-free]",el).forEach(x=>x.oninput=()=>{const d=data.items[+x.dataset.free];S.values["f:"+d._k]=x.value;save();const on=chosen(d).map(o=>o.label);$$(`[data-k^="${x.dataset.free},"]`,el).forEach((b,k)=>b.setAttribute("aria-pressed",on.includes(opt(d.options[k]).label)));emit("change",d._k)})};draw()}

function steps(el,data){const key=data._p,gone=S.out[key]??={};const draw=()=>{const its=ordered(data);let n=0;el.innerHTML=`<div class="hp-steps">${its.map((x,i)=>`<div class="hp-step ${gone[x._k]?"out":""}"><b>${gone[x._k]?"–":++n}</b><div><strong>${esc(x.title)}</strong>${x.text?`<small>${esc(x.text)}</small>`:""}</div><div class="ac"><button class="hp-b s" data-m="${i},-1" ${i?"":"disabled"} aria-label="${T("Subir","Up")}: ${esc(x.title)}">↑</button><button class="hp-b s" data-m="${i},1" ${i<its.length-1?"":"disabled"} aria-label="${T("Descer","Down")}: ${esc(x.title)}">↓</button><button class="hp-b s" data-x="${i}">${gone[x._k]?T("Incluir","Include"):T("Deixar para depois","Later")}</button></div></div>`).join("")}</div>`;
 $$("[data-m]",el).forEach(b=>b.onclick=()=>{const[i,d]=b.dataset.m.split(",").map(Number),o=its.map(x=>x._k),[x]=o.splice(i,1);o.splice(i+d,0,x);S.order[key]=o;save();draw();emit("change",key)});$$("[data-x]",el).forEach(b=>b.onclick=()=>{const t=its[b.dataset.x]._k;gone[t]?delete gone[t]:gone[t]=1;save();draw();emit("change",key)})};draw()}

const KINDS={map,flow,checklist,decisions,steps};
const failed=(el,i,e)=>{console.error(`cena ${i+1}: ${e&&e.message||e}`);const p=document.createElement("p");p.className="hp-err";p.textContent=T("Erro nesta cena: ","Error in this scene: ")+(e&&e.message||e);el.append(p)};
async function scene(host,i){const raw=scenes[i],s=fill(raw);host.innerHTML=`${s.headline||s.text||!raw.html?`<header>${s.headline!==""?`<h2>${esc(s.headline||name(s,i))}</h2>`:""}${s.text?`<p>${esc(s.text)}</p>`:""}</header>`:""}<div class="hp-body"></div>`;const body=$(".hp-body",host);body.dataset.scene=i;
 try{if(raw.css){const st=document.createElement("style");st.textContent=raw.css;body.append(st)}
  if(raw.html){const free=document.createElement("div");free.className="hp-free";body.append(free);await mount(free,fill(raw.html,Object.fromEntries(Object.entries(picks()).map(([k,v])=>[k,esc(v)]))))}
  if(s.kind&&KINDS[s.kind]){const el=document.createElement("div");el.className="hp-body";body.append(el);KINDS[s.kind](el,s)}
  if(raw.js)await new Function("el","hangar","scene",`"use strict";return(async()=>{${raw.js}\n})()`)(body,hangar,s)}catch(e){failed(body,i,e)}}
/* Apresentação toda escrita pelo agente: sem moldura, só a API, a cor, o estilo e o script gerais. */
const UNSAVED=T("As escolhas não foram gravadas","Your choices were not saved");
if(!D.scenes){let warned=null;unsaved=()=>{if(warned)return;warned=document.createElement("div");warned.setAttribute("role","alert");warned.textContent=UNSAVED;
  warned.style.cssText="position:fixed;left:12px;bottom:12px;z-index:2147483647;padding:8px 12px;border-radius:8px;background:#222;color:#fff;font:14px sans-serif";document.body.append(warned);setTimeout(()=>{warned.remove();warned=null},4000)};
 if(D.accent)document.documentElement.style.setProperty("--accent",D.accent);if(D.css){const st=document.createElement("style");st.textContent=D.css;document.head.append(st)}
 if(D.js)addEventListener("DOMContentLoaded",()=>new Function("hangar",D.js)(hangar));return}
const root=document.createElement("div");root.className="hp";if(D.accent)root.style.setProperty("--accent",D.accent);document.body.prepend(root);
if(D.css){const st=document.createElement("style");st.textContent=D.css;document.head.append(st)}
let running=Promise.resolve();
/* Rascunho: todas as cenas empilhadas, para o agente conferir num print só. */
if(D.draft){root.classList.add("all");running=(async()=>{for(let i=0;i<scenes.length;i++){const el=document.createElement("section");el.className="hp-scene";root.append(el);await scene(el,i)}})();if(D.js)running.then(()=>new Function("hangar",D.js)(hangar)).catch(e=>failed(root,-1,e));return}
root.innerHTML=`<div class="hp-main ${scenes.length<2&&D.reply===false?"solo":""}"><nav class="hp-rail" aria-label="${T("Cenas","Scenes")}"></nav><section class="hp-scene"></section></div><div data-note></div><div class="hp-foot"></div>`;
const solo=scenes.length<2&&D.reply===false,ends=D.reply!==false,total=scenes.length+(ends?1:0);
const rail=()=>{$(".hp-rail",root).innerHTML=[...scenes.map((s,i)=>name(fill(s),i)),...(ends?[T("Resposta","Reply")]:[])].map((n,i)=>`<button aria-current="${i===S.scene}"><i class="${S.notes[i]?"nt":S.ok[i]?"ok":""}"></i>${esc(n)}</button>`).join("")+(host===false?"":`<button class="hp-old">${T("Anteriores","Earlier ones")}</button>`);const tabs=$$(".hp-rail button:not(.hp-old)",root);tabs.forEach((b,i)=>b.onclick=()=>show(i));const old=$(".hp-rail .hp-old",root);if(old)old.onclick=kept;tabs[S.scene]?.scrollIntoView({block:"nearest",inline:"nearest"})};
let said="",failed_send=false;
const foot=()=>{const f=$(".hp-foot",root),i=S.scene,end=i>=scenes.length,open=!!$(".hp-note",root),s=scenes[i]||{};
 f.innerHTML=`<button class="hp-b" data-a ${i?"":"disabled"}>← ${T("Voltar","Back")}</button>${i<total-1?`<button class="hp-b p" data-n>${T("Avançar","Next")} →</button>`:""}<span class="hp-mono hp-muted">${i+1}/${total}</span><span class="sp"></span><span role="status">${esc(said)}</span>${solo&&host!==false?`<button class="hp-b" data-l>${T("Anteriores","Earlier ones")}</button>`:""}${end?`${failed_send?`<button class="hp-b" data-y>${T("Copiar resposta","Copy the reply")}</button>`:""}<button class="hp-b p" data-e>${esc(host===false?T("Copiar resposta","Copy the reply"):D.send_label||T("Enviar ao agente","Send to the agent"))}</button>`:ends&&s.approve!==false?`<button class="hp-b ${open||S.notes[i]?"on":""}" data-c>${S.notes[i]?T("Ver comentário","Comment"):T("Comentar","Comment")}</button><button class="hp-b ${S.ok[i]?"ok":""}" data-o>${S.ok[i]?T("Aprovada","Approved"):T("Aprovar","Approve")}</button>`:""}`;
 const on=(k,fn)=>{const b=$(`[data-${k}]`,f);if(b)b.onclick=fn};
 on("a",()=>show(i-1));on("n",()=>show(i+1));on("o",approve);on("c",comment);on("l",kept);
 const copied=()=>say(T("Copiada. Cole na conversa e envie.","Copied. Paste it in the chat and send it.")),stuck=()=>say(T("Não foi possível copiar. Selecione o texto acima.","Could not copy. Select the text above."));
 /* Direto no clique: depois de esperar a ponte, o navegador já não aceita a cópia. */
 const copy=()=>navigator.clipboard.writeText(response()).then(copied,stuck);on("y",copy);
 on("e",e=>{if(host===false)return copy();e.target.disabled=true;send().then(ok=>ok?tell(T("Enviada","Sent")):copied(),()=>{if(host===false)return stuck();failed_send=true;say(T("A resposta não foi enviada.","The reply was not sent."))})})};
/* Fica até a pessoa mudar de cena: é o que ela precisa fazer agora. */
const say=t=>{said=t;foot()};
const tell=t=>{said=t;foot();setTimeout(()=>{if(said===t){said="";foot()}},4000)};
unsaved=()=>tell(UNSAVED);
const approve=()=>{S.ok[S.scene]?delete S.ok[S.scene]:S.ok[S.scene]=1;save();rail();foot()};
const comment=()=>{const h=$("[data-note]",root);if(h.firstChild){h.innerHTML="";return foot()}const i=S.scene;h.innerHTML=`<div class="hp-note"><textarea aria-label="${T("Comentário","Comment")}" placeholder="${T("O que mudar aqui?","What should change here?")}"></textarea><button class="hp-b p">${T("Pronto","Done")}</button></div>`;const t=$("textarea",h);t.value=S.notes[i]||"";t.oninput=()=>{t.value.trim()?S.notes[i]=t.value.trim():delete S.notes[i];save()};$("button",h).onclick=()=>{h.innerHTML="";rail();foot()};foot();t.focus()};
/* Sem quem atenda, a apresentação vira página corrida: o app de antes a põe numa moldura baixa, com rolagem dentro de rolagem. */
hostChanged=()=>{const flat=host===false;root.classList.toggle("flat",flat);$(".hp-alone",root)?.remove();
 if(flat){const inApp=window.hangarHost||window.ReactNativeWebView,n=document.createElement("p");n.className="hp-alone";n.setAttribute("role","note");n.textContent=inApp?T("Atualize o app do Hangar para abrir em tela cheia e enviar a resposta por aqui. Neste, copie a resposta no fim e cole na conversa.","Update the Hangar app to open this full screen and send your reply from here. In this one, copy the reply at the end and paste it in the chat."):T("Fora do app a resposta não é enviada: copie no fim e cole na conversa.","Outside the app the reply is not sent: copy it at the end and paste it in the chat.");root.prepend(n)}
 rail();foot();if(S.scene>=scenes.length)show(S.scene)};
let shown=0;
async function show(i){if(!(i>=0&&i<total))return;const turn=++shown;S.scene=i;said="";failed_send=false;save();$("[data-note]",root).innerHTML="";rail();foot();const h=$(".hp-scene",root);h.scrollTop=0;
 if(i>=scenes.length)h.innerHTML=`<header><h2>${T("Sua resposta","Your reply")}</h2><p>${host===false?T("Copie e cole na conversa para o agente receber.","Copy it and paste it in the chat for the agent to receive it."):T("Confira e envie. Suas escolhas já ficam salvas.","Check it and send. Your choices are already saved.")}</p></header><div class="hp-body"><pre style="flex:1">${esc(response())}</pre></div>`;else await scene(h,i);if(turn===shown)emit("scene",i)}
async function kept(){if($(".hp-drawer",root))return $(".hp-drawer",root).remove();
 const d=document.createElement("div");d.className="hp-drawer";const draw=body=>{d.innerHTML=`<header><h3>${T("Apresentações anteriores","Earlier presentations")}</h3><button class="hp-b s" data-x>${T("Fechar","Close")}</button></header>${body}`;$("[data-x]",d).onclick=()=>d.remove()};
 const about=`<p class="hp-muted">${T("As que você respondeu ficam aqui, mesmo depois que a conversa acaba.","The ones you answered stay here, even after the chat is gone.")}</p>`;
 draw(`<p class="hp-muted" role="status">${T("Carregando…","Loading…")}</p>`);root.append(d);let its;
 try{its=await ask("kept")}catch(e){const old=e.message==="no-host";draw(`<p role="alert">${old?T("Atualize o app para ver as anteriores","Update the app to see the earlier ones"):T("Não foi possível ler as anteriores","Could not read the earlier ones")}</p>${old?"":`<button class="hp-b s" data-r>${T("Tentar de novo","Try again")}</button>`}`);const b=$("[data-r]",d);if(b)b.onclick=()=>{d.remove();kept()};return}
 draw(about+(its.length?its.map(k=>`<div class="hp-kept"><strong>${esc(k.title)}</strong><small class="hp-muted">${esc(k.session)}, ${new Date(k.created*1000).toLocaleString()}</small><div><button class="hp-b s" data-op="${esc(k.id)}">${T("Abrir","Open")}</button><button class="hp-b s" data-del="${esc(k.id)}">${T("Apagar","Delete")}</button></div></div>`).join(""):`<p class="hp-muted">${T("Nenhuma ainda.","None yet.")}</p>`));
 $$("[data-op]",d).forEach(b=>b.onclick=()=>{b.disabled=true;flush();ask("kept_open",{page:b.dataset.op}).catch(()=>{b.disabled=false;tell(T("Não foi possível abrir","Could not open"))})});$$("[data-del]",d).forEach(b=>b.onclick=()=>b.dataset.sure?(b.disabled=true,ask("kept_delete",{page:b.dataset.del}).then(()=>b.closest(".hp-kept").remove(),()=>{b.disabled=false;tell(T("Não foi possível apagar","Could not delete"))})):(b.dataset.sure=1,b.textContent=T("Apagar mesmo?","Really delete?")))}
addEventListener("keydown",e=>{if(e.defaultPrevented||e.ctrlKey||e.metaKey||e.altKey||/^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName)||e.target.isContentEditable)return;if(e.key==="ArrowRight"||e.key==="PageDown")show(S.scene+1);else if(e.key==="ArrowLeft"||e.key==="PageUp")show(S.scene-1)});
show([S.scene,at(D.start)].find(n=>Number.isInteger(n)&&n>=0&&n<total)??0).then(()=>{if(D.js)new Function("hangar",D.js)(hangar)}).catch(e=>failed($(".hp-scene",root),-1,e));
})();
