//! Verbos do hangar-preview sobre CDP, portados de `shell/preview_ctl.cjs`. Um controlador por navegador: é ele quem
//! guarda refs, tema, layout e os registros de console e rede entre um comando e outro.
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet, VecDeque}, future::Future, time::Instant};

use futures::{future::{Either, select}, lock::Mutex};
use serde_json::{Value, json};

use super::preview_fmt::{Item, Layout, MASK, SNAPSHOT_MAX, capped, capped_with, change_lines, compact_ax, field_line, field_nodes, item_line, items, key_event, mask, mask_forms, parse_layout, query_fields};

pub trait Page {
    fn call(&self, method: &str, params: Value) -> impl Future<Output = Result<Value, String>>;
    fn sleep(&self, ms: u64) -> impl Future<Output = ()>;
    /// Tamanho e densidade em que o painel pôs a página por último; `None` onde a página já segue a janela (WebView2).
    fn panel_size(&self) -> Option<(u32, u32, f32)> { None }
    /// Layout pedido (`mobile`, `<l> <a>`) manda no tamanho: o painel para de aplicar o dele até voltar ao desktop.
    fn hold_size(&self, _held: bool) {}
    /// Trabalho pesado de CPU (decodificar e recodificar imagem) fora da thread de quem espera; sem executor, ali mesmo.
    fn background<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> impl Future<Output = T> { std::future::ready(work()) }
    /// O navegador saiu: o erro do CDP no meio do verbo é ele ter fechado, não a página ter recusado.
    fn closed(&self) -> bool { false }
}

/// `fut`, ou `None` quando a página não responde em `ms`.
pub async fn within<P: Page, T>(page: &P, ms: u64, fut: impl Future<Output = T>) -> Option<T> {
    match select(std::pin::pin!(fut), std::pin::pin!(page.sleep(ms))).await { Either::Left((v, _)) => Some(v), Either::Right(_) => None }
}

/// A exceção que o script lançou (`exceptionDetails` de `Runtime.evaluate`/`callFunctionOn`), como o DevTools a descreve.
pub fn exception(r: &Value) -> Option<String> {
    let details = &r["exceptionDetails"];
    details["exception"]["description"].as_str().or(details["text"].as_str()).map(str::to_owned)
}

/// O valor que o script devolveu (`returnByValue`), ou a exceção dele.
pub fn returned(r: &Value) -> Result<&Value, String> {
    if r.get("exceptionDetails").is_some() { return Err(exception(r).unwrap_or_else(|| "excecao na pagina".into())); }
    Ok(&r["result"]["value"])
}

/// Os bytes do PNG de um `Page.captureScreenshot`.
pub fn screenshot_bytes(r: &Value) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap_or("")).map_err(|e| e.to_string())
}

/// Até quando quem pediu espera: quanto resta, em ms, na hora em que o verbo pega a vez.
pub trait Deadline { fn left_ms(&self) -> u64; }

impl Deadline for Instant {
    fn left_ms(&self) -> u64 { self.saturating_duration_since(Instant::now()).as_millis() as u64 }
}

/// `Error`: o texto `erro: …` com o código fechado da causa, decidido onde o erro nasce (vai no cabeçalho do `/cmd`).
pub enum Reply { Text(String), Png(Vec<u8>), Error(&'static str, String) }

/// Agente do layout de desktop. O Chromium do Linux roda headless e se apresenta como "HeadlessChrome", que Google,
/// GitHub e afins recusam no login. Trocar só para "Chrome" puro cai na regra do BotGuard do Google que exige
/// `window.chrome.app` (ausente no `chrome-headless-shell`); acrescentar `Hangar/<versão>` após `Safari/…` e declarar
/// `Hangar` nos client hints identifica um navegador baseado em Chromium, sem fingir ser o Chrome oficial. Os outros
/// motores voltam ao próprio agente (`""`).
pub(crate) fn desktop_agent(version: &Value) -> Value {
    let agent = version["userAgent"].as_str().unwrap_or_default();
    if !agent.contains("HeadlessChrome") { return json!({"userAgent": ""}); }
    let full = version["product"].as_str().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    let major = full.split('.').next().unwrap_or_default();
    let app = env!("CARGO_PKG_VERSION");
    let app_major = app.split('.').next().unwrap_or("0");
    let brands = |v: &str, app_v: &str, filler: &str| json!([{"brand": "Not;A=Brand", "version": filler},
        {"brand": "Chromium", "version": v}, {"brand": "Hangar", "version": app_v}]);
    json!({
        "userAgent": format!("{} Hangar/{app}", agent.replace("HeadlessChrome", "Chrome")),
        "userAgentMetadata": {"brands": brands(major, app_major, "99"), "fullVersionList": brands(full, app, "99.0.0.0"), "fullVersion": full,
            "platform": "Linux", "platformVersion": "", "architecture": "x86", "bitness": "64", "model": "", "mobile": false},
    })
}

/// O que o agente está fazendo agora, para a faixa do painel. `target` é o nome do alvo na árvore da página ou a tecla.
pub struct Activity { pub verb: String, pub target: Option<String> }

pub const EVENTS: [&str; 14] = ["Runtime.consoleAPICalled", "Runtime.exceptionThrown", "Log.entryAdded", "Network.requestWillBeSent",
    "Network.responseReceived", "Network.loadingFinished", "Network.loadingFailed", "Page.frameNavigated", "Page.frameDetached", "Page.navigatedWithinDocument",
    "Page.javascriptDialogOpening", "Page.javascriptDialogClosed", "Page.downloadWillBegin", "Page.fileChooserOpened"];

const LOG_MAX: usize = 200;
const WAIT_MS: u64 = 15_000;
const WAIT_MAX_MS: u64 = 40_000;
const SHOT_MS: u64 = 15_000;
/// O `shot` traz para a frente a página escondida atrás de outra aba: só o Chromium do Linux tem abas na mesma janela.
const FRONT_FOR_SHOT: bool = cfg!(target_os = "linux");
const POLL_MS: u64 = 120;
/// Escondida, a página fica sem tamanho; um viewport fixo a mantém desenhando para o `shot`.
const HIDDEN_VIEWPORT: (u32, u32) = (1280, 800);
const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
/// Dois quadros: só o segundo garante que o que a ação mudou já está pintado. O timer cobre página escondida.
const FRAME: &str = "new Promise(r=>{requestAnimationFrame(()=>requestAnimationFrame(r));setTimeout(r,100)})";
/// '' = dá para digitar; senão, o que está com foco. Desce o shadow DOM: lá o foco do documento é só o invólucro.
const FOCUS: &str = "(()=>{let a=document.activeElement;while(a&&a.shadowRoot&&a.shadowRoot.activeElement)a=a.shadowRoot.activeElement;if(!a||a===document.body)return 'nada';const t=a.tagName.toLowerCase();const ok=a.isContentEditable||t==='textarea'||(t==='input'&&!/^(button|submit|reset|checkbox|radio|file|image|range|color)$/i.test(a.type||''));return ok?'':t+(a.type?'['+a.type+']':'')})()";
const PROBE_READ: &str = "(typeof window.__hangarSonda===\"undefined\"?2:window.__hangarSonda)";
/// Acha o alvo que não é `@eN`: `css=`/seletor ou texto visível. Devolve o nó, ou "nenhum", "varios:N:lista" ou o erro.
const FIND: &str = r#"/*__hangarTarget*/((q)=>{const vis=e=>{const r=e.getBoundingClientRect();if(r.width<=0||r.height<=0)return false;if(e.closest('[inert],[aria-hidden=true]'))return false;if(e.checkVisibility)return e.checkVisibility({checkOpacity:true,checkVisibilityCSS:true});const s=getComputedStyle(e);return s.visibility!=='hidden'&&s.display!=='none'&&s.opacity!=='0'};const own=e=>e.type==='password'?'':String(e.value??'');const norm=t=>String(t??'').replace(/\s+/g,' ').trim().toLowerCase();const show=t=>String(t??'').replace(/\s+/g,' ').trim();let css=null,txt=null;if(q.startsWith('css='))css=q.slice(4);else if(q.startsWith('text='))txt=q.slice(5);else if(/^[#.][A-Za-z_-]|^\[[A-Za-z_-]/.test(q))css=q;else txt=q;let found;if(css!==null){try{found=[...document.querySelectorAll(css)].filter(vis)}catch(e){return 'seletor css invalido: '+css+' (texto que parece seletor: use text=)'}}else{const n=norm(txt.replace(/^["'“]|["'”]$/g,''));const label=e=>norm(e.getAttribute('aria-label')||e.innerText||own(e)||e.placeholder||e.title||e.alt);const all=[...document.querySelectorAll('a,button,input,select,textarea,summary,label,option,[role],[onclick],[tabindex],[contenteditable]')].filter(vis);found=all.filter(e=>label(e)===n);if(!found.length)found=[...document.querySelectorAll('body *')].filter(e=>vis(e)&&norm(e.innerText)===n);if(!found.length)found=all.filter(e=>label(e).includes(n));found=found.filter(e=>!found.some(o=>o!==e&&e.contains(o)))}if(found.length===1)return found[0];if(!found.length)return 'nenhum';return 'varios:'+found.length+':'+found.slice(0,3).map(e=>e.tagName.toLowerCase()+' “'+show(e.innerText||e.getAttribute('aria-label')||e.placeholder||'').slice(0,40)+'”').join(', ')})"#;
/// Conta mudanças do DOM, a saída da página e, com `net`, fetch e XHR em voo a partir de agora. O `eval` não embrulha a
/// rede: o js dele leria o embrulho no lugar do `fetch` da página. `drop` desfaz, e só devolve
/// `fetch`/`send` que ainda forem os nossos: a página ou o agente podem tê-los trocado no meio.
const QUIET_ARM: &str = "((net)=>{const p=window.__hangarQuiet;if(p)p.drop();let s;s=window.__hangarQuiet={n:0,p:0,t:performance.now(),leaving:0};const bump=d=>{s.n++;s.p+=d;s.t=performance.now()};s.o=new MutationObserver(()=>bump(0));s.o.observe(document,{subtree:true,childList:true,attributes:true,characterData:true});const leave=()=>{s.leaving=1};addEventListener('beforeunload',leave,true);const f=window.fetch;const wf=net&&f&&function(...a){bump(1);return f.apply(this,a).finally(()=>bump(-1))};if(wf)window.fetch=wf;const P=XMLHttpRequest.prototype,x=P.send;const wx=net&&function(...a){bump(1);this.addEventListener('loadend',()=>bump(-1),{once:true});return x.apply(this,a)};if(wx)P.send=wx;s.drop=()=>{s.o.disconnect();removeEventListener('beforeunload',leave,true);if(wf&&window.fetch===wf)window.fetch=f;if(wx&&P.send===wx)P.send=x;if(window.__hangarQuiet===s)delete window.__hangarQuiet};return 1})";
/// Desfaz o que o `QUIET_ARM` pôs na página, quando a ação não chega ao `calm`.
const QUIET_DROP: &str = "(()=>{const s=window.__hangarQuiet;if(s)s.drop();return 1})()";
/// Texto da página com os iframes do mesmo site; os de outro site o navegador não deixa ler.
const TEXT_ALL: &str = "/*__hangarText*/(()=>{const out=[];let cross=0;const shown=e=>!e.checkVisibility||e.checkVisibility({checkOpacity:true,checkVisibilityCSS:true});const walk=d=>{if(!d.body||!shown(d.body))return;out.push(d.body.innerText);for(const f of d.querySelectorAll('iframe,frame')){if(!shown(f))continue;let c=null;try{c=f.contentDocument}catch(e){}if(c&&c.body)walk(c);else if(!c)cross++}};walk(document);return {t:out.join('\\n'),cross}})()";
/// Lista nativa do `<select>` aberta: ela consome a tecla e o documento não vê o keydown.
const OPEN_LIST: &str = "(()=>{const a=document.activeElement;try{return !!a&&a.tagName==='SELECT'&&a.matches(':open')}catch(e){return false}})()";
/// Há quanto tempo, em ms, o DOM do documento carregado está parado; -1 = ainda carregando. Arma o observador no
/// documento novo sozinho: a página pode navegar de novo no meio da espera.
const STILL: &str = "/*__hangarStill*/if(!window.__hangarQuiet)ARM(false);document.readyState==='complete'?Math.round(performance.now()-window.__hangarQuiet.t):-1";
/// Do lado da página, para o `form`: campos de arquivo (costumam ficar escondidos atrás de um botão), iframes e se o
/// recorte pedido existe.
const FORM_PAGE: &str = "/*__hangarForm*/((q)=>{let found=true;if(q){try{found=!!document.querySelector(q)}catch(e){return {error:'seletor css invalido: '+q}}}return {found,files:document.querySelectorAll('input[type=file]').length,frames:document.querySelectorAll('iframe,frame').length}})";
/// O campo guarda senha, cartão ou código de uso único. Vale para todo leitor que devolve valor de campo.
const SECRET_FIELD: &str = r"e=>e.type==='password'||/(^|\s)(cc-|one-time-code|current-password|new-password)/.test(String(e.getAttribute('autocomplete')||'').toLowerCase())";
/// O que o elemento de um campo diz de si; `null` = não é campo, ou está fora do recorte. O valor de senha, cartão e
/// código de uso único nunca sai da página: só se há algo nele.
const FIELD: &str = r#"function(role,scope){const host=n=>{const r=n.getRootNode&&n.getRootNode();return r&&r.host};const near=(e,s)=>{for(let n=e;n;n=host(n)){const c=n.closest(s);if(c)return c}return null};const text=(t,n)=>{t=String(t??'').replace(/\s+/g,' ').trim();return t.length>n?t.slice(0,n)+'…':t};const tag=this.tagName;const h=host(this);if(h&&/^(INPUT|TEXTAREA|SELECT)$/.test(h.tagName))return null;if(scope&&!near(this,scope))return null;const input=tag==='INPUT',select=tag==='SELECT',native=input||select||tag==='TEXTAREA';const type=input?this.type:select?(this.multiple?'select-multiple':'select'):tag==='TEXTAREA'?'textarea':this.isContentEditable?'editor':'';if(role==='button'&&type!=='file')return null;if(role==='listbox'&&!select&&!this.hasAttribute('tabindex'))return null;const o={type,secret:(SECRET_FIELD)(this),required:!!this.required||this.getAttribute('aria-required')==='true',disabled:!!this.disabled||this.getAttribute('aria-disabled')==='true',readonly:!!this.readOnly||this.getAttribute('aria-readonly')==='true'};const aria=this.getAttribute('aria-invalid');if(native&&this.willValidate&&!this.validity.valid)o.invalid=text(this.validationMessage,120)||'true';else if(aria&&aria!=='false'){const by=this.getAttribute('aria-errormessage')||this.getAttribute('aria-describedby')||'';o.invalid=text(by.split(/\s+/).filter(Boolean).map(i=>{const e=this.getRootNode().getElementById&&this.getRootNode().getElementById(i);return e?e.innerText:''}).join(' '),120)||'true'}const tick=/^(checkbox|radio|switch)$/.test(role);if(tick){const c=this.getAttribute('aria-checked');o.checked=input?this.checked:c==='true'}else{const v=select?[...this.selectedOptions].map(e=>text(e.text,80)).join(', '):type==='file'?[...this.files].map(f=>f.name).join(', '):native?this.value:this.isContentEditable||role==='combobox'?this.innerText:this.getAttribute('aria-valuetext')||this.getAttribute('aria-valuenow')||'';o.filled=!!v;if(!o.secret)o.value=text(v,200)}const g=near(this,'fieldset,[role=radiogroup],[role=group]');if(g){const l=g.tagName==='FIELDSET'?g.querySelector('legend'):null;const by=g.getAttribute('aria-labelledby');const e=by&&g.getRootNode().getElementById&&g.getRootNode().getElementById(by.split(/\s+/)[0]);o.group=text(l?l.innerText:g.getAttribute('aria-label')||(e?e.innerText:''),80)}if(select&&!o.secret){const all=[...this.options];o.options=all.slice(0,15).map(e=>text(e.text,60));o.more=Math.max(0,all.length-15)}return o}"#;
/// `query`: cada linha volta como JSON já montado, para as colunas saírem na ordem da página. A grade segue `rowspan` e
/// `colspan`: contar células daria o valor de uma coluna com o nome de outra.
const QUERY: &str = r#"/*__hangarQuery*/((q,fields,limit,held=[])=>{const text=t=>{t=String(t??'').replace(/\s+/g,' ').trim();return t.length>300?t.slice(0,300)+'…':t};const vis=e=>{if(e.closest('[inert],[aria-hidden=true]'))return false;return e.checkVisibility?e.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}):e.getClientRects().length>0};const secret=e=>{e=e.tagName==='OPTION'&&e.closest('select')||e;return held.includes(e)||(SECRET_FIELD)(e)};const control=e=>/^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName);const own=e=>{if(!control(e))return '';if(e.type==='checkbox'||e.type==='radio')return e.checked?'[x]':'[ ]';if(secret(e))return e.value?'••••':'';return e.tagName==='SELECT'?[...e.selectedOptions].map(o=>o.text).join(', '):e.value};const read=e=>{if(control(e))return text(own(e));if(secret(e))return '••••';const t=text(e.innerText);if(t)return t;const c=e.querySelector('input:not([type=hidden]),textarea,select');if(c)return text(own(c));const i=e.querySelector('[aria-label],img[alt],[title]');return text(e.getAttribute('aria-label')||(i&&(i.getAttribute('aria-label')||i.getAttribute('alt')||i.getAttribute('title'))))};const attr=(e,a)=>{const k=a.toLowerCase();if(k==='value')return control(e)?text(own(e)):secret(e)?'••••':text(e.getAttribute(a));if(secret(e)&&!/^(id|name|type|class|role|title|placeholder|autocomplete|required|disabled|readonly|aria-(label|labelledby|describedby|invalid|required|disabled))$/.test(k))return e.hasAttribute(a)?'••••':null;if((k==='href'||k==='src')&&typeof e[k]==='string')return e[k]||null;const v=e.getAttribute(a);return v===null?null:text(v)};let found;try{found=[...document.querySelectorAll(q)];for(const f of fields)if(f.selector)document.createDocumentFragment().querySelector(f.selector)}catch(e){return {error:'seletor css invalido: '+text(e.message)}}const matched=found.length;const TABLE='table,[role=table],[role=grid],[role=treegrid]',LIST='ul,ol,[role=list],[role=listbox]',ROW='tr,[role=row]',CELL='td,th,[role=cell],[role=gridcell],[role=columnheader],[role=rowheader]';const mine=(box,sel,kind)=>[...box.querySelectorAll(sel)].filter(e=>e.parentElement.closest(kind)===box);let rows=found.flatMap(e=>e.matches(TABLE)?mine(e,ROW,TABLE):e.matches(LIST)?mine(e,'li,[role=listitem],[role=option]',LIST):[e]);const cells=r=>[...r.querySelectorAll(CELL)].filter(c=>c.parentElement.closest(ROW)===r);const isHead=r=>{const c=cells(r);return !!r.closest('thead')||(c.length>0&&c.every(x=>x.tagName==='TH'?x.scope!=='row':x.getAttribute('role')==='columnheader'))};const grids=new Map();const grid=t=>{if(grids.has(t))return grids.get(t);const g={names:[],rows:new Map()};grids.set(t,g);let over=[],body=false,group=null;for(const r of mine(t,ROW,TABLE)){if(r.parentElement!==group){over=[];group=r.parentElement}const line=[],next=[];let c=0;const held=()=>{const o=over[c];if(!o)return false;line.push([c,o.cell]);if(o.n>1)next[c]={n:o.n-1,cell:o.cell};return true};for(const cell of cells(r)){while(held())c++;const w=Math.min(30,Math.max(1,cell.colSpan||1)),h=cell.rowSpan===0?1e4:cell.rowSpan||1;for(let i=0;i<w;i++,c++){line.push([c,cell]);if(h>1)next[c]={n:h-1,cell}}}for(;c<over.length;c++)held();over=next;if(!isHead(r))body=true;else if(!body)for(const [i,cell] of line)g.names[i]=text(cell.innerText||cell.getAttribute('aria-label'))||g.names[i]||'';g.rows.set(r,line)}return g};rows=rows.filter(r=>!(r.matches(ROW)&&isHead(r)));const shown=rows.filter(vis);let cut=0;const out=shown.slice(0,limit).map(r=>{const o={};if(fields.length){for(const f of fields){const e=f.selector?r.querySelector(f.selector):r;o[f.name]=e?(f.attribute?attr(e,f.attribute):read(e)):null}return JSON.stringify(o)}const link=r.matches('a[href]')?r:r.querySelector('a[href]');if(r.matches(ROW)){const t=r.closest(TABLE),g=t&&grid(t),names=g?g.names:[],seen=new Set(),line=g?g.rows.get(r):cells(r).map((c,i)=>[i,c]);line.slice(0,30).forEach(([i,c])=>{if(seen.has(c))return;seen.add(c);let k=names[i]||'col'+(i+1);for(let n=2;k in o;n++)k=(names[i]||'col'+(i+1))+' '+n;o[k]=read(c)});cut=Math.max(cut,new Set(line.slice(30).map(p=>p[1]).filter(c=>!seen.has(c))).size)}else o.text=read(r);if(link&&!('href' in o))o.href=link.href;return JSON.stringify(o)});return {rows:out,cut,shown:shown.length,hidden:rows.length-shown.length,matched,frames:document.querySelectorAll('iframe,frame').length}})"#;
/// Verbos que mudam a página: pausado, só estes são recusados; ler continua livre.
const ACTING: [&str; 14] = ["click", "fill", "fill-secret", "type", "press", "hover", "eval", "layout", "tema", "goto", "back", "reload", "dialog", "upload"];
/// Com diálogo aberto a página não roda script: só estes respondem sem ele.
const WITH_DIALOG: [&str; 3] = ["url", "estado", "console"];
pub const PAUSED: &str = "erro: o usuario pausou o navegador; espere ele clicar em Retomar no painel e tente de novo";
/// No modo "Escolher elemento" o Chromium toma o clique para a escolha: o do agente viraria um elemento na mensagem
/// da pessoa. A pessoa está no controle, como na pausa.
pub const PICKING: &str = "erro: o usuário está escolhendo um elemento no painel do navegador; espere ele terminar (ou cancelar com Esc) e tente de novo";
/// Espera da primeira ação depois de a faixa do agente ter sumido: ela volta e encolhe a página, e o alvo tem de ser
/// medido depois disso. Com a faixa já na tela, nenhuma espera.
const SETTLE_MS: u64 = 150;
/// Teto da espera da página assentar depois de uma ação.
const QUIET_MAX_MS: u64 = 3_000;
/// DOM mudando sem rede (relógio, animação): até aqui, não até o teto.
const QUIET_DOM_MS: u64 = 1_500;
/// Navegação causada por uma ação, nunca além do que resta do teto do verbo (`left`).
const NAV_IN_ACTION_MS: u64 = 11_000;
/// Teto da espera da página se montar depois da carga: página de JS termina a carga ainda no "Carregando…".
const READY_MS: u64 = 10_000;
/// Rede e DOM parados por este tempo = pronta.
const STILL_MS: u64 = 500;
/// Rede parada por este tempo com o DOM ainda mudando (relógio, carrossel) = pronta.
const STILL_NET_MS: u64 = 1_500;
/// Requisição em voo há mais que isto não segura a espera: é consulta longa, que só responde quando algo acontece.
const LONG_POLL_MS: u64 = 5_000;
/// O mesmo no `wait --idle`, para a requisição que sai durante a espera: a consulta lenta de verdade ainda segura.
const IDLE_LONG_MS: u64 = 14_000;
/// Teto de cada leitura da árvore para a diferença: página enorme responde sem ela.
const ITEMS_MS: u64 = 1_500;
/// O que se guarda do teto do verbo para a resposta sair antes dele.
const REPLY_MS: u64 = 500;
/// `fill` e `type`: a página costuma segurar a lista de sugestões até a pessoa parar de digitar.
const SUGGEST_MS: u64 = 450;
const READ_GROUP: &str = "hangar-read";
const FIELDS_MAX: usize = 200;
const QUERY_ROWS: u64 = 50;
const QUERY_ROWS_MAX: u64 = 500;
const LEAVE_MS: u64 = 3_000;
/// Teto de um verbo cuja página não responde: sem ele uma chamada CDP presa segurava a vez para sempre, e todo verbo
/// seguinte esgotava o prazo com a página viva.
const VERB_MS: u64 = 20_000;
/// Folga abaixo do prazo de quem espera, para o erro do teto ainda chegar antes de ele desistir.
const VERB_MARGIN_MS: u64 = 2_000;
/// O efeito que o verbo cortado depois de mandar texto ou tecla pode ter deixado na página.
const TEXT_SENT: &str = "o texto pode ter sido aplicado";
const KEY_SENT: &str = "a tecla pode ter sido aplicada";
const FILES_SENT: &str = "os arquivos podem ter sido entregues à página";
/// Quanto o `upload` espera o seletor que o clique no alvo deveria abrir.
const CHOOSER_MS: u64 = 5_000;

/// Seletor de arquivo que a página abriu (`Page.fileChooserOpened`): o `input` que recebe os arquivos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chooser { node: i64, multiple: bool }

/// Caminho, não alvo: absoluto, na pasta do usuário ou com letra de unidade.
fn looks_like_path(arg: &str) -> bool {
    let b = arg.as_bytes();
    arg.starts_with(['/', '~']) || arg.starts_with("\\\\") || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
}

/// `upload [alvo] <caminho...>`: sem alvo (o primeiro já é caminho), vale o seletor que a página acabou de abrir.
pub fn upload_args(args: &[String]) -> Result<(Option<String>, Vec<String>), String> {
    const USE: &str = "upload precisa de arquivo: upload <alvo> <caminho...> (alvo = o campo de arquivo ou o botão que abre o seletor)";
    let Some(first) = args.first().filter(|a| !a.is_empty()) else { return Err(USE.into()) };
    // Um argumento só é arquivo (o seletor aberto), salvo quando é alvo inequívoco: a regra do hangar-preview.
    let target_only = is_ref(first) || first.starts_with("css=");
    if looks_like_path(first) || (args.len() == 1 && !target_only) { return Ok((None, args.to_vec())); }
    let files = args[1..].to_vec();
    if files.is_empty() { return Err(USE.into()); }
    Ok((Some(first.clone()), files))
}

/// Entrada do `Log` que veio de uma extensão do perfil.
fn from_extension(entry: &Value) -> bool { entry["url"].as_str().is_some_and(|u| u.starts_with("chrome-extension:")) }

fn file_name(path: &str) -> &str { path.rsplit(['/', '\\']).next().unwrap_or(path) }


struct State {
    refs: HashMap<String, i64>,
    /// Maior número já dado a uma ref. A diferença e o `form` numeram daqui para a frente: ref que o agente já conhece
    /// nunca passa a apontar para outro item, nem depois de navegar.
    last_ref: u64,
    console: VecDeque<String>,
    network: VecDeque<String>,
    /// Requisições sem resposta, por id: quando saíram e de qual quadro. Redirecionamento repete o id e não conta duas vezes.
    inflight: HashMap<String, (Instant, String)>,
    /// Método e endereço por id, até a requisição terminar: a falha (`loadingFailed`) não traz o endereço.
    requests: HashMap<String, (String, String)>,
    /// Diálogo aberto agora (tipo e texto), lido quando ele fecha.
    dialog: Option<(String, String)>,
    last_network: Instant,
    /// Endereços (sem a consulta) que a página tenta em laço sem servidor do outro lado: não contam para o `--idle`.
    noise: HashSet<String>,
    theme: &'static str,
    layout: Layout,
    hidden: bool,
    /// Escala da janela onde o painel está; `None` onde o motor já desenha na escala certa (WebView2).
    scale: Option<f32>,
    navigated: bool,
    /// Conta navegações do quadro principal (documento novo ou só o endereço): `goto`/`back`/`reload` esperam mudar.
    navs: u64,
    enabled: HashSet<&'static str>,
    /// Campos (`backendNodeId`) com senha do cofre: o snapshot não mostra o valor deles. Somem na navegação.
    marked: HashSet<i64>,
    /// Campos que a árvore já mostrou como senha: seguem escondidos quando a página troca `password` por `text`.
    guarded: HashSet<i64>,
    /// Senhas já preenchidas, trocadas por `••••` em toda resposta enquanto o navegador viver (a página seguinte
    /// pode ecoá-las numa URL ou no console).
    secrets: Vec<Secret>,
    /// Seletor de arquivo aberto pela página e ainda sem arquivos; some na navegação.
    chooser: Option<Chooser>,
    /// Requisições de extensão do perfil, puladas no registro: a falha delas chega sem endereço.
    extension_requests: HashSet<String>,
}

/// Senha do cofre na memória do controlador, com as formas que a resposta troca por `••••` (preenchidas ao guardá-la):
/// tudo zerado ao sair. Sem `Debug` de propósito.
pub struct Secret { value: String, forms: Vec<String>, host: Option<String> }

impl Secret {
    pub fn new(value: String) -> Self { Self { value, forms: Vec::new(), host: None } }
    /// Valor que só entra em página de `host`: o pedido veio pelo canal anfitrião, e a página pode ter navegado depois
    /// que o servidor de lá leu o domínio dela.
    pub fn for_host(mut self, host: String) -> Self { self.host = Some(normal_host(&host)); self }
    pub fn as_str(&self) -> &str { &self.value }
}

/// O host da página como o servidor o compara (`vault::exec::host_of`): minúsculas, sem usuário, porta nem ponto
/// final. Só http(s) tem domínio.
fn page_host(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host.strip_prefix('[') { Some(v6) => v6.split(']').next()?, None => host.split(':').next()? };
    let host = normal_host(host);
    (!host.is_empty()).then_some(host)
}

/// O host aprovado chega pelo canal de outra máquina: comparado na mesma forma do da página.
fn normal_host(host: &str) -> String { host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase() }

impl Drop for Secret {
    fn drop(&mut self) {
        for text in std::iter::once(&mut self.value).chain(self.forms.iter_mut()) {
            // SAFETY: zero é UTF-8 válido; a escrita volátil não é cortada pelo compilador.
            for byte in unsafe { text.as_bytes_mut() } { unsafe { std::ptr::write_volatile(byte, 0) } }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// O alvo é o elemento com foco na raiz dele (documento, shadow root ou iframe) e, se for, se é campo de senha.
const TARGET_FOCUS: &str = "function(){const r=this.getRootNode&&this.getRootNode();if(!r||r.activeElement!==this)return 'fora';return this.tagName==='INPUT'&&this.type==='password'?'senha':'campo'}";
/// Confere e digita numa só tarefa do documento do campo: entre duas chamadas CDP a página pode navegar, e o
/// `Input.insertText` digitaria no que tivesse foco no documento novo. Argumentos: valor, host aprovado (ou `null`,
/// já em minúsculas e sem ponto final) e se o campo é de senha. O host sai só de `location` e `===`, que a página
/// não consegue trocar. Sem `select()` que cubra o campo todo, apaga pelo setter nativo (input) ou seleciona o
/// conteúdo (contenteditable); sem apagar, não digita. Depois relê o campo: input controlado, `maxlength` ou
/// `beforeinput` podem ter deixado outro valor, e aí a resposta não pode ser `ok`.
const FILL_SECRET: &str = "function(v,h,p){if(h!==null){let n=location.hostname.toLowerCase();while(n.endsWith('.'))n=n.slice(0,-1);const o=location.protocol;if((o!=='http:'&&o!=='https:')||(n!==h&&n!=='['+h+']'))return 'dominio:'+n}const r=this.getRootNode&&this.getRootNode();if(!r||r.activeElement!==this)return 'fora';if(p&&!(this.tagName==='INPUT'&&this.type==='password'))return 'campo';const d=this.ownerDocument,t=this.tagName==='INPUT'||this.tagName==='TEXTAREA';let c=false;if(t){try{if(typeof this.select==='function'){this.select();c=this.selectionStart===0&&this.selectionEnd===this.value.length}}catch(e){}if(!c)try{Object.getOwnPropertyDescriptor((this.tagName==='INPUT'?HTMLInputElement:HTMLTextAreaElement).prototype,'value').set.call(this,'');c=this.value===''}catch(e){}}else if(this.isContentEditable){try{const s=d.getSelection(),g=d.createRange();g.selectNodeContents(this);s.removeAllRanges();s.addRange(g);c=s.rangeCount===1}catch(e){}}if(!c)return 'naoapagou';let k=false;try{k=d.execCommand('insertText',false,v)}catch(e){return 'diferente'}if(!k)return 'recusado';return (t?this.value:this.textContent)===v?'ok':'diferente'}";

pub struct Controller<P: Page> {
    page: P,
    state: RefCell<State>,
    /// Um verbo por vez: dois clientes (agente e tool MCP) não intercalam eventos.
    turn: Mutex<()>,
    /// A espera do `arm_quiet` ficou na página (diálogo ou teto cortaram o verbo): o próximo verbo a desfaz.
    watching: Cell<bool>,
    /// Último `hidden` pedido: quem pega o `turn` aplica este, não o seu, porque a fila do `turn` não garante ordem.
    wanted_hidden: Cell<bool>,
    paused: Cell<bool>,
    /// A pessoa está escolhendo elemento no painel: os verbos de `ACTING` voltam com `PICKING`.
    picking: Cell<bool>,
    on_activity: RefCell<Option<Box<dyn Fn(Activity)>>>,
    on_layout: RefCell<Option<Box<dyn Fn(Option<(u32, u32)>)>>>,
    on_page_error: RefCell<Option<Box<dyn Fn(Option<String>)>>>,
    /// Diálogo aberto na página (tipo, mensagem), vindo do motor pelo painel.
    dialog_open: RefCell<Option<(String, String, String)>>,
    /// A faixa do agente está na tela (o painel avisa); o verbo que a faz aparecer espera `SETTLE_MS`.
    strip_shown: Cell<bool>,
    settle: Cell<bool>,
    /// Resposta mandada, fechamento ainda não visto: o próximo verbo espera um instante por ele.
    dialog_answered: Cell<bool>,
    /// Acorda o verbo em andamento quando um diálogo abre: o clique que o abriu só voltaria depois da resposta.
    dialog_signal: RefCell<Option<futures::channel::oneshot::Sender<()>>>,
    on_dialog_answer: RefCell<Option<Box<dyn Fn(bool, Option<String>, futures::channel::oneshot::Sender<Result<(), String>>)>>>,
    /// Método CDP sem resposta ainda: o teto do verbo diz em qual a página parou.
    in_flight: RefCell<Option<String>>,
    /// Método e evento que soltam o botão do clique ou a tecla da `press` já apertados: o teto que corta o verbo ali
    /// os solta.
    pressed: RefCell<Option<(&'static str, Value)>>,
    /// O `fill-secret` já mandou o valor à página: cortado depois disso, a resposta não pode dizer que nada entrou.
    secret_sent: Cell<bool>,
    /// Texto ou tecla já mandados à página: cortado depois disso, a resposta diz que o efeito pode ter acontecido.
    input_sent: Cell<Option<&'static str>>,
    /// Código da recusa que o verbo vai devolver, marcado onde ela nasce (`failed`); o fim do verbo o põe na resposta.
    failure: Cell<Option<&'static str>>,
    /// O `upload` clicou e espera o seletor que ele mesmo abriu: o painel não abre o do sistema para a pessoa.
    awaiting_chooser: Cell<bool>,
    /// O seletor fica sempre com o app (Linux, Chromium sem janela). Fora dele, o `upload` o pega só enquanto age.
    intercept_always: Cell<bool>,
    /// A interceptação ligada pelo `upload` ficou de pé (verbo cortado no meio): o próximo verbo a desliga, senão o
    /// WebView2 nunca mais mostra o seletor para a pessoa.
    intercept_left_on: Cell<bool>,
    /// Fim do teto do verbo em andamento: as esperas de depois da ação cabem no que resta (`left`).
    until: Cell<Option<Instant>>,
    /// Quem pediu quer saber o que a ação mudou na página.
    follow: Cell<bool>,
    /// `Accessibility` ligado pelo `snapshot` ficou de pé (verbo cortado por teto ou diálogo): o próximo verbo o
    /// desliga para o Blink não manter o `AXObjectCache` em toda mutação de DOM.
    accessibility_left_on: Cell<bool>,
}

fn push(list: &mut VecDeque<String>, line: String) {
    list.push_back(line);
    if list.len() > LOG_MAX { list.pop_front(); }
}

impl State {
    /// Fora da espera do `--idle`: o laço de quem não tem servidor, o overlay de erro do Next em dev e a exportação de
    /// telemetria (OpenTelemetry), que sai sozinha em intervalo e não muda a tela.
    fn ignored(&self, url: &str) -> bool {
        let base = without_query(url);
        self.noise.contains(base) || base.contains("/__nextjs_") || ["/v1/traces", "/v1/metrics", "/v1/logs"].iter().any(|e| base.ends_with(e) && base.contains("otlp"))
    }

    /// A ref do nó: a que ele já tem, ou uma nova.
    fn ref_of(&mut self, id: i64) -> String {
        if let Some(r) = self.known_ref(id) { return r; }
        self.last_ref += 1;
        let r = format!("@e{}", self.last_ref);
        self.refs.insert(r.clone(), id);
        r
    }

    /// Só `@eN`: o mapa também guarda alvo por texto, que não vale como ref.
    fn known_ref(&self, id: i64) -> Option<String> { self.refs.iter().find(|(r, known)| **known == id && is_ref(r)).map(|(r, _)| r.clone()) }
}

/// Teto de endereços em laço lembrados: além disso, voltam a contar para o `--idle`.
const NOISE_MAX: usize = 64;

/// O endereço sem query nem fragmento: o que vai ao agente quando a query pode levar assinatura ou token.
pub(crate) fn without_query(url: &str) -> &str { url.split(['?', '#']).next().unwrap_or(url) }

/// O endereço sem o valor dos parâmetros que carregam credencial: a rede é ouvida desde o nascimento, login incluído.
fn without_credentials(url: &str) -> String {
    let credential = |name: &str| {
        let name = name.to_ascii_lowercase();
        ["token", "secret", "password", "senha", "signature", "passwd", "ticket", "apikey", "api_key", "api-key", "credential"].iter().any(|k| name.contains(k))
            || ["code", "key", "sig", "auth", "jwt", "pwd", "otp", "sid", "session", "sessionid", "session_id", "samlresponse", "samlrequest"].contains(&name.as_str())
    };
    // Decodificado como o servidor lê: `%74oken` é `token`, e o endereço de volta do login vai dentro de outro parâmetro.
    let carries = |body: &str| url::form_urlencoded::parse(body.as_bytes()).next()
        .is_some_and(|(name, value)| credential(&name) || (value.contains(['?', '#']) && without_credentials(&value) != *value));
    let base = without_query(url);
    let hide = |part: &str| {
        let (body, end) = part.split_at(part.trim_end_matches(['?', '#', '&']).len());
        match body.split_once('=') { Some((name, value)) if !value.is_empty() && carries(body) => format!("{name}={MASK}{end}"), _ => part.to_owned() }
    };
    base.to_owned() + &url[base.len()..].split_inclusive(['?', '#', '&']).map(hide).collect::<String>()
}

impl<P: Page> Controller<P> {
    pub fn new(page: P, hidden: bool) -> Self {
        Self { page, turn: Mutex::new(()), watching: Cell::new(false), wanted_hidden: Cell::new(hidden), paused: Cell::new(false), picking: Cell::new(false), on_activity: RefCell::new(None), on_layout: RefCell::new(None), on_page_error: RefCell::new(None), dialog_open: RefCell::new(None), strip_shown: Cell::new(false), settle: Cell::new(false), dialog_answered: Cell::new(false), dialog_signal: RefCell::new(None), on_dialog_answer: RefCell::new(None), in_flight: RefCell::new(None), pressed: RefCell::new(None), secret_sent: Cell::new(false), input_sent: Cell::new(None), failure: Cell::new(None), awaiting_chooser: Cell::new(false),
            intercept_always: Cell::new(cfg!(target_os = "linux")), intercept_left_on: Cell::new(false), accessibility_left_on: Cell::new(false), until: Cell::new(None), follow: Cell::new(false), state: RefCell::new(State { refs: HashMap::new(), last_ref: 0, console: VecDeque::new(),
            network: VecDeque::new(), inflight: HashMap::new(), requests: HashMap::new(), dialog: None, last_network: Instant::now(), noise: HashSet::new(), theme: "sistema", layout: Layout::Desktop,
            hidden: false, scale: None, navigated: false, navs: 0, enabled: HashSet::new(), marked: HashSet::new(), guarded: HashSet::new(), secrets: Vec::new(),
            chooser: None, extension_requests: HashSet::new() }) }
    }

    /// Algum verbo segurando a vez agora (um `wait` longo, por exemplo).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn busy(&self) -> bool { self.turn.try_lock().is_none() }

    /// Aplica o pedido mais novo, não o do nascimento: o painel pode aparecer enquanto os domínios ligam.
    pub async fn start(&self) {
        self.enable_base().await;
        self.set_hidden(self.wanted_hidden.get()).await;
    }

    /// Sem Runtime/Log/Page o console e as refs morrem calados; `run` tenta de novo a cada verbo (já ligado não chama o CDP).
    async fn enable_base(&self) {
        // A rede primeiro: a página do `open` já está carregando, e a espera dela só conta as requisições que viu sair.
        for domain in ["Network", "Runtime", "Log", "Page"] {
            if let Err(e) = self.enable(domain).await { eprintln!("[nav] {e}"); }
        }
    }

    pub async fn set_hidden(&self, hidden: bool) {
        self.wanted_hidden.set(hidden);
        let _turn = self.turn.lock().await;
        self.state.borrow_mut().hidden = self.wanted_hidden.get();
        let layout = self.state.borrow().layout;
        if let Err(e) = self.bounded("layout", self.apply_layout(layout)).await { note_panel(&format!("[nav] layout nao aplicado: {e}")); }
    }

    /// A página caiu e voltou no mesmo alvo: os domínios ligados morreram com ela, e o próximo verbo os liga de novo.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn reset_domains(&self) { self.state.borrow_mut().enabled.clear(); }

    /// Pausado pelo usuário: os verbos de `ACTING` voltam com `PAUSED` até ele retomar.
    pub fn set_paused(&self, paused: bool) { self.paused.set(paused); }

    /// Modo "Escolher elemento" ligado no painel.
    pub fn set_picking(&self, picking: bool) { self.picking.set(picking); }

    /// O seletor que a página abriu agora é do `upload` do agente.
    pub fn awaits_chooser(&self) -> bool { self.awaiting_chooser.get() }

    /// A pessoa ficou com o seletor (o do sistema abriu no painel): o `upload` sem alvo não troca o que ela escolher.
    pub fn forget_chooser(&self) { self.state.borrow_mut().chooser = None; }

    /// Por que um verbo que mexe na página não pode seguir agora.
    fn blocked(&self) -> Option<(&'static str, &'static str)> {
        if self.paused.get() { Some(("browser_paused", PAUSED)) } else if self.picking.get() { Some(("browser_picking", PICKING)) } else { None }
    }

    pub fn on_activity(&self, f: impl Fn(Activity) + 'static) { *self.on_activity.borrow_mut() = Some(Box::new(f)); }

    /// Tela emulada (`layout mobile` ou `<l> <a>`), para o painel desenhá-la na proporção certa; `None` = a do painel.
    pub fn on_layout(&self, f: impl Fn(Option<(u32, u32)>) + 'static) { *self.on_layout.borrow_mut() = Some(Box::new(f)); }

    pub fn set_strip_shown(&self, shown: bool) { self.strip_shown.set(shown); }

    /// O motor viu um diálogo abrir (`Some`) ou fechar (`None`).
    /// `(tipo, mensagem, texto sugerido do prompt)`.
    pub fn set_dialog(&self, dialog: Option<(String, String, String)>) {
        let opened = dialog.is_some();
        *self.dialog_open.borrow_mut() = dialog;
        self.dialog_answered.set(false);
        if opened && let Some(signal) = self.dialog_signal.borrow_mut().take() { let _ = signal.send(()); }
    }

    /// Quem responde o diálogo de verdade (o motor, pelo painel): o verbo `dialog` só repassa.
    pub fn on_dialog_answer(&self, f: impl Fn(bool, Option<String>, futures::channel::oneshot::Sender<Result<(), String>>) + 'static) {
        *self.on_dialog_answer.borrow_mut() = Some(Box::new(f));
    }

    fn dialog_hint(kind: &str) -> &'static str {
        if kind == "prompt" { "dialog accept <texto> | dialog accept | dialog dismiss" } else if kind == "alert" { "dialog accept" } else { "dialog accept | dialog dismiss" }
    }

    async fn answer_dialog(&self, args: &[String]) -> Reply {
        let Some((kind, _, default)) = self.dialog_open.borrow().clone() else {
            return Reply::Error("dialog_missing", "erro: dialog: nenhum dialogo aberto na pagina".into());
        };
        let accept = match args.first().map(String::as_str) {
            Some("accept" | "aceitar" | "ok") => true,
            Some("dismiss" | "recusar" | "cancel") => false,
            _ => return Reply::Error("invalid_verb_args", format!("erro: dialog: use {}", Self::dialog_hint(&kind))),
        };
        // Sem texto, o sugerido pela página, como no OK da caixa do painel.
        let text = (accept && kind == "prompt").then(|| if args.len() > 1 { args[1..].join(" ") } else { default });
        // O gancho só põe a resposta no canal do painel: chamá-lo com o empréstimo aberto não reentra.
        // O diálogo só some com o fechamento visto pelo motor: resposta que falhou deixa ele aberto para outra tentativa.
        let (done, result) = futures::channel::oneshot::channel();
        match self.on_dialog_answer.borrow().as_ref() {
            Some(f) => f(accept, text, done),
            None => return Reply::Error("app_no_answer", "erro: dialog: o painel nao respondeu".into()),
        }
        // O ok só depois de o motor confirmar: aceite que falhou vira recusa na página, e o agente precisa saber.
        match within(&self.page, 5000, result).await {
            Some(Ok(Ok(()))) => {
                // Só com a resposta aceita o próximo verbo espera o fechamento; com erro o diálogo segue aberto.
                self.dialog_answered.set(true);
                Reply::Text(format!("ok: dialog {}", if accept { "accept" } else { "dismiss" }))
            }
            Some(Ok(Err(e))) => Reply::Error(
                if self.page.closed() { "cdp_closed" } else { "cdp_error" },
                format!("erro: dialog: a pagina nao recebeu a resposta: {e}"),
            ),
            Some(Err(_)) => Reply::Error("app_closing", "erro: dialog: o painel do navegador fechou antes de responder".into()),
            None => Reply::Error("app_no_answer", "erro: dialog: o navegador nao confirmou a resposta em 5 s".into()),
        }
    }

    /// Erro da página para o selo do painel (`Some`), ou `None` quando ela navega e a contagem recomeça.
    pub fn on_page_error(&self, f: impl Fn(Option<String>) + 'static) { *self.on_page_error.borrow_mut() = Some(Box::new(f)); }

    fn report(&self, verb: &str, target: Option<String>) {
        if let Some(f) = self.on_activity.borrow().as_ref() { f(Activity { verb: verb.into(), target }); }
    }

    /// O painel apareceu numa janela com esta escala: a página desktop passa a desenhar nela, sem mexer no tamanho.
    pub async fn set_scale(&self, scale: f32) {
        let _turn = self.turn.lock().await;
        let (layout, hidden) = { let mut s = self.state.borrow_mut(); s.scale = Some(scale); (s.layout, s.hidden) };
        if layout == Layout::Desktop && !hidden && let Err(e) = self.bounded("escala", self.apply_layout(layout)).await { note_panel(&format!("[nav] escala nao aplicada: {e}")); }
    }

    /// Trabalho que segura a vez fora de um verbo (tamanho e escala do painel): o mesmo teto, para a vez nunca ficar presa.
    async fn bounded(&self, what: &str, work: impl Future<Output = Result<(), String>>) -> Result<(), String> {
        self.in_flight.borrow_mut().take();
        within(&self.page, VERB_MS, work).await.unwrap_or_else(|| {
            let stuck = self.in_flight.borrow_mut().take();
            note_stuck(what, stuck.as_deref(), VERB_MS);
            Err(stuck_text(what, VERB_MS, stuck.as_deref()))
        })
    }

    /// Toda chamada do controlador passa aqui. Chamada largada pelo teto fica sem quem leia: a resposta atrasada vai
    /// para o id dela no transporte, nunca para a do verbo seguinte.
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        *self.in_flight.borrow_mut() = Some(method.to_owned());
        let reply = self.page.call(method, params).await;
        self.in_flight.borrow_mut().take();
        reply
    }

    pub fn on_event(&self, method: &str, p: &Value) {
        self.log_event(method, p);
        // Depois do registro, com o estado solto: quem ouve pode pedir algo ao controlador.
        let error = match method {
            "Runtime.consoleAPICalled" if matches!(p["type"].as_str(), Some("error" | "assert")) => self.state.borrow().console.back().cloned().map(Some),
            "Runtime.exceptionThrown" => self.state.borrow().console.back().cloned().map(Some),
            // A linha do registro não leva o endereço: para a pessoa, "falhou ao carregar" sem saber o quê não ajuda.
            "Log.entryAdded" if p["entry"]["level"] == "error" && !from_extension(&p["entry"]) => Some(Some(match p["entry"]["url"].as_str().filter(|u| !u.is_empty()) {
                Some(url) => format!("{} — {url}", p["entry"]["text"].as_str().unwrap_or("")),
                None => p["entry"]["text"].as_str().unwrap_or("").to_owned(),
            })),
            "Page.frameNavigated" if p["frame"]["parentId"].is_null() => Some(None),
            _ => None,
        };
        // O painel guarda e mostra esse texto: a senha que a página registrou não chega nele.
        if let (Some(error), Some(f)) = (error, self.on_page_error.borrow().as_ref()) { f(error.map(|text| self.masked(text))); }
    }

    fn log_event(&self, method: &str, p: &Value) {
        let mut s = self.state.borrow_mut();
        match method {
            "Runtime.consoleAPICalled" => {
                let args: Vec<String> = p["args"].as_array().into_iter().flatten().map(remote_text).collect();
                push(&mut s.console, format!("{}: {}", p["type"].as_str().unwrap_or("log"), args.join(" ")));
            }
            "Runtime.exceptionThrown" => push(&mut s.console, exception_line(&p["exceptionDetails"])),
            // A página sondando extensões instaladas (`chrome-extension://invalid/`) não é erro dela nem do app.
            "Log.entryAdded" if from_extension(&p["entry"]) => {}
            "Log.entryAdded" => push(&mut s.console, format!("{}: {}", p["entry"]["level"].as_str().unwrap_or(""), p["entry"]["text"].as_str().unwrap_or(""))),
            // Extensão do perfil não é a página: fica fora do registro e da espera do `--idle`.
            "Network.requestWillBeSent" if p["request"]["url"].as_str().is_some_and(|u| u.starts_with("chrome-extension:")) => {
                if s.extension_requests.len() > 500 { s.extension_requests.clear(); }
                if let Some(id) = p["requestId"].as_str() { s.extension_requests.insert(id.to_owned()); }
            }
            "Network.requestWillBeSent" => {
                let id = p["requestId"].as_str().unwrap_or("").to_owned();
                // Teto contra requisição que nunca termina (stream, socket): o mapa só serve à linha de falha.
                if s.requests.len() > 500 { s.requests.clear(); }
                let url = p["request"]["url"].as_str().unwrap_or("").to_owned();
                if !s.ignored(&url) { s.inflight.insert(id.clone(), (Instant::now(), p["frameId"].as_str().unwrap_or("").to_owned())); }
                s.requests.insert(id, (p["request"]["method"].as_str().unwrap_or("GET").to_owned(), url));
            }
            "Network.responseReceived" if p["response"]["url"].as_str().is_some_and(|u| u.starts_with("chrome-extension:")) => {}
            "Network.responseReceived" => {
                // Streams (SSE) e respostas sem corpo nunca encerram via `loadingFinished`; requisições comuns só saem
                // de `inflight` quando o corpo termina em `Network.loadingFinished` (ou falha em `loadingFailed`).
                let status = p["response"]["status"].as_u64().unwrap_or(0);
                let mime = p["response"]["mimeType"].as_str().unwrap_or("");
                let is_stream_or_empty = mime.eq_ignore_ascii_case("text/event-stream") || matches!(status, 101 | 204 | 304);
                if is_stream_or_empty && let Some(id) = p["requestId"].as_str() { s.inflight.remove(id); }
                let url = p["response"]["url"].as_str().unwrap_or("");
                // Respondeu: o servidor subiu, e o endereço volta a contar a partir da próxima.
                let revived = s.noise.remove(without_query(url));
                if !revived && !s.ignored(url) { s.last_network = Instant::now(); }
                let method = p["requestId"].as_str().and_then(|id| s.requests.get(id)).map_or("GET".to_owned(), |(m, _)| m.clone());
                push(&mut s.network, format!("{method} {} {}", p["response"]["status"], without_credentials(p["response"]["url"].as_str().unwrap_or(""))));
            }
            "Network.loadingFinished" | "Network.loadingFailed" if p["requestId"].as_str().is_some_and(|id| s.extension_requests.remove(id)) => {}
            "Network.loadingFinished" => {
                if let Some(id) = p["requestId"].as_str() {
                    s.inflight.remove(id);
                    if let Some((_, url)) = s.requests.remove(id) && !s.ignored(&url) {
                        s.last_network = Instant::now();
                    }
                }
            }
            "Network.loadingFailed" => {
                let id = p["requestId"].as_str().unwrap_or("");
                s.inflight.remove(id);
                let (method, url) = s.requests.remove(id).unwrap_or_default();
                // Conexão recusada = nada escutando (SignalR, HMR sem servidor): a página tenta de novo em laço.
                if p["errorText"].as_str().is_some_and(|e| e.ends_with("ERR_CONNECTION_REFUSED")) && s.noise.len() < NOISE_MAX {
                    s.noise.insert(without_query(&url).to_owned());
                }
                if !s.ignored(&url) { s.last_network = Instant::now(); }
                let reason = p["blockedReason"].as_str().map(|r| format!("bloqueada: {r}"))
                    .unwrap_or_else(|| p["errorText"].as_str().unwrap_or("").to_owned());
                let canceled = if p["canceled"] == true { " (cancelada)" } else { "" };
                push(&mut s.network, format!("{method} FALHOU {}: {reason}{canceled}", without_credentials(&url)));
            }
            "Page.javascriptDialogOpening" => {
                let message: String = p["message"].as_str().unwrap_or("").chars().take(200).collect();
                s.dialog = Some((p["type"].as_str().unwrap_or("dialog").to_owned(), message));
            }
            "Page.javascriptDialogClosed" => {
                let (kind, message) = s.dialog.take().unwrap_or_default();
                let outcome = if p["result"] == true { "aceito" } else { "recusado" };
                push(&mut s.console, format!("dialogo {kind} {outcome}: {message}"));
            }
            "Page.downloadWillBegin" => {
                push(&mut s.console, format!("download iniciado: {} {}", p["suggestedFilename"].as_str().unwrap_or(""), without_query(p["url"].as_str().unwrap_or(""))));
            }
            "Page.fileChooserOpened" => if let Some(node) = p["backendNodeId"].as_i64() {
                s.chooser = Some(Chooser { node, multiple: p["mode"] == "selectMultiple" });
                push(&mut s.console, "seletor de arquivo aberto pela pagina (entregue os arquivos com upload <caminho...>)".into());
            },
            // Só o quadro principal: iframe navegando não invalida as refs da página.
            // Requisição cancelada do documento anterior nem sempre vira `loadingFailed`: limpa `inflight` aqui no
            // commit da navegação, antes dos fetches do novo documento entrarem (nunca depois em `after_navigation()`).
            "Page.frameNavigated" if p["frame"]["parentId"].is_null() => { s.navigated = true; s.navs += 1; s.chooser = None; s.inflight.clear(); }
            // Iframe que passou a outro processo (`swap`) ou saiu da página: o fim das requisições dele não chega a esta sessão.
            "Page.frameDetached" => if let Some(frame) = p["frameId"].as_str() {
                let before = s.inflight.len();
                s.inflight.retain(|_, (_, owner)| owner != frame);
                if s.inflight.len() != before { s.last_network = Instant::now(); }
            },
            "Page.navigatedWithinDocument" => s.navs += 1,
            _ => {}
        }
    }

    #[cfg(test)]
    pub async fn run(&self, verb: &str, args: &[String]) -> Reply { self.run_with(verb, args, None).await }

    #[cfg(test)]
    pub async fn run_with(&self, verb: &str, args: &[String], secret: Option<Secret>) -> Reply { self.run_until(verb, args, secret, None::<Instant>).await }

    #[cfg(test)]
    pub async fn run_until(&self, verb: &str, args: &[String], secret: Option<Secret>, deadline: Option<impl Deadline>) -> Reply {
        self.run_showing(verb, args, secret, deadline, false).await
    }

    /// `secret`: o valor do `fill-secret`, que nunca vem nos `args`. Toda resposta de texto sai com as senhas já
    /// preenchidas trocadas por `••••`. `deadline`: até quando quem pediu espera, contado da chegada do pedido; o
    /// verbo para antes, com folga. `changes`: a resposta da ação diz o que mudou na página.
    pub async fn run_showing(&self, verb: &str, args: &[String], secret: Option<Secret>, deadline: Option<impl Deadline>, changes: bool) -> Reply {
        match self.run_inner(verb, args, secret, deadline, changes).await {
            Reply::Text(text) => Reply::Text(self.masked(text)),
            Reply::Error(code, text) => Reply::Error(code, self.masked(text)),
            png => png,
        }
    }

    /// `text`, a recusa do verbo, com a causa `code` guardada para a resposta.
    fn no_ref(&self, r: &str) -> String { self.failed("ref_invalid", format!("erro: ref {r} nao existe (rode snapshot de novo)")) }

    fn failed(&self, code: &'static str, text: String) -> String {
        self.failure.set(Some(code));
        text
    }

    fn masked(&self, text: String) -> String {
        self.state.borrow().secrets.iter().fold(text, |out, secret| mask(&out, &secret.forms))
    }

    async fn run_inner(&self, verb: &str, args: &[String], mut secret: Option<Secret>, deadline: Option<impl Deadline>, changes: bool) -> Reply {
        if let Some((code, why)) = self.blocked().filter(|_| ACTING.contains(&verb)) { return Reply::Error(code, why.into()); }
        // Antes da vez: o verbo que segura a vez pode estar parado justamente no diálogo.
        if verb == "dialog" { return self.answer_dialog(args).await; }
        let _turn = self.turn.lock().await;
        self.in_flight.borrow_mut().take();
        self.pressed.borrow_mut().take();
        self.secret_sent.set(false);
        self.input_sent.set(None);
        self.failure.set(None);
        self.until.set(None);
        self.follow.set(false);
        if let Some((code, why)) = self.blocked().filter(|_| ACTING.contains(&verb)) { return Reply::Error(code, why.into()); }
        for _ in 0..20 {
            if !(self.dialog_answered.get() && self.dialog_open.borrow().is_some()) { break; }
            self.page.sleep(50).await;
        }
        let open = self.dialog_open.borrow().is_some();
        if let Some((kind, message, _)) = self.dialog_open.borrow().clone() && !WITH_DIALOG.contains(&verb) {
            return Reply::Error("dialog_open", format!("erro: a pagina esta com um dialogo {kind} aberto: “{message}”. Responda antes: {}", Self::dialog_hint(&kind)));
        }
        // Prazo vencido na fila: quem pediu já desistiu, e o verbo não mexe na página por ele.
        let left = deadline.map(|d| d.left_ms());
        if left == Some(0) { return Reply::Error("queue_deadline", format!("erro: {verb} não começou: o prazo de quem pediu venceu na fila")); }
        let (signal, opened) = futures::channel::oneshot::channel();
        *self.dialog_signal.borrow_mut() = Some(signal);
        let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
        // Anuncia antes de medir: a faixa que aparece muda a altura da página. Verbo com ref repete com o nome do alvo.
        if verb != "estado" {
            self.settle.set(!self.strip_shown.get());
            self.report(verb, (verb == "press").then(|| arg(0).to_owned()));
        }
        let work = async {
        // Com diálogo aberto a página não responde: nada que vá a ela antes do verbo.
        if !open {
            self.enable_base().await;
            self.after_navigation().await;
            if self.watching.get() { self.drop_quiet().await; }
            if self.intercept_left_on.get() { self.release_chooser().await; }
            if self.accessibility_left_on.get() { self.disable_accessibility().await; }
        }
        match verb {
            "snapshot" => self.snapshot_verb(args).await.map(Reply::Text),
            "form" => self.form(args).await.map(Reply::Text),
            "query" => self.query(args).await.map(Reply::Text),
            // Alvo de texto com espaço sem aspas chega em vários args: é um alvo só.
            "click" => self.followed(changes, verb, self.click(&args.join(" "))).await.map(Reply::Text),
            "fill" => self.followed(changes, verb, self.fill(arg(0), arg(1))).await.map(Reply::Text),
            "fill-secret" => self.fill_secret(arg(0), arg(1), secret.take()).await.map(Reply::Text),
            "type" => self.followed(changes, verb, self.type_text(arg(0))).await.map(Reply::Text),
            "press" => self.followed(changes, verb, self.press(arg(0))).await.map(Reply::Text),
            "hover" => self.hover(&args.join(" ")).await.map(Reply::Text),
            "wait" => self.wait(args).await.map(Reply::Text),
            "eval" => self.eval(arg(0)).await.map(Reply::Text),
            "upload" => match upload_args(args) {
                Ok((target, files)) => self.upload(target.as_deref().unwrap_or(""), &files).await.map(Reply::Text),
                Err(e) => Ok(Reply::Error("invalid_verb_args", format!("erro: {e}"))),
            },
            // Pelo histórico do navegador, não por JS: responde mesmo com a página presa (diálogo aberto, laço de script).
            "url" => self.current_url().await.map(Reply::Text),
            "estado" => Ok(Reply::Text(if self.paused.get() { "pausado".into() } else { "livre".into() })),
            "text" => self.page_text().await.map(Reply::Text),
            "tema" => self.theme(arg(0)).await.map(Reply::Text),
            "layout" => self.layout(args).await.map(Reply::Text),
            "console" => Ok(Reply::Text(self.console(arg(0) == "--limpar"))),
            "network" => self.network().await.map(Reply::Text),
            "shot" => self.shot(args).await,
            "goto" => self.goto(arg(0)).await.map(Reply::Text),
            "back" => self.back().await.map(Reply::Text),
            "reload" => self.reload().await.map(Reply::Text),
            _ => Ok(Reply::Error("unknown_verb", format!("erro: verbo desconhecido: {verb}"))),
        }
        };
        // Diálogo aberto no meio do verbo (o clique em "Excluir"): a página para até a resposta, e o verbo volta agora.
        let opened = async { if opened.await.is_err() { std::future::pending::<()>().await } };
        let raced = async {
            match select(std::pin::pin!(work), std::pin::pin!(opened)).await {
                Either::Left((result, _)) => result,
                Either::Right(_) => {
                    let _ = within(&self.page, 500, self.unmark()).await;
                    if self.accessibility_left_on.get() { let _ = within(&self.page, 500, self.disable_accessibility()).await; }
                    let (kind, message, _) = self.dialog_open.borrow().clone().unwrap_or_default();
                    Ok(Reply::Text(format!("ok: {verb} parou: a pagina abriu um dialogo {kind}: “{message}”. Responda com: {}", Self::dialog_hint(&kind))))
                }
            }
        };
        let ceiling = verb_ceiling(verb, args, left);
        self.until.set(ceiling.map(|ms| Instant::now() + std::time::Duration::from_millis(ms)));
        let finished = match ceiling { Some(ms) => within(&self.page, ms, raced).await, None => Some(raced.await) };
        let result = match finished {
            Some(result) => result,
            None => {
                let ms = ceiling.unwrap_or_default();
                let stuck = self.in_flight.borrow_mut().take();
                note_stuck(verb, stuck.as_deref(), ms);
                // Sem soltar, o verbo seguinte começaria com o botão ou a tecla presos; sem esperar a resposta além de um instante.
                let release = self.pressed.borrow_mut().take();
                if let Some((method, release)) = release { let _ = within(&self.page, 500, self.page.call(method, release)).await; }
                let _ = within(&self.page, 500, self.unmark()).await;
                if self.accessibility_left_on.get() { let _ = within(&self.page, 500, self.disable_accessibility()).await; }
                Ok(if self.secret_sent.get() {
                    Reply::Text(format!("erro: erro_cofre_incerto: {verb} não confirmou em {ms} ms; o valor pode ter sido digitado{}", stuck_at(stuck.as_deref())))
                } else if let Some(effect) = self.input_sent.get() {
                    Reply::Error("verb_unconfirmed", format!("erro: {verb} não confirmou em {ms} ms; {effect}{}", stuck_at(stuck.as_deref())))
                } else {
                    Reply::Error("verb_unconfirmed", format!("erro: {}", stuck_text(verb, ms, stuck.as_deref())))
                })
            }
        };
        self.dialog_signal.borrow_mut().take();
        match (result, self.failure.take()) {
            (Ok(Reply::Text(text)), Some(code)) => Reply::Error(code, text),
            (Ok(reply), _) => reply,
            (Err(e), _) if self.page.closed() => Reply::Error("cdp_closed", format!("erro: {e}")),
            (Err(e), _) => Reply::Error("cdp_error", format!("erro: {e}")),
        }
    }

    async fn after_navigation(&self) {
        if !std::mem::take(&mut self.state.borrow_mut().navigated) { return; }
        {
            let mut s = self.state.borrow_mut();
            s.refs.clear();
            s.marked.clear();
            s.guarded.clear();
        }
        // O tema emulado se perde ao navegar; o tamanho não.
        if self.state.borrow().theme != "sistema" && let Err(e) = self.apply_theme().await { eprintln!("[nav] tema nao reaplicado: {e}"); }
    }

    async fn enable(&self, domain: &'static str) -> Result<(), String> {
        if self.state.borrow().enabled.contains(domain) { return Ok(()); }
        // Ninguém lê o corpo das respostas: sem isto o Chromium guardaria dezenas de MB deles por página.
        let params = if domain == "Network" { json!({"maxTotalBufferSize": 0, "maxResourceBufferSize": 0}) } else { json!({}) };
        self.call(&format!("{domain}.enable"), params).await.map_err(|e| format!("{domain}.enable falhou: {e}"))?;
        let mut s = self.state.borrow_mut();
        s.enabled.insert(domain);
        if domain == "Network" { s.last_network = Instant::now(); }
        Ok(())
    }

    async fn frame(&self) {
        let _ = within(&self.page, 500, self.call("Runtime.evaluate", json!({"expression": FRAME, "awaitPromise": true}))).await;
    }

    async fn value(&self, expression: &str) -> Result<Value, String> {
        let r = self.call("Runtime.evaluate", json!({"expression": expression, "returnByValue": true})).await?;
        Ok(r["result"]["value"].clone())
    }

    async fn current_url(&self) -> Result<String, String> {
        let h = self.call("Page.getNavigationHistory", json!({})).await?;
        let index = h["currentIndex"].as_u64().unwrap_or(0) as usize;
        match h["entries"].get(index).and_then(|e| e["url"].as_str()) {
            Some(url) => Ok(format!("ok: {}", Value::String(url.to_owned()))),
            None => self.eval("location.href").await,
        }
    }

    /// Liga `Accessibility` só pela leitura da árvore, fora de `state.enabled`: sem desligar, o Blink mantém o
    /// `AXObjectCache` atualizado em toda mutação de DOM.
    async fn enable_accessibility(&self) -> Result<(), String> {
        self.accessibility_left_on.set(true);
        if let Err(e) = self.call("Accessibility.enable", json!({})).await {
            self.accessibility_left_on.set(false);
            return Err(format!("Accessibility.enable falhou: {e}"));
        }
        Ok(())
    }

    async fn disable_accessibility(&self) {
        match self.call("Accessibility.disable", json!({})).await {
            Ok(_) => self.accessibility_left_on.set(false),
            Err(e) => eprintln!("[nav] Accessibility.disable falhou: {e}"),
        }
    }

    /// Quanto uma espera de até `ms` pode levar sem o teto do verbo cortar a resposta.
    fn left(&self, ms: u64) -> u64 { self.until.get().map_or(ms, |until| ms.min(until.left_ms().saturating_sub(REPLY_MS))) }

    async fn ax_nodes(&self) -> Result<Vec<Value>, String> {
        self.enable_accessibility().await?;
        let reply = self.call("Accessibility.getFullAXTree", json!({})).await;
        self.disable_accessibility().await;
        let mut tree = reply?;
        let mut nodes = tree["nodes"].take();
        let mut revealed: Vec<String> = Vec::new();
        for node in nodes.as_array_mut().into_iter().flatten() {
            let Some(id) = node["backendDOMNodeId"].as_i64() else { continue };
            let mut s = self.state.borrow_mut();
            if s.marked.contains(&id) { node["value"] = Value::Null; continue; }
            let Some(value) = node["value"]["value"].as_str().filter(|v| !v.is_empty()) else { continue };
            if value.chars().all(|c| c == '•') { s.guarded.insert(id); }
            else if s.guarded.contains(&id) {
                // O mesmo tamanho: mostrar a senha não vira "mudou" na diferença.
                node["value"]["value"] = "•".repeat(value.chars().count()).into();
                revealed.extend(node["childIds"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
            }
        }
        // O texto do campo também vem nos filhos dele.
        while let Some(id) = revealed.pop() {
            for node in nodes.as_array_mut().into_iter().flatten().filter(|n| n["nodeId"] == id.as_str()) {
                node["name"] = Value::Null;
                revealed.extend(node["childIds"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
            }
        }
        Ok(match nodes { Value::Array(nodes) => nodes, _ => Vec::new() })
    }

    async fn tree(&self, refs_only: bool) -> Result<Vec<String>, String> {
        let out = compact_ax(&self.ax_nodes().await?, refs_only);
        let mut s = self.state.borrow_mut();
        s.last_ref = s.last_ref.max(out.refs.len() as u64);
        s.refs = out.refs;
        Ok(out.lines)
    }

    /// Os itens da página para a diferença, ou por que a árvore não veio.
    async fn items(&self) -> Result<Vec<Item>, String> {
        match within(&self.page, self.left(ITEMS_MS), self.ax_nodes()).await {
            Some(Ok(nodes)) => Ok(items(&nodes)),
            Some(Err(e)) => Err(format!("a árvore da página não pôde ser lida: {e}")),
            None => {
                let _ = within(&self.page, REPLY_MS, self.disable_accessibility()).await;
                Err("a árvore da página não respondeu a tempo".into())
            }
        }
    }

    /// Roda `act` e, com `changes`, acrescenta à resposta o que mudou nos itens da página.
    async fn followed(&self, changes: bool, verb: &str, act: impl Future<Output = Result<String, String>>) -> Result<String, String> {
        if !changes { return act.await; }
        self.follow.set(true);
        let before = self.items().await;
        let said = act.await?;
        if !said.starts_with("ok:") { return Ok(said); }
        let new_page = self.state.borrow().navigated;
        self.after_navigation().await;
        // Página nova: tudo nela apareceu agora.
        let before = if new_page { Ok(Vec::new()) } else { before };
        let (before, after) = match (before, self.items().await) {
            (Ok(before), Ok(after)) => (before, after),
            (Err(why), _) | (_, Err(why)) => return Ok(format!("{said}\n(sem comparação, veja com snapshot: {why})")),
        };
        let known: HashMap<i64, String> = self.state.borrow().refs.iter().filter(|(r, _)| is_ref(r)).map(|(r, id)| (*id, r.clone())).collect();
        let fresh = |item: &Item| item.actionable().then(|| self.state.borrow_mut().ref_of(item.id));
        let mut lines = change_lines(&super::preview_fmt::changes(&before, &after), fresh, |id| known.get(&id).cloned());
        // Tecla anda pelo foco (Tab, setas); clique e texto já dizem onde foram.
        if verb == "press" && !new_page {
            let focus = |list: &[Item]| list.iter().find(|i| i.focused).cloned();
            if let Some(now) = focus(&after) && focus(&before).is_none_or(|was| was.id != now.id) {
                lines.push(format!("foco: {}", item_line(&now, fresh(&now).as_deref())));
            }
        }
        let (title, none) = if new_page { ("página nova", "página nova sem campos, botões nem títulos: veja com text") }
            else { ("mudou", "nada mudou nos campos, botões, títulos e avisos") };
        Ok(if lines.is_empty() { format!("{said}\n({none})") } else { format!("{said}\n{title}:\n{}", lines.join("\n")) })
    }

    /// `form [seletor]`: os campos da página, ou só os de dentro do seletor.
    async fn form(&self, args: &[String]) -> Result<String, String> {
        let joined = args.join(" ");
        let scope = joined.trim();
        let scope = scope.strip_prefix("css=").unwrap_or(scope);
        let page = self.call("Runtime.evaluate", json!({"expression": format!("{FORM_PAGE}({})", Value::from(scope)), "returnByValue": true})).await?;
        let page = returned(&page)?.clone();
        if let Some(e) = page["error"].as_str() { return Ok(self.failed("invalid_verb_args", format!("erro: form: {e}"))); }
        if page["found"] == false { return Ok(self.failed("target_missing", format!("erro: form: nenhum elemento com {scope}"))); }
        let files = page["files"].as_u64().unwrap_or(0);
        self.enable("DOM").await?;
        let nodes = field_nodes(&self.ax_nodes().await?, files > 0);
        let resolved = futures::future::join_all(nodes.iter()
            .map(|(id, ..)| self.call("DOM.resolveNode", json!({"backendNodeId": id, "objectGroup": READ_GROUP})))).await;
        let read = self.read_fields(nodes, resolved, scope).await;
        // Sem soltar, a página guardaria os elementos até navegar.
        drop(self.page.call("Runtime.releaseObjectGroup", json!({"objectGroup": READ_GROUP})));
        let fields = read?;
        let more = fields.len() > FIELDS_MAX;
        let (mut lines, mut shown_files) = (Vec::new(), 0);
        for (id, role, name, info) in fields.iter().take(FIELDS_MAX) {
            if info["type"] == "file" { shown_files += 1; }
            let (r, secret) = { let mut s = self.state.borrow_mut(); (s.ref_of(*id), s.marked.contains(id) || s.guarded.contains(id)) };
            lines.push(field_line(role, name, &r, info, secret));
        }
        if lines.is_empty() { lines.push(if scope.is_empty() { "(nenhum campo na página)".into() } else { format!("(nenhum campo dentro de {scope})") }); }
        if more { lines.push(format!("[mostrei os primeiros {FIELDS_MAX} campos: recorte com form <seletor>]")); }
        if files > shown_files && !more && scope.is_empty() { lines.push(format!("[{} campo de arquivo escondido: entregue com upload <botão que abre o seletor> <caminho>]", files - shown_files)); }
        if let Some(n) = page["frames"].as_u64().filter(|n| *n > 0) { lines.push(frames_note(n, "form")); }
        Ok(capped_with(&lines, SNAPSHOT_MAX, "Recorte com `form <seletor>`."))
    }

    /// O que cada elemento diz de si, numa ida só: id, papel, nome e a resposta. Fora o que não é campo do recorte.
    async fn read_fields(&self, nodes: Vec<(i64, String, String)>, resolved: Vec<Result<Value, String>>, scope: &str) -> Result<Vec<(i64, String, String, Value)>, String> {
        let mut found = Vec::new();
        for (node, resolved) in nodes.into_iter().zip(resolved) {
            match resolved {
                Ok(r) => if let Some(object) = r["object"]["objectId"].as_str() { found.push((node, object.to_owned())); },
                // O nó pode sumir entre a leitura da árvore e aqui: campo que já não existe não é falha do formulário.
                Err(e) if e.contains("No node") => {}
                Err(e) => return Err(e),
            }
        }
        let Some((_, first)) = found.first() else { return Ok(Vec::new()) };
        let roles: Vec<&str> = found.iter().map(|((_, role, _), _)| role.as_str()).collect();
        let mut arguments = vec![json!({"value": scope}), json!({"value": roles})];
        arguments.extend(found.iter().map(|(_, object)| json!({"objectId": object})));
        let function = format!("function(scope,roles,...els){{const read={};return els.map((e,i)=>read.call(e,roles[i],scope))}}", FIELD.replace("SECRET_FIELD", SECRET_FIELD));
        let said = self.call("Runtime.callFunctionOn", json!({"objectId": first, "functionDeclaration": function, "returnByValue": true, "arguments": arguments})).await?;
        let infos = returned(&said)?.as_array().cloned().unwrap_or_default();
        Ok(found.into_iter().zip(infos).filter(|(_, info)| !info.is_null()).map(|(((id, role, name), _), info)| (id, role, name, info)).collect())
    }

    /// Os campos que o cofre preencheu e os que já foram senha, como objetos da página. A página pode ter trocado o `password` por `text`, e o
    /// corte do valor longo deixaria um pedaço que a máscara final não reconhece.
    async fn held_fields(&self) -> Result<Vec<String>, String> {
        let ids: Vec<i64> = { let s = self.state.borrow(); s.marked.union(&s.guarded).copied().collect() };
        if ids.is_empty() { return Ok(Vec::new()); }
        self.enable("DOM").await?;
        let mut held = Vec::new();
        for id in ids {
            match self.call("DOM.resolveNode", json!({"backendNodeId": id, "objectGroup": READ_GROUP})).await {
                Ok(r) => held.extend(r["object"]["objectId"].as_str().map(str::to_owned)),
                Err(e) if e.contains("No node") => {}
                Err(e) => return Err(e),
            }
        }
        Ok(held)
    }

    /// `query <seletor> [--fields nome=sel@attr,…] [--limit n]`: uma linha JSON por item.
    async fn query(&self, args: &[String]) -> Result<String, String> {
        let ask = match query_args(args) { Ok(ask) => ask, Err(e) => return Ok(self.failed("invalid_verb_args", e)) };
        let script = QUERY.replace("SECRET_FIELD", SECRET_FIELD);
        let held = self.held_fields().await?;
        let r = if let Some(first) = held.first() {
            let mut arguments = vec![json!({"value": ask.selector}), json!({"value": ask.fields}), json!({"value": ask.limit})];
            arguments.extend(held.iter().map(|object| json!({"objectId": object})));
            let function = format!("function(q,fields,limit,...held){{return ({script})(q,fields,limit,held)}}");
            let r = self.call("Runtime.callFunctionOn", json!({"objectId": first, "functionDeclaration": function, "returnByValue": true, "arguments": arguments})).await;
            drop(self.page.call("Runtime.releaseObjectGroup", json!({"objectGroup": READ_GROUP})));
            r?
        } else {
            let expression = format!("{script}({},{},{})", Value::from(ask.selector.as_str()), ask.fields, ask.limit);
            self.call("Runtime.evaluate", json!({"expression": expression, "returnByValue": true})).await?
        };
        let said = returned(&r)?;
        if let Some(e) = said["error"].as_str() { return Ok(self.failed("invalid_verb_args", format!("erro: query: {e}"))); }
        let count = |k: &str| said[k].as_u64().unwrap_or(0);
        let (shown, hidden) = (count("shown"), count("hidden"));
        let frames = (count("frames") > 0).then(|| frames_note(count("frames"), "query"));
        if count("matched") == 0 {
            return Ok(self.failed("target_missing", format!("erro: query: nenhum elemento com {}{}", ask.selector, frames.map(|f| format!(" {f}")).unwrap_or_default())));
        }
        let mut lines: Vec<String> = said["rows"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        if shown == 0 { lines.push(format!("(nenhuma linha à vista; {hidden} escondidas)")); }
        else if shown > ask.limit { lines.push(format!("[{} de {shown} linhas: peça mais com --limit, até {QUERY_ROWS_MAX}]", ask.limit)); }
        lines.extend(frames);
        if count("cut") > 0 { lines.push(format!("[{} colunas ficaram fora: peça as que quer com --fields]", count("cut"))); }
        Ok(capped_with(&lines, SNAPSHOT_MAX, "Peça menos com `--fields` ou `--limit`."))
    }

    /// `snapshot [--refs] [--max <caracteres>]`.
    async fn snapshot_verb(&self, args: &[String]) -> Result<String, String> {
        let refs_only = args.iter().any(|a| a == "--refs");
        let max = match args.iter().position(|a| a == "--max") {
            None => SNAPSHOT_MAX,
            Some(i) => match args.get(i + 1).and_then(|v| v.parse::<usize>().ok()).filter(|m| *m >= 1000) {
                Some(m) => m,
                None => return Ok(self.failed("invalid_verb_args", "erro: snapshot --max precisa de um numero de caracteres (1000 ou mais)".into())),
            },
        };
        Ok(capped(&self.tree(refs_only).await?, max))
    }

    /// Ref velha e ref inexistente dão no mesmo lugar: o nó morre em qualquer re-render, e a saída é o mesmo snapshot novo.
    /// Outra falha do CDP (página travada, sessão caída) não é ref velha: sobe como erro, porque snapshot novo não resolve.
    async fn center(&self, r: &str) -> Result<Option<(i64, i64)>, String> {
        let Some(id) = self.state.borrow().refs.get(r).copied() else { return Ok(None) };
        let _ = self.call("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": id})).await;
        let model = match self.call("DOM.getBoxModel", json!({"backendNodeId": id})).await {
            Ok(m) => m,
            Err(e) if e.contains("No node") => return Ok(None),
            Err(e) => return Err(format!("{r}: {e}")),
        };
        let Some(content) = model["model"]["content"].as_array() else { return Ok(None) };
        let q: Vec<f64> = content.iter().filter_map(Value::as_f64).collect();
        Ok((q.len() >= 6).then(|| (((q[0] + q[4]) / 2.).round() as i64, ((q[1] + q[5]) / 2.).round() as i64)))
    }

    /// Anuncia a ação com o nome do alvo e, com a página à vista, realça o alvo sem esperar: o contorno fica até meio
    /// segundo depois da ação (o painel o apaga). O realce é do próprio Chromium (fora do DOM): não entra no snapshot
    /// nem segura o clique, e no Windows aparece dentro do WebView2. Roda antes de `center`.
    async fn mark(&self, verb: &str, r: &str) {
        let Some(id) = self.state.borrow().refs.get(r).copied() else { return };
        let _ = self.call("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": id})).await;
        let name = self.call("Accessibility.getPartialAXTree", json!({"backendNodeId": id, "fetchRelatives": false})).await.ok()
            .and_then(|t| t["nodes"].as_array()?.iter().find_map(|n| n["name"]["value"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)));
        self.report(verb, name);
        if self.state.borrow().hidden { return; }
        let color = |a: f64| json!({"r": 124, "g": 135, "b": 232, "a": a});
        let shown = async {
            self.enable("DOM").await?;
            self.enable("Overlay").await?;
            self.call("Overlay.highlightNode", json!({"backendNodeId": id,
                "highlightConfig": {"borderColor": color(1.), "contentColor": color(0.18), "showInfo": false}})).await
        };
        match shown.await {
            Ok(_) if self.settle.get() => self.page.sleep(SETTLE_MS).await,
            Ok(_) => {}
            Err(e) => eprintln!("[nav] realce do alvo falhou: {e}"),
        }
    }

    /// `center` depois do realce: sem alvo medido, o realce sai antes de o erro subir.
    async fn measured(&self, r: &str) -> Result<Option<(i64, i64)>, String> {
        let c = self.center(r).await;
        if !matches!(c, Ok(Some(_))) { self.unmark().await; }
        c
    }

    async fn unmark(&self) {
        if self.state.borrow().enabled.contains("Overlay") { let _ = self.call("Overlay.hideHighlight", json!({})).await; }
    }

    /// Ouvinte em captura prova que o EVENTO chegou ao documento. `pointerdown` antes de `mousedown`: um
    /// `preventDefault` no primeiro suprime o segundo (combobox do Radix).
    async fn arrived(&self, types: &[&str], fire: impl AsyncFn() -> Result<(), String>) -> Result<bool, String> {
        let arm = format!("(()=>{{window.__hangarSonda=0;const ts={};const f=()=>{{window.__hangarSonda=1;ts.forEach(t=>removeEventListener(t,f,true))}};ts.forEach(t=>addEventListener(t,f,true));return 1}})()",
            serde_json::to_string(types).unwrap_or_default());
        self.call("Runtime.evaluate", json!({"expression": arm})).await.map_err(|e| format!("sonda nao armada: {e}"))?;
        fire().await?;
        self.frame().await;
        // Marcador sumido (2) ou contexto da sonda destruído = documento novo: o evento navegou, logo chegou.
        // Outra falha de leitura não prova entrega.
        match self.value(PROBE_READ).await {
            Ok(v) => Ok(matches!(v.as_i64(), Some(1 | 2))),
            Err(e) if e.contains("Execution context was destroyed") || e.contains("Cannot find default execution context") => Ok(true),
            Err(e) => { eprintln!("[nav] sonda nao lida: {e}"); Ok(false) }
        }
    }

    /// Alvo que não é `@eN` (texto visível ou seletor) vira ref com o nó achado agora; `Err` é a frase da recusa.
    async fn resolve(&self, verb: &str, r: &str) -> Result<Result<(), String>, String> {
        if r.is_empty() || is_ref(r) { return Ok(Ok(())); }
        let expression = format!("{FIND}({})", serde_json::to_string(r).unwrap_or_default());
        let found = self.call("Runtime.evaluate", json!({"expression": expression})).await?;
        if let Some(e) = exception(&found) { return Ok(Err(format!("erro: {verb}: {e}"))); }
        let result = &found["result"];
        if result["subtype"] == "node" && let Some(object) = result["objectId"].as_str() {
            let node = self.call("DOM.describeNode", json!({"objectId": object})).await?;
            let Some(id) = node["node"]["backendNodeId"].as_i64() else {
                return Ok(Err(self.failed("target_missing", format!("erro: {verb}: o elemento de “{r}” sumiu antes da ação; tente de novo"))));
            };
            self.state.borrow_mut().refs.insert(r.to_owned(), id);
            return Ok(Ok(()));
        }
        let said = result["value"].as_str().unwrap_or("");
        Ok(Err(if said == "nenhum" {
            self.failed("target_missing", format!("erro: {verb}: nenhum elemento visível com “{r}” (aceita @eN do snapshot, texto visível ou css=seletor)"))
        } else if let Some(rest) = said.strip_prefix("varios:") {
            let (n, list) = rest.split_once(':').unwrap_or((rest, ""));
            self.failed("target_ambiguous", format!("erro: {verb}: “{r}” casa com {n} elementos visíveis ({list}): use o @eN do snapshot --refs ou um texto mais exato"))
        } else if !said.is_empty() {
            format!("erro: {verb}: {said}")
        } else {
            format!("erro: {verb}: a busca de “{r}” voltou sem resposta da página")
        }))
    }

    /// Começa a contar as mudanças da página antes da ação; devolve as navegações até aqui e se armou.
    async fn arm_quiet(&self, net: bool) -> (u64, bool) {
        let before = self.state.borrow().navs;
        self.watching.set(true);
        let armed = matches!(within(&self.page, 1_000, self.value(&format!("{QUIET_ARM}({net})"))).await, Some(Ok(v)) if v == 1);
        (before, armed)
    }

    async fn drop_quiet(&self) {
        if matches!(within(&self.page, 1_000, self.value(QUIET_DROP)).await, Some(Ok(_))) { self.watching.set(false); }
    }

    /// Depois da ação: espera o DOM e a rede da página pararem, nunca menos que `min_ms`, ou o documento novo quando
    /// ela navegou. O texto é o que se acrescenta à resposta: só diz algo quando a espera não confirmou.
    async fn calm(&self, verb: &str, (before, armed): (u64, bool), min_ms: u64) -> String {
        let mut said = String::new();
        if !armed {
            // O armar pode ter rodado depois do prazo: não deixa o observador nem o embrulho na página.
            self.drop_quiet().await;
            said = " (não deu para acompanhar a página depois da ação: confira com wait --text ou snapshot)".into();
        } else if !self.state.borrow().navigated {
            let js = format!("new Promise(r=>{{const s=window.__hangarQuiet;if(!s)return r('sem');const t0=performance.now();const end=w=>{{s.drop();r(w)}};const tick=()=>{{const now=performance.now(),t=now-t0;if(s.leaving)return end('leaving');if(s.n===0&&t>={min_ms})return end('ok');if(s.p<=0&&s.n>0&&t>={min_ms}&&now-s.t>=300)return end('ok');if(s.p<=0&&t>={QUIET_DOM_MS})return end('mudando');if(t>={QUIET_MAX_MS})return end(s.p>0?'rede':'mudando');setTimeout(tick,50)}};tick()}})");
            let answer = within(&self.page, QUIET_MAX_MS + 1_000, self.call("Runtime.evaluate", json!({"expression": js, "awaitPromise": true, "returnByValue": true}))).await;
            said = match answer {
                Some(Ok(r)) => match { self.watching.set(false); r["result"]["value"].as_str() } {
                    Some("ok") => String::new(),
                    Some("mudando") => " (a página ainda mudava; para esperar algo, wait --text)".into(),
                    Some("rede") => format!(" (a página ainda esperava a rede depois de {} s)", QUIET_MAX_MS / 1000),
                    Some("leaving") => self.leaving(before).await,
                    // Documento trocado no meio: a navegação abaixo diz.
                    _ => String::new(),
                },
                // Contexto destruído = o documento trocou; o resto não confirmou a espera.
                Some(Err(e)) if e.contains("context") || e.contains("navigated") => String::new(),
                Some(Err(e)) => format!(" (a espera da página falhou: {e})"),
                None => { self.drop_quiet().await; " (a página não respondeu à espera)".into() }
            };
        }
        self.after_navigation_of(verb, before, said).await
    }

    /// O que a ação fez de navegação desde `before`, acrescentado a `said`.
    async fn after_navigation_of(&self, verb: &str, before: u64, said: String) -> String {
        if self.state.borrow().navs == before { return said; }
        // Rota de SPA não troca o documento: as refs seguem valendo, e não há carga a esperar.
        if !self.state.borrow().navigated {
            return match self.value("location.href").await.ok().and_then(|v| v.as_str().map(str::to_owned)) {
                Some(url) => format!(" — a página foi para {}{said}", super::server::without_token(&url)),
                None => format!(" — a página mudou de rota{said}"),
            };
        }
        // A diferença lê a página depois daqui: a leitura dela sai do tempo da espera.
        let reserved = if self.follow.get() { ITEMS_MS } else { 0 };
        let limit = self.left(NAV_IN_ACTION_MS + reserved).saturating_sub(reserved);
        let settled = within(&self.page, limit, self.settle(verb, before, limit.saturating_sub(REPLY_MS))).await;
        // A carga que não terminou vira nota da ação que já deu certo, não a recusa dela.
        self.failure.set(None);
        match settled {
            Some(Ok(Ok((url, note)))) => format!(" — a página navegou para {}{note}", super::server::without_token(&url)),
            Some(Ok(Err(e))) => format!(" — a página navegou, mas {}", e.trim_start_matches("erro: ")),
            Some(Err(e)) => format!(" — a página navegou, mas a carga não foi conferida ({e})"),
            None => format!(" — a página está navegando e não terminou de carregar em {} s: confira com wait --url", limit.div_ceil(1000)),
        }
    }

    /// A página avisou que vai sair (link ou formulário com resposta lenta): espera a navegação começar, pouco, porque
    /// download e saída cancelada também avisam e nunca navegam.
    async fn leaving(&self, before: u64) -> String {
        let mut waited = 0;
        while waited < LEAVE_MS {
            if self.state.borrow().navs != before { return String::new(); }
            self.page.sleep(POLL_MS).await;
            waited += POLL_MS;
        }
        format!(" (a página avisou que ia sair e ainda não navegou em {} s: servidor lento, download ou saída cancelada; confira com wait --url)", LEAVE_MS / 1000)
    }

    async fn page_text(&self) -> Result<String, String> {
        let v = self.value(TEXT_ALL).await?;
        let text = v["t"].as_str().unwrap_or("").to_owned();
        Ok(match v["cross"].as_u64().unwrap_or(0) { 0 => text, n => format!("{text}\n{}", cross_note(n, "text")) })
    }

    async fn click(&self, r: &str) -> Result<String, String> { self.click_as("click", r).await }

    async fn click_as(&self, verb: &str, r: &str) -> Result<String, String> {
        if let Err(why) = self.resolve(verb, r).await? { return Ok(why); }
        self.mark(verb, r).await;
        if let Some((code, why)) = self.blocked() { self.unmark().await; return Ok(self.failed(code, why.into())); }
        let Some((x, y)) = self.measured(r).await? else { return Ok(self.no_ref(r)) };
        // A medida esperou a página: o modo de escolha pode ter ligado nesse meio-tempo.
        if let Some((code, why)) = self.blocked() { self.unmark().await; return Ok(self.failed(code, why.into())); }
        let base = |t: &str| json!({"type": t, "x": x, "y": y, "button": "left", "clickCount": 1});
        // O `fill` digita logo depois: esperar a página só no clique de verdade.
        let quiet = if verb == "click" { Some(self.arm_quiet(true).await) } else { None };
        if quiet.is_some() && let Some((code, why)) = self.blocked() {
            self.drop_quiet().await;
            self.unmark().await;
            return Ok(self.failed(code, why.into()));
        }
        if verb == "click" { self.state.borrow_mut().chooser = None; }
        let ok = self.arrived(&["pointerdown", "mousedown"], async || {
            // Antes de apertar: o pedido pode chegar à página mesmo sem a resposta voltar.
            *self.pressed.borrow_mut() = Some(("Input.dispatchMouseEvent", base("mouseReleased")));
            self.call("Input.dispatchMouseEvent", base("mousePressed")).await?;
            let released = self.call("Input.dispatchMouseEvent", base("mouseReleased")).await;
            self.pressed.borrow_mut().take();
            released.map(|_| ())
        }).await;
        let ok = match ok {
            Ok(true) => true,
            other => { if quiet.is_some() { self.drop_quiet().await; } other? }
        };
        if !ok { return Ok(self.failed("input_not_delivered", format!("erro: click {r}: o evento nao chegou na pagina (aba escondida sem quadro) — tire um shot e repita"))); }
        let mut after = match quiet { Some(q) => self.calm(verb, q, 150).await, None => String::new() };
        if verb == "click" && self.state.borrow().chooser.is_some() {
            after.push_str(" — a página abriu um seletor de arquivo: entregue os arquivos com upload <caminho...>");
        }
        Ok(format!("ok: click {r}{after}"))
    }

    async fn not_editable(&self) -> Result<Option<String>, String> {
        let v = self.value(FOCUS).await?;
        Ok(match v.as_str() { Some("") => None, Some(t) => Some(t.to_owned()), None => Some("desconhecido".into()) })
    }

    async fn fill(&self, r: &str, text: &str) -> Result<String, String> {
        let clicked = self.click_as("fill", r).await?;
        if clicked.starts_with("erro:") { return Ok(clicked); }
        // Assumir durante o clique: a pessoa pode já estar digitando no campo.
        if let Some((code, why)) = self.blocked() { return Ok(self.failed(code, why.into())); }
        if let Some(focus) = self.not_editable().await? {
            return Ok(self.failed("focus_not_editable", format!("erro: fill {r}: o clique nao deixou um campo de texto com foco (foco em {focus}) — a ref e mesmo um campo? rode snapshot")));
        }
        // `commands` seleciona o campo inteiro; insertText substitui a seleção, vazio incluído.
        self.call("Input.dispatchKeyEvent", json!({"type": "keyDown", "commands": ["selectAll"]})).await?;
        self.insert("fill", format!("ok: fill {r}"), text).await
    }

    /// `fill-secret @eN username|password`, com o valor do cofre fora dos args. O valor só entra no próprio alvo com
    /// foco, e a senha só em `input[type=password]`: digitada noutro campo ela apareceria na tela e no snapshot.
    async fn fill_secret(&self, r: &str, kind: &str, secret: Option<Secret>) -> Result<String, String> {
        let Some(secret) = secret.filter(|s| !s.as_str().is_empty()) else {
            return Ok("erro: fill-secret: so pela tool vault_fill, com o valor no corpo do pedido".into());
        };
        let password = match kind {
            "password" => true,
            "username" => false,
            _ => return Ok("erro: fill-secret: o campo e username ou password".into()),
        };
        // Na vez do verbo, logo antes do clique: a leitura que o servidor de lá fez pode já ser de outra página.
        if let Some(expected) = secret.host.as_deref() {
            let now = self.current_url().await?;
            let url = now.strip_prefix("ok: ").and_then(|v| serde_json::from_str::<String>(v).ok()).unwrap_or_default();
            let host = page_host(&url);
            if host.as_deref() != Some(expected) {
                return Ok(format!("erro: erro_cofre_dominio_diferente: a pagina saiu de {expected} para {}", host.unwrap_or(url)));
            }
        }
        let clicked = self.click_as("fill-secret", r).await?;
        if clicked.starts_with("erro:") { return Ok(clicked); }
        if let Some((code, why)) = self.blocked() { return Ok(self.failed(code, why.into())); }
        if let Some(focus) = self.not_editable().await? {
            return Ok(format!("erro: fill-secret {r}: o clique nao deixou um campo de texto com foco (foco em {focus}) — rode snapshot"));
        }
        let Some(id) = self.state.borrow().refs.get(r).copied() else { return Ok(self.no_ref(r)) };
        self.enable("DOM").await?;
        let node = self.call("DOM.resolveNode", json!({"backendNodeId": id})).await?;
        let object = node["object"]["objectId"].as_str().ok_or("fill-secret: o alvo nao tem objeto na pagina")?;
        let found = self.call("Runtime.callFunctionOn", json!({"objectId": object, "functionDeclaration": TARGET_FOCUS, "returnByValue": true})).await?;
        match returned(&found)?.as_str() {
            Some("senha") => {}
            Some("campo") if !password => {}
            Some("campo") => return Ok(format!("erro: erro_cofre_campo_nao_senha: {r} nao e um campo de senha (input type=password)")),
            _ => return Ok(format!("erro: fill-secret {r}: o foco nao ficou no campo da ref — rode snapshot")),
        }
        // shortcut: a cópia do valor no JSON do CDP não é zerada; trocar se o transporte passar a guardar os pedidos.
        let fill = json!({"objectId": object, "functionDeclaration": FILL_SECRET, "returnByValue": true,
            "arguments": [{"value": secret.as_str()}, {"value": secret.host.as_deref()}, {"value": password}]});
        let expected = secret.host.clone().unwrap_or_default();
        // Registrada antes de digitar: se o envio falhar depois de o texto chegar à página, o snapshot já a esconde.
        if password {
            let mut s = self.state.borrow_mut();
            s.marked.insert(id);
            if !s.secrets.iter().any(|known| known.as_str() == secret.as_str()) {
                let mut secret = secret;
                secret.forms = mask_forms(secret.as_str());
                s.secrets.push(secret);
            }
        }
        self.secret_sent.set(true);
        let typed = self.call("Runtime.callFunctionOn", fill).await?;
        let said = returned(&typed)?.as_str().unwrap_or_default().to_owned();
        // O `secret_sent` e a máscara ficam como estão (conservadores); só o texto diz o que de fato aconteceu.
        match said.as_str() {
            "ok" => {}
            // Nunca o valor nem o tamanho dele: diria quanto da senha a página cortou.
            "diferente" => return Ok("erro: erro_cofre_incerto: o campo não ficou com o valor (pode ter sido alterado pela página)".into()),
            "naoapagou" => return Ok(format!("erro: fill-secret {r}: recusado: campo não suportado (não deu para apagar o que havia nele) — o valor não foi digitado")),
            "campo" => return Ok(format!("erro: erro_cofre_campo_nao_senha: {r} nao e um campo de senha (input type=password) — o valor não foi digitado")),
            "recusado" => return Ok(format!("erro: fill-secret {r}: a pagina nao aceitou o texto no campo (o campo pode ter sido apagado) — o valor não foi digitado")),
            other => match other.strip_prefix("dominio:") {
                Some(host) => return Ok(format!("erro: erro_cofre_dominio_diferente: a pagina saiu de {expected} para {host} — o valor não foi digitado")),
                None => return Ok(format!("erro: fill-secret {r}: o foco saiu do campo antes de digitar — o valor não foi digitado; rode snapshot")),
            },
        }
        self.frame().await;
        Ok(format!("ok: fill-secret {r}"))
    }

    async fn type_text(&self, text: &str) -> Result<String, String> {
        if let Some(focus) = self.not_editable().await? {
            return Ok(self.failed("focus_not_editable", format!("erro: type: nenhum campo de texto com foco (foco em {focus}) — use fill @eN, ou click no campo antes")));
        }
        self.insert("type", "ok: type".into(), text).await
    }

    /// Digita no campo com foco e responde `said`. Quem vai comparar a página espera antes as sugestões que o texto abre.
    async fn insert(&self, verb: &str, said: String, text: &str) -> Result<String, String> {
        let quiet = if self.follow.get() { Some(self.arm_quiet(true).await) } else { None };
        // Pausar durante as leituras: a pessoa pode já estar digitando em outro campo.
        if let Some((code, why)) = self.blocked() { self.drop_quiet().await; return Ok(self.failed(code, why.into())); }
        // Antes de mandar: o texto pode chegar à página mesmo sem a resposta voltar.
        self.input_sent.set(Some(TEXT_SENT));
        self.call("Input.insertText", json!({"text": text})).await?;
        Ok(match quiet { Some(quiet) => format!("{said}{}", self.calm(verb, quiet, SUGGEST_MS).await), None => { self.frame().await; said } })
    }

    async fn press(&self, key: &str) -> Result<String, String> {
        let down = key_event(key);
        let mut up = down.clone();
        if let Some(o) = up.as_object_mut() { o.remove("text"); o.remove("unmodifiedText"); }
        // Aba escondida engole a tecla mesmo com a lista aberta: lá a sonda continua sendo a prova.
        let hidden = self.state.borrow().hidden;
        let open_list = !hidden && self.value(OPEN_LIST).await.is_ok_and(|v| v == true);
        let quiet = self.arm_quiet(true).await;
        if let Some((code, why)) = self.blocked() { self.drop_quiet().await; return Ok(self.failed(code, why.into())); }
        let ok = self.arrived(&["keydown"], async || {
            let mut d = down.clone();
            d["type"] = "keyDown".into();
            let mut u = up.clone();
            u["type"] = "keyUp".into();
            // Antes de apertar, como no clique: a tecla pode chegar à página mesmo sem a resposta voltar.
            *self.pressed.borrow_mut() = Some(("Input.dispatchKeyEvent", u.clone()));
            self.input_sent.set(Some(KEY_SENT));
            self.call("Input.dispatchKeyEvent", d).await?;
            let released = self.call("Input.dispatchKeyEvent", u).await;
            self.pressed.borrow_mut().take();
            released.map(|_| ())
        }).await;
        let ok = match ok {
            Ok(true) => true,
            other => { self.drop_quiet().await; other? }
        };
        Ok(if ok { format!("ok: press {key}{}", self.calm("press", quiet, 150).await) }
        else if open_list { format!("ok: press {key} (foi para a lista aberta do select, que nao avisa a pagina; confira com snapshot)") }
        else { self.failed("input_not_delivered", format!("erro: press {key}: o evento nao chegou na pagina (aba escondida sem quadro) — tire um shot e repita")) })
    }

    async fn hover(&self, r: &str) -> Result<String, String> {
        if let Err(why) = self.resolve("hover", r).await? { return Ok(why); }
        self.mark("hover", r).await;
        if let Some((code, why)) = self.blocked() { self.unmark().await; return Ok(self.failed(code, why.into())); }
        let Some((x, y)) = self.measured(r).await? else { return Ok(self.no_ref(r)) };
        self.call("Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y})).await?;
        self.frame().await;
        Ok(format!("ok: hover {r}"))
    }

    /// `upload <alvo> <arquivo...>` com os arquivos já conferidos e nesta máquina (o app resolve os caminhos antes): no
    /// `input[type=file]` do alvo, ou no seletor que o clique no alvo abriu; sem alvo, no seletor que a página já abriu.
    /// Só o caminho vai à página: o Chromium lê o arquivo do disco.
    async fn upload(&self, r: &str, files: &[String]) -> Result<String, String> {
        if files.is_empty() { return Ok(self.failed("invalid_verb_args", "erro: upload precisa de ao menos um arquivo".into())); }
        let shown = if r.is_empty() { "no seletor aberto".to_owned() } else { r.to_owned() };
        // Seletor aberto pela página (o de antes ou o que o clique no alvo abriu): recusa abaixo não o gasta, e o
        // agente repete sem alvo com os arquivos certos.
        let (chooser, opened) = if r.is_empty() {
            let open = self.state.borrow().chooser;
            match open {
                Some(chooser) => (chooser, true),
                None => return Ok(self.failed("target_missing", "erro: upload: a página não tem seletor de arquivo aberto; passe o alvo: o campo de arquivo ou o botão que abre o seletor (upload <alvo> <caminho...>)".into())),
            }
        } else {
            if let Err(why) = self.resolve("upload", r).await? { return Ok(why); }
            let Some(node) = self.state.borrow().refs.get(r).copied() else { return Ok(self.no_ref(r)) };
            match self.file_input(node).await? {
                Some(multiple) => (Chooser { node, multiple }, false),
                None => match self.open_chooser(r).await? { Ok(chooser) => (chooser, true), Err(why) => return Ok(why) },
            }
        };
        let keep = || if opened { self.state.borrow_mut().chooser = Some(chooser); };
        if files.len() > 1 && !chooser.multiple {
            keep();
            return Ok(self.failed("upload_failed", format!("erro: upload {shown}: o campo aceita um arquivo só, e vieram {}", files.len())));
        }
        let quiet = self.arm_quiet(true).await;
        // A espera acima dá tempo de a pessoa pausar: nada vai à página pausada, e o seletor fica para a próxima.
        if let Some((code, why)) = self.blocked() { self.drop_quiet().await; keep(); return Ok(self.failed(code, why.into())); }
        self.state.borrow_mut().chooser = None;
        self.input_sent.set(Some(FILES_SENT));
        if let Err(e) = self.call("DOM.setFileInputFiles", json!({"files": files, "backendNodeId": chooser.node})).await {
            self.drop_quiet().await;
            keep();
            return Ok(self.failed("upload_failed", format!("erro: upload {shown}: a página não aceitou os arquivos: {e}")));
        }
        let names = files.iter().map(|f| file_name(f)).collect::<Vec<_>>().join(", ");
        let after = self.calm("upload", quiet, 150).await;
        Ok(format!("ok: upload {names}{after}"))
    }

    /// `Some(multiple)` quando o nó é um `input[type=file]`.
    async fn file_input(&self, node: i64) -> Result<Option<bool>, String> {
        let described = self.call("DOM.describeNode", json!({"backendNodeId": node})).await?;
        let node = &described["node"];
        if !node["nodeName"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("input")) { return Ok(None); }
        let attributes: Vec<&str> = node["attributes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let pairs: Vec<(&str, &str)> = attributes.chunks(2).map(|c| (c[0], c.get(1).copied().unwrap_or(""))).collect();
        let file = pairs.iter().any(|(name, value)| name.eq_ignore_ascii_case("type") && value.eq_ignore_ascii_case("file"));
        Ok(file.then(|| pairs.iter().any(|(name, _)| name.eq_ignore_ascii_case("multiple"))))
    }

    /// Clica no alvo (o botão "Carregar do computador", que chama `input.click()`) e pega o seletor que abriu. O seletor
    /// fica com o app enquanto isso: no Linux sempre, no Windows só agora, para o do sistema não aparecer para a pessoa.
    async fn open_chooser(&self, r: &str) -> Result<Result<Chooser, String>, String> {
        struct Awaiting<'a>(&'a Cell<bool>);
        impl Drop for Awaiting<'_> { fn drop(&mut self) { self.0.set(false); } }
        if !self.intercept_always.get() { self.intercept_left_on.set(true); }
        self.call("Page.setInterceptFileChooserDialog", json!({"enabled": true})).await
            .map_err(|e| format!("upload {r}: o navegador não deixou pegar o seletor de arquivo: {e}"))?;
        self.state.borrow_mut().chooser = None;
        let found = async {
            let _awaiting = { self.awaiting_chooser.set(true); Awaiting(&self.awaiting_chooser) };
            let clicked = self.click_as("upload", r).await?;
            if clicked.starts_with("erro:") { return Ok(Err(clicked)); }
            let mut waited = 0;
            while waited < CHOOSER_MS {
                if let Some(chooser) = self.state.borrow_mut().chooser.take() { return Ok(Ok(chooser)); }
                self.page.sleep(POLL_MS).await;
                waited += POLL_MS;
            }
            Ok::<_, String>(Err(self.failed("target_missing", format!("erro: upload {r}: o clique em {r} não abriu seletor de arquivo em {} s; o alvo é o campo de arquivo ou o botão que o abre?", CHOOSER_MS / 1000))))
        }.await;
        if self.intercept_left_on.get() { self.release_chooser().await; }
        found
    }

    /// Devolve o seletor de arquivo ao WebView2; falhou, o próximo verbo tenta de novo.
    async fn release_chooser(&self) {
        match self.call("Page.setInterceptFileChooserDialog", json!({"enabled": false})).await {
            Ok(_) => self.intercept_left_on.set(false),
            Err(e) => eprintln!("[nav] seletor de arquivo do sistema nao voltou: {e}"),
        }
    }

    async fn eval(&self, js: &str) -> Result<String, String> {
        // Só a navegação: esperar o DOM atrasaria todo eval de leitura numa página animada.
        let before = self.state.borrow().navs;
        let answer = match self.eval_raw(js).await {
            // O js navegou e o documento sumiu antes de o valor voltar: é a navegação, não uma falha.
            Err(e) if e.contains("Execution context was destroyed") || e.contains("Inspected target navigated") => "ok: undefined".to_owned(),
            // A exceção já marcou a causa; navegação não é falha.
            Ok(answer) if answer.contains("Execution context was destroyed") || answer.contains("Inspected target navigated") => { self.failure.set(None); "ok: undefined".to_owned() }
            other => other?,
        };
        if !answer.starts_with("ok:") { return Ok(answer); }
        Ok(format!("{answer}{}", self.after_navigation_of("eval", before, String::new()).await))
    }

    async fn eval_raw(&self, js: &str) -> Result<String, String> {
        let wrapped = format!("(async()=>{{const v=({js});await {FRAME};return v}})()");
        let run = |params: Value| within(&self.page, WAIT_MS, self.call("Runtime.evaluate", params));
        let Some(mut r) = run(json!({"expression": wrapped, "awaitPromise": true, "returnByValue": true})).await else {
            return Ok(self.failed("eval_timeout", format!("erro: eval nao respondeu em {WAIT_MS}ms")));
        };
        // Declaração não cabe entre parênteses: roda cru, como no console do DevTools.
        if r.as_ref().ok().and_then(exception).is_some_and(|e| e.starts_with("SyntaxError")) {
            let Some(raw) = run(json!({"expression": js, "awaitPromise": true, "returnByValue": true, "replMode": true})).await else {
                return Ok(self.failed("eval_timeout", format!("erro: eval nao respondeu em {WAIT_MS}ms")));
            };
            r = raw;
            if r.as_ref().is_ok_and(|v| exception(v).is_none()) { self.frame().await; }
        }
        let r = r?;
        if let Some(e) = exception(&r) { return Ok(self.failed("eval_exception", format!("erro: {e}"))); }
        Ok(match r["result"].get("value") { Some(v) => format!("ok: {v}"), None => "ok: undefined".into() })
    }

    async fn wait(&self, args: &[String]) -> Result<String, String> {
        let (args, limit) = match split_timeout(args) { Ok(v) => v, Err(e) => return Ok(e) };
        let target = args.first().map(String::as_str).unwrap_or("");
        let joined = args.join(" ");
        if let Some(ms) = target.bytes().all(|b| b.is_ascii_digit()).then(|| target.parse::<u64>().ok()).flatten() {
            self.page.sleep(ms).await;
            return Ok(if ms >= 1000 {
                format!("ok: wait {target}ms (click, press, goto e reload já esperam a página assentar; para esperar algo, wait --text, --url ou @eN)")
            } else { format!("ok: wait {target}ms") });
        }
        // O resto da linha é o trecho: `wait --text create account` sem aspas também vale.
        let needle = args.get(1..).map(|rest| rest.join(" ")).unwrap_or_default();
        // Alvo torto esperaria o prazo inteiro para dar um erro que já se sabe agora.
        let valid = match target {
            "--url" | "--text" => !needle.is_empty(),
            "--idle" | "--ready" => true,
            t => t.len() > 2 && t.starts_with("@e") && t[2..].bytes().all(|b| b.is_ascii_digit()),
        };
        if !valid { return Ok(self.failed("invalid_verb_args", format!("erro: wait: alvo invalido: {joined} (use @eN, --url texto, --text texto, --ready, --idle ou ms; teto com --timeout ms)"))); }
        if matches!(target, "--ready" | "--idle") { self.enable("Network").await?; }
        if target == "--ready" {
            let note = self.ready(self.left(limit), true).await;
            let url = self.value("location.href").await?;
            return Ok(format!("ok: wait --ready {}{note}", url.as_str().unwrap_or("")));
        }
        // O que a pessoa lê como texto inclui o rótulo de botão `<input>`, que o innerText não traz.
        // Iframes do mesmo site entram; os de outro site só são contados, para a recusa dizer.
        let text_js = format!("(()=>{{const n={};const out=[];let cross=0;const shown=e=>!e.checkVisibility||e.checkVisibility({{checkOpacity:true,checkVisibilityCSS:true}});const walk=d=>{{if(!d.body||!shown(d.body))return;out.push(d.body.innerText);out.push([...d.querySelectorAll('input[type=submit],input[type=button],input[type=reset]')].filter(shown).map(e=>e.value).join('\\n'));for(const f of d.querySelectorAll('iframe,frame')){{if(!shown(f))continue;let c=null;try{{c=f.contentDocument}}catch(e){{}}if(c&&c.body)walk(c);else if(!c)cross++}}}};walk(document);return {{hit:out.join('\\n').toLowerCase().includes(n.toLowerCase()),cross}}}})()",
            serde_json::to_string(&needle).unwrap_or_default());
        let cross = Cell::new(0u64);
        // Espera o próprio nó: um snapshot aqui daria o número pedido a outro elemento.
        let awaited = self.state.borrow().refs.get(target).copied();
        if target.starts_with('@') && awaited.is_none() { return Ok(self.no_ref(target)); }
        // Conta o tempo das checagens além das pausas: página presa num laço de JS não responde ao
        // evaluate, e sem teto o verbo seguraria a vez de todos os outros.
        let older: HashSet<String> = self.state.borrow().inflight.keys().cloned().collect();
        let mut waited = 0;
        while waited < limit {
            let check = async {
                Ok::<_, String>(match target {
                    t if t.starts_with('@') => self.ax_nodes().await?.iter().any(|n| n["backendDOMNodeId"].as_i64() == awaited && n["ignored"] != true),
                    "--url" => self.value("location.href").await?.as_str().is_some_and(|u| u.contains(needle.as_str())),
                    "--text" => {
                        let v = self.value(&text_js).await?;
                        cross.set(v["cross"].as_u64().unwrap_or(0));
                        v["hit"].as_bool() == Some(true)
                    }
                    // Rede parada (contador zero e 500 ms sem resposta) e documento completo.
                    "--idle" => {
                        // A rede é ouvida desde o nascimento: a consulta longa que a página abriu não pode segurar para sempre.
                        let quiet = {
                            let s = self.state.borrow();
                            !s.inflight.iter().any(|(id, (at, _))| holds_idle(at.elapsed().as_millis() as u64, older.contains(id))) && s.last_network.elapsed().as_millis() > 500
                        };
                        quiet && self.value("document.readyState").await?.as_str() == Some("complete")
                    }
                    _ => false,
                })
            };
            let t0 = Instant::now();
            let Some(hit) = within(&self.page, limit.saturating_sub(waited), check).await else { break };
            if hit? { return Ok(format!("ok: wait {joined}")); }
            let spent = t0.elapsed().as_millis() as u64;
            self.page.sleep(POLL_MS).await;
            waited += POLL_MS + spent;
        }
        Ok(self.failed("wait_timeout", match cross.get() {
            0 => format!("erro: wait {joined} nao aconteceu em {limit}ms"),
            n => format!("erro: wait {joined} nao aconteceu em {limit}ms {}", cross_note(n, "wait --text")),
        }))
    }

    /// Navegação pedida por verbo: as refs antigas morrem já, e a resposta só sai com o documento novo carregado e
    /// montado. `Ok(Ok)` = o endereço onde parou e a nota de quem não assentou; `Ok(Err)` = a frase da recusa.
    async fn settle(&self, verb: &str, before: u64, limit: u64) -> Result<Result<(String, String), String>, String> {
        self.state.borrow_mut().refs.clear();
        let (load, mut waited) = (limit.min(WAIT_MS), 0);
        while waited < load {
            let t0 = Instant::now();
            // A navegação conta antes de perguntar: lido depois, o "complete" ainda podia ser do documento antigo.
            let moved = self.state.borrow().navs != before;
            // Contexto destruído no meio = o documento ainda está trocando; tenta de novo.
            let ready = within(&self.page, load - waited, self.value("document.readyState")).await;
            if moved && let Some(Ok(v)) = &ready && v.as_str() == Some("complete") {
                let note = self.ready(self.left(READY_MS).min(limit.saturating_sub(waited)), false).await;
                let url = self.value("location.href").await?;
                return Ok(Ok((url.as_str().unwrap_or("").to_owned(), note)));
            }
            if ready.is_none() { break; }
            let spent = t0.elapsed().as_millis() as u64;
            self.page.sleep(POLL_MS).await;
            waited += POLL_MS + spent;
        }
        Ok(Err(self.failed("wait_timeout", format!("erro: {verb}: a pagina nao terminou de carregar em {load}ms"))))
    }

    /// Depois da carga: espera a rede e o DOM pararem, porque página montada por JS ainda mostra "Carregando…" ali.
    /// Vencer `limit` não é erro, a página está aberta: a nota diz o que faltou. Com `opening`, o `about:blank` é o
    /// navegador recém-aberto esperando o servidor, e não a página.
    async fn ready(&self, limit: u64, opening: bool) -> String {
        let mut still_js = STILL.replace("ARM", QUIET_ARM);
        if opening { still_js = format!("/*__hangarStill*/if(location.href==='about:blank')-1;else{{{still_js}}}"); }
        self.watching.set(true);
        let mut waited = 0;
        let mut loaded = false;
        let note = loop {
            if waited >= limit {
                break if loaded { " (a página ainda se montava quando o prazo da espera acabou: confira com wait --text)".into() }
                    else { " (a página ainda carregava quando o prazo da espera acabou: confira com wait --text)".into() };
            }
            let t0 = Instant::now();
            let still = match within(&self.page, limit - waited, self.value(&still_js)).await {
                Some(Ok(v)) => v.as_i64().unwrap_or(-1),
                // Documento trocando de novo (redirecionamento por JS): a próxima volta arma no novo.
                Some(Err(_)) => -1,
                None => { waited = limit; continue; }
            };
            loaded = still >= 0;
            let (silent, ages) = {
                let s = self.state.borrow();
                let ms = |at: &Instant| at.elapsed().as_millis() as u64;
                // Rede calada antes da espera não diz nada do que a página ainda vai pedir.
                (ms(&s.last_network).min(waited), s.inflight.values().map(|(at, _)| ms(at)).collect::<Vec<_>>())
            };
            if page_still(still, silent, &ages) {
                break if ages.is_empty() { String::new() } else { format!(" (uma requisição da página segue sem resposta há mais de {} s)", LONG_POLL_MS / 1000) };
            }
            let spent = t0.elapsed().as_millis() as u64;
            self.page.sleep(POLL_MS).await;
            waited += POLL_MS + spent;
        };
        self.drop_quiet().await;
        note
    }

    /// A resposta de `goto`, `back` e `reload`.
    async fn navigated(&self, verb: &str, before: u64) -> Result<String, String> {
        Ok(match self.settle(verb, before, WAIT_MS + READY_MS).await? { Ok((url, note)) => format!("ok: {verb} {url}{note}"), Err(e) => e })
    }

    async fn goto(&self, url: &str) -> Result<String, String> {
        let url = url.trim();
        if url.is_empty() { return Ok(self.failed("invalid_verb_args", "erro: goto precisa de uma url".into())); }
        let url = if url.contains("://") { url.to_owned() } else { format!("http://{url}") };
        let before = self.state.borrow().navs;
        let r = self.call("Page.navigate", json!({"url": url})).await?;
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) { return Ok(self.failed("navigation_failed", format!("erro: goto {url}: {e}"))); }
        self.navigated("goto", before).await
    }

    async fn back(&self) -> Result<String, String> {
        let h = self.call("Page.getNavigationHistory", json!({})).await?;
        let index = h["currentIndex"].as_i64().unwrap_or(0);
        let Some(entry) = usize::try_from(index - 1).ok().and_then(|i| h["entries"].get(i)) else {
            return Ok("erro: back: nao ha pagina anterior".into());
        };
        let before = self.state.borrow().navs;
        self.call("Page.navigateToHistoryEntry", json!({"entryId": entry["id"]})).await?;
        self.navigated("back", before).await
    }

    async fn reload(&self) -> Result<String, String> {
        let before = self.state.borrow().navs;
        self.call("Page.reload", json!({})).await?;
        self.navigated("reload", before).await
    }

    async fn apply_theme(&self) -> Result<(), String> {
        let value = match self.state.borrow().theme { "claro" => "light", "escuro" => "dark", _ => "" };
        let features = if value.is_empty() { json!([]) } else { json!([{"name": "prefers-color-scheme", "value": value}]) };
        self.call("Emulation.setEmulatedMedia", json!({"features": features})).await.map(|_| ())
    }

    async fn theme(&self, mode: &str) -> Result<String, String> {
        let Some(mode) = ["claro", "escuro", "sistema"].into_iter().find(|m| *m == mode) else {
            return Ok(self.failed("invalid_verb_args", format!("erro: tema desconhecido: {mode}")));
        };
        self.state.borrow_mut().theme = mode;
        self.apply_theme().await?;
        Ok(format!("tema: {mode}"))
    }

    async fn apply_layout(&self, layout: Layout) -> Result<(), String> {
        let metrics = |w: u32, h: u32, scale: f32, mobile: bool| json!({"width": w, "height": h, "deviceScaleFactor": scale, "mobile": mobile});
        // Antes de qualquer chamada: um ajuste do painel que chegue no meio não desfaz o layout pedido.
        self.page.hold_size(layout != Layout::Desktop);
        if layout == Layout::Mobile {
            self.call("Emulation.setDeviceMetricsOverride", metrics(390, 844, 2., true)).await?;
            self.call("Emulation.setTouchEmulationEnabled", json!({"enabled": true, "maxTouchPoints": 5})).await?;
            self.call("Emulation.setUserAgentOverride", json!({"userAgent": MOBILE_UA})).await?;
            return Ok(());
        }
        self.call("Emulation.setTouchEmulationEnabled", json!({"enabled": false})).await?;
        // Sem troca o Chromium do Linux se apresenta como "HeadlessChrome", e Google, GitHub e afins recusam o login.
        let version = self.call("Browser.getVersion", json!({})).await.unwrap_or_else(|e| {
            eprintln!("[nav] Browser.getVersion falhou ({e}): o User-Agent fica o do Chromium sem janela");
            Default::default()
        });
        self.call("Emulation.setUserAgentOverride", desktop_agent(&version)).await?;
        match layout {
            Layout::Custom(w, h) => self.call("Emulation.setDeviceMetricsOverride", metrics(w, h, 1., false)).await?,
            _ if self.state.borrow().hidden => self.call("Emulation.setDeviceMetricsOverride", metrics(HIDDEN_VIEWPORT.0, HIDDEN_VIEWPORT.1, 1., false)).await?,
            // O Chromium sem janela não segue a janela: limpar deixava a página no tamanho velho, e o quadro esticado.
            _ if let Some((w, h, scale)) = self.page.panel_size() => self.call("Emulation.setDeviceMetricsOverride", metrics(w, h, scale, false)).await?,
            _ => {
                // WebView2: a página segue a janela de verdade.
                self.call("Emulation.clearDeviceMetricsOverride", json!({})).await?;
                // Largura e altura 0 = o tamanho segue a janela; só a escala é emulada. Depois de limpar: sem isso o
                // 0×0 mantém o tamanho da emulação anterior (a da página escondida).
                let scale = self.state.borrow().scale;
                match scale { Some(scale) => self.call("Emulation.setDeviceMetricsOverride", metrics(0, 0, scale, false)).await?, None => json!({}) }
            }
        };
        Ok(())
    }

    async fn layout(&self, args: &[String]) -> Result<String, String> {
        if args.is_empty() { return Ok(format!("layout: {}", self.state.borrow().layout.label())); }
        let wanted = match parse_layout(args) { Ok(l) => l, Err(e) => return Ok(self.failed("invalid_verb_args", e)) };
        let previous = self.state.borrow().layout;
        if let Err(e) = self.apply_layout(wanted).await {
            let _ = self.apply_layout(previous).await;
            return Ok(format!("erro: layout {}: {e}", args.join(" ")));
        }
        self.state.borrow_mut().layout = wanted;
        let screen = match wanted { Layout::Mobile => Some((390, 844)), Layout::Custom(w, h) => Some((w, h)), Layout::Desktop => None };
        if let Some(f) = self.on_layout.borrow().as_ref() { f(screen); }
        Ok(format!("layout: {}", wanted.label()))
    }

    fn console(&self, clear: bool) -> String {
        let mut s = self.state.borrow_mut();
        let out = s.console.iter().cloned().collect::<Vec<_>>().join("\n");
        if clear { s.console.clear(); }
        out
    }

    async fn network(&self) -> Result<String, String> {
        self.enable("Network").await?;
        Ok(self.state.borrow().network.iter().cloned().collect::<Vec<_>>().join("\n"))
    }

    async fn shot(&self, args: &[String]) -> Result<Reply, String> {
        let max = match shot_max(args) { Ok(m) => m, Err(e) => return Ok(Reply::Text(e)) };
        // Aba atrás de outra na janela do Chromium (a que abriu um link `_blank`) não compõe quadro, e o print esperaria
        // para sempre: a escondida vem para a frente antes. O foco emulado faz `visibilityState` dizer sempre "visible",
        // então quem decide é o `hidden` do painel. Quem chamou com `aba` devolve a ativa ao lugar.
        if FRONT_FOR_SHOT && self.state.borrow().hidden {
            let _ = self.call("Page.bringToFront", json!({})).await;
        }
        self.frame().await;
        let mut params = json!({"format": "png"});
        if let Layout::Custom(w, h) = self.state.borrow().layout {
            params = json!({"format": "png", "captureBeyondViewport": true, "clip": {"x": 0, "y": 0, "width": w, "height": h, "scale": 1}});
        }
        let Some(r) = within(&self.page, SHOT_MS, self.call("Page.captureScreenshot", params)).await else {
            note_stuck("shot", Some("Page.captureScreenshot"), SHOT_MS);
            return Ok(Reply::Error("no_frame", "erro: o navegador desta sessao nao produziu quadro — text/snapshot/click funcionam".into()));
        };
        let data = r.map_err(|e| format!("captureScreenshot falhou: {e}"))?;
        let png = screenshot_bytes(&data)?;
        if png.is_empty() { return Ok(Reply::Error("no_frame", "erro: o navegador desta sessao nao produziu quadro — text/snapshot/click funcionam".into())); }
        let Some(max) = max else { return Ok(Reply::Png(png)) };
        let png = self.page.background(move || reduzir_png(&png, max)).await.map_err(|e| format!("shot --max {max}: {e}"))?;
        Ok(Reply::Png(png))
    }
}

/// A página terminou de se montar: `still`, há quantos ms o DOM está parado (-1 = carregando); `silent`, há quantos a
/// rede está calada, contados de quando a espera começou; `ages`, a idade de cada requisição ainda sem resposta.
fn page_still(still: i64, silent: u64, ages: &[u64]) -> bool {
    let Ok(still) = u64::try_from(still) else { return false };
    ages.iter().all(|age| *age > LONG_POLL_MS) && silent >= STILL_MS && (still >= STILL_MS || silent >= STILL_NET_MS)
}

/// A requisição de `age` ms ainda segura o `wait --idle`. A que já corria antes dele (`older`) costuma ser a consulta
/// longa que a página mantém aberta, e quem espera pouco tempo não a veria passar de `IDLE_LONG_MS`.
fn holds_idle(age: u64, older: bool) -> bool { age <= if older { LONG_POLL_MS } else { IDLE_LONG_MS } }

struct QueryAsk { selector: String, fields: Value, limit: u64 }

/// O `batch` não passa por shell: as aspas em volta do valor chegam inteiras.
fn unquoted(value: &str) -> &str {
    ['"', '\''].iter().find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(value)
}

fn query_args(args: &[String]) -> Result<QueryAsk, String> {
    let (mut selector, mut fields, mut limit, mut flagged) = (Vec::new(), json!([]), QUERY_ROWS, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--fields" => fields = json!(query_fields(unquoted(rest.next().map_or("", String::as_str)))?),
            "--limit" => limit = rest.next().and_then(|n| n.parse::<u64>().ok()).filter(|n| (1..=QUERY_ROWS_MAX).contains(n))
                .ok_or_else(|| format!("erro: query --limit precisa de um numero entre 1 e {QUERY_ROWS_MAX}"))?,
            part if flagged => return Err(format!("erro: query: sobrou {part} depois das opções: o seletor vem antes delas, e valor com espaço vai entre aspas")),
            part => selector.push(part),
        }
        flagged |= arg.starts_with("--");
    }
    let selector = selector.join(" ");
    let selector = unquoted(selector.trim());
    let selector = selector.strip_prefix("css=").unwrap_or(selector).trim().to_owned();
    if selector.is_empty() { return Err("erro: query precisa de um seletor css: query <seletor> [--fields nome=h2,url=a@href] [--limit n]".into()); }
    Ok(QueryAsk { selector, fields, limit })
}

/// Tira `--max <px>` dos argumentos do `shot` (o caminho é o primeiro, lido pelo servidor).
fn shot_max(args: &[String]) -> Result<Option<u32>, String> {
    let Some(i) = args.iter().position(|a| a == "--max") else { return Ok(None) };
    args.get(i + 1).and_then(|v| v.parse::<u32>().ok()).filter(|px| *px > 0).map(Some)
        .ok_or_else(|| "erro: shot: --max precisa de um numero de pixels maior que zero".into())
}

/// O PNG com o maior lado em até `max`, na mesma proporção; já dentro do limite, os mesmos bytes.
pub fn reduzir_png(png: &[u8], max: u32) -> Result<Vec<u8>, String> {
    let reader = || image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    // Só o cabeçalho decide: quadro já pequeno nem é decodificado.
    let (w, h) = reader().into_dimensions().map_err(|e| e.to_string())?;
    if w.max(h) <= max { return Ok(png.to_vec()); }
    let image = reader().decode().map_err(|e| e.to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    image.resize(max, max, image::imageops::FilterType::CatmullRom).write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Argumento do console como o DevTools mostra: texto cru, número, e objeto pela prévia (`{a: 1, b: "x"}`).
fn remote_text(a: &Value) -> String {
    match a.get("value") {
        Some(Value::String(t)) => return t.clone(),
        Some(v) => return v.to_string(),
        None => {}
    }
    let preview = &a["preview"];
    let Some(props) = preview["properties"].as_array() else {
        return a["description"].as_str().or(a["type"].as_str()).unwrap_or("").to_owned();
    };
    let value = |p: &Value| {
        let v = p["value"].as_str().unwrap_or("");
        if p["type"] == "string" { format!("{v:?}") } else { v.to_owned() }
    };
    let array = preview["subtype"] == "array";
    let mut items: Vec<String> = props.iter().map(|p| if array { value(p) } else { format!("{}: {}", p["name"].as_str().unwrap_or(""), value(p)) }).collect();
    if preview["overflow"] == true { items.push("…".into()); }
    let body = items.join(", ");
    if array { format!("[{body}]") } else {
        let class = a["className"].as_str().filter(|c| *c != "Object").map(|c| format!("{c} ")).unwrap_or_default();
        format!("{class}{{{body}}}")
    }
}

/// Erro de JS que ninguém tratou: mensagem e onde aconteceu.
fn exception_line(d: &Value) -> String {
    let text = d["exception"]["description"].as_str().and_then(|t| t.lines().next())
        .or(d["exception"]["value"].as_str()).or(d["text"].as_str()).unwrap_or("");
    let at = d["url"].as_str().filter(|u| !u.is_empty())
        .map(|u| format!(" ({u}:{}:{})", d["lineNumber"].as_i64().unwrap_or(0) + 1, d["columnNumber"].as_i64().unwrap_or(0) + 1))
        .unwrap_or_default();
    format!("erro nao tratado: {text}{at}")
}

/// Teto do verbo: `wait` tem o próprio (`--timeout` ou a pausa em ms) mais a folga; a navegação, nenhum além do
/// carregamento que ela já espera; os outros, `VERB_MS`. Com `left_ms` (o que sobra do prazo de quem espera), nunca
/// além dele, menos a folga (no máximo um quarto do que sobra). `None` = sem teto.
fn verb_ceiling(verb: &str, args: &[String], left_ms: Option<u64>) -> Option<u64> {
    let own = match (verb, split_timeout(args)) {
        ("wait", Ok((rest, limit))) => Some(rest.first().and_then(|t| t.parse::<u64>().ok()).unwrap_or(limit).saturating_add(VERB_MARGIN_MS)),
        // Página lenta para abrir não é página presa: o teto padrão cortaria uma navegação que antes terminava.
        ("goto" | "back" | "reload" | "open", _) => None,
        _ => Some(VERB_MS),
    };
    let cap = left_ms.map(|d| d - VERB_MARGIN_MS.min(d / 4));
    match (own, cap) { (Some(own), Some(cap)) => Some(own.min(cap)), (own, cap) => own.or(cap) }
}

fn is_ref(r: &str) -> bool { r.len() > 2 && r.starts_with("@e") && r[2..].bytes().all(|b| b.is_ascii_digit()) }

fn frames_note(n: u64, verb: &str) -> String {
    if n == 1 { format!("[1 iframe fica fora do {verb}: veja com text ou shot]") } else { format!("[{n} iframes ficam fora do {verb}: veja com text ou shot]") }
}

fn cross_note(n: u64, verb: &str) -> String {
    if n == 1 { format!("[1 iframe de outro site fica fora do {verb}: veja com shot]") }
    else { format!("[{n} iframes de outro site ficam fora do {verb}: veja com shot]") }
}

fn stuck_at(method: Option<&str>) -> String { method.map(|m| format!(" (preso em {m})")).unwrap_or_default() }

fn stuck_text(verb: &str, ms: u64, method: Option<&str>) -> String {
    format!("{verb} não respondeu em {ms} ms{}", stuck_at(method))
}

/// Falha no tamanho ou na escala que o painel pediu: ninguém lê resposta, e aberto pelo lançador o stderr vai pro nada.
fn note_panel(line: &str) {
    eprintln!("{line}");
    if !cfg!(test) { crate::log_line(line) }
}

/// Uma linha no log do app por verbo preso: só verbo, método e teto, nunca conteúdo da página.
fn note_stuck(verb: &str, method: Option<&str>, ms: u64) {
    let line = format!("nav: verb_stuck verb={verb} method={} ceiling_ms={ms}", method.unwrap_or("-"));
    if cfg!(test) { eprintln!("{line}") } else { crate::log_line(&line) }
}

/// Tira `--timeout <ms>` dos argumentos do `wait`. O teto fica abaixo dos 45 s que o servidor espera pela resposta.
fn split_timeout(args: &[String]) -> Result<(Vec<String>, u64), String> {
    let Some(i) = args.iter().position(|a| a == "--timeout") else { return Ok((args.to_vec(), WAIT_MS)) };
    let ms = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()).filter(|ms| (1..=WAIT_MAX_MS).contains(ms))
        .ok_or_else(|| format!("erro: wait: --timeout precisa de ms entre 1 e {WAIT_MAX_MS}"))?;
    let rest = args.iter().enumerate().filter(|(j, _)| *j != i && *j != i + 1).map(|(_, a)| a.clone()).collect();
    Ok((rest, ms))
}

/// A página de verdade: o CDP do motor (WebView2 no Windows, Chromium sem janela no Linux) e o relógio da GPUI.
#[cfg(not(target_os = "macos"))]
pub struct CdpPage {
    pub cdp: std::rc::Rc<super::cdp::Cdp>,
    pub executor: gpui_kit::BackgroundExecutor,
}

#[cfg(not(target_os = "macos"))]
impl Page for CdpPage {
    fn call(&self, method: &str, params: Value) -> impl Future<Output = Result<Value, String>> { self.cdp.call(method, params) }
    fn sleep(&self, ms: u64) -> impl Future<Output = ()> {
        let timer = self.executor.timer(std::time::Duration::from_millis(ms));
        async move { timer.await; }
    }
    #[cfg(target_os = "linux")]
    fn panel_size(&self) -> Option<(u32, u32, f32)> { self.cdp.viewport.panel.get() }
    #[cfg(target_os = "linux")]
    fn hold_size(&self, held: bool) { self.cdp.viewport.held.set(held) }
    #[cfg(target_os = "linux")]
    fn closed(&self) -> bool { !self.cdp.browser().alive() }
    #[cfg(target_os = "windows")]
    fn closed(&self) -> bool { self.cdp.closed() }
    fn background<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> impl Future<Output = T> {
        self.executor.spawn(async move { work() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use serde_json::json;
    use std::cell::RefCell;

    /// `stuck`: método (ou função do `callFunctionOn`) que nunca responde, como página presa num laço de JS.
    /// `panel`/`held`: o lado do motor do painel, que guarda o tamanho aplicado e obedece ao layout pedido.
    struct Fake { calls: RefCell<Vec<(String, Value)>>, answer: Box<dyn Fn(&str, &Value) -> Result<Value, String>>, stuck: &'static str,
        panel: Cell<Option<(u32, u32, f32)>>, held: Cell<bool>, gone: Cell<bool> }
    /// A espera depois da ação responde como numa página que assentou, salvo quando o teste responde ela mesma.
    fn fake(answer: impl Fn(&str, &Value) -> Result<Value, String> + 'static, stuck: &'static str) -> Fake {
        let answer = move |m: &str, p: &Value| {
            let said = answer(m, p)?;
            let quiet = p["expression"].as_str().filter(|e| e.contains("__hangarQuiet"));
            Ok(match quiet {
                Some(e) if said == json!({}) || said == json!({"result": {}}) =>
                    json!({"result": {"value": if e.starts_with("new Promise") { json!("ok") } else if e.starts_with("/*__hangarStill*/") { json!(1_000) } else { json!(1) }}}),
                _ => said,
            })
        };
        Fake { calls: RefCell::default(), answer: Box::new(answer), stuck, panel: Cell::new(None), held: Cell::new(false), gone: Cell::new(false) }
    }
    impl Page for Fake {
        fn panel_size(&self) -> Option<(u32, u32, f32)> { self.panel.get() }
        fn hold_size(&self, held: bool) { self.held.set(held) }
        fn closed(&self) -> bool { self.gone.get() }
        fn call(&self, method: &str, params: Value) -> impl Future<Output = Result<Value, String>> {
            self.calls.borrow_mut().push((method.into(), params.clone()));
            // `stuck` também casa a função de um `Runtime.callFunctionOn`: só aquela chamada fica presa.
            let stuck = method == self.stuck || params["functionDeclaration"].as_str() == Some(self.stuck);
            if stuck { Either::Left(std::future::pending()) } else { Either::Right(std::future::ready((self.answer)(method, &params))) }
        }
        fn sleep(&self, _: u64) -> impl Future<Output = ()> { std::future::ready(()) }
    }
    fn ctl(answer: impl Fn(&str, &Value) -> Result<Value, String> + 'static) -> Controller<Fake> {
        Controller::new(fake(answer, ""), false)
    }
    fn text(r: Reply) -> String { match r { Reply::Text(t) | Reply::Error(_, t) => t, Reply::Png(_) => "png".into() } }
    fn code(r: &Reply) -> Option<&'static str> { match r { Reply::Error(code, _) => Some(code), _ => None } }
    fn methods(c: &Controller<Fake>) -> Vec<String> { c.page.calls.borrow().iter().map(|(m, _)| m.clone()).collect() }
    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    fn tree() -> Value { json!({"nodes": [
        {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "x"}, "childIds": ["2"]},
        {"nodeId": "2", "role": {"value": "button"}, "name": {"value": "Ok"}, "backendDOMNodeId": 7, "childIds": []}]}) }

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([30, 60, 90, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }
    fn size_of(png: &[u8]) -> (u32, u32) {
        let i = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap();
        (i.width(), i.height())
    }

    #[test]
    fn reduzir_png_fits_the_largest_side_and_keeps_small_bytes() {
        assert_eq!(size_of(&reduzir_png(&png_of(2560, 1600), 1568).unwrap()), (1568, 980));
        let small = png_of(1280, 800);
        assert_eq!(reduzir_png(&small, 1568).unwrap(), small);
    }

    #[test]
    fn reduzir_png_via_shot_verb_and_rejects_bad_max() {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(png_of(2560, 1600));
        let c = ctl(move |m, _| Ok(if m == "Page.captureScreenshot" { json!({"data": data}) } else { json!({}) }));
        match block_on(c.run("shot", &s(&["/tmp/x.png", "--max", "1568"]))) {
            Reply::Png(png) => assert_eq!(size_of(&png), (1568, 980)),
            Reply::Text(t) | Reply::Error(_, t) => panic!("{t}"),
        }
        assert!(text(block_on(c.run("shot", &s(&["/tmp/x.png", "--max", "0"])))).starts_with("erro: shot: --max"));
        assert!(text(block_on(c.run("shot", &s(&["/tmp/x.png", "--max", "abc"])))).starts_with("erro: shot: --max"));
    }

    /// Aba atrás de outra na janela do Chromium não compõe quadro: o `shot` a traz para a frente antes do print. Página à
    /// vista fica onde está.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_shot_of_a_page_behind_another_tab_brings_it_to_the_front_first() {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(png_of(8, 8));
        for (hidden, front) in [(true, true), (false, false)] {
            let data = data.clone();
            let c = ctl(move |m, _| Ok(match m {
                "Page.captureScreenshot" => json!({"data": data}),
                _ => json!({}),
            }));
            block_on(c.set_hidden(hidden));
            assert!(matches!(block_on(c.run("shot", &s(&["/tmp/x.png"]))), Reply::Png(_)), "hidden={hidden}");
            let calls = methods(&c);
            let at = |m: &str| calls.iter().position(|c| c == m);
            assert_eq!(at("Page.bringToFront").is_some(), front, "hidden={hidden}: {calls:?}");
            if front { assert!(at("Page.bringToFront") < at("Page.captureScreenshot"), "{calls:?}"); }
        }
    }

    #[test]
    fn snapshot_lists_refs() {
        let c = ctl(|m, _| Ok(if m == "Accessibility.getFullAXTree" { tree() } else { json!({}) }));
        assert_eq!(text(block_on(c.run("snapshot", &[]))), "- RootWebArea \"x\"\n  - button \"Ok\" [ref=@e1]");
    }

    const SECRET: &str = "S3nh@ \"x\"/é";

    /// Página com um campo de senha (`@e1`, backend 7) que a árvore mostra com o valor cru, como mostraria com
    /// as senhas expostas à acessibilidade; `focus` é o que o alvo responde (`senha`, `campo`, `fora`).
    fn login_page(focus: &'static str) -> Controller<Fake> { ctl(move |m, p| Ok(login_answer(focus, m, p))) }

    fn login_answer(focus: &'static str, m: &str, p: &Value) -> Value {
        match m {
            "Accessibility.getFullAXTree" => json!({"nodes": [
                {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "Login"}, "childIds": ["2"]},
                {"nodeId": "2", "role": {"value": "textbox"}, "name": {"value": "Senha"}, "value": {"value": SECRET}, "backendDOMNodeId": 7, "childIds": []}]}),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "DOM.resolveNode" => json!({"object": {"objectId": "o7"}}),
            "Runtime.callFunctionOn" if p["functionDeclaration"] == FILL_SECRET => json!({"result": {"value": "ok"}}),
            "Runtime.callFunctionOn" => json!({"result": {"value": focus}}),
            "Runtime.evaluate" => match p["expression"].as_str().unwrap_or("") {
                e if e.starts_with("(typeof window.__hangarSonda") => json!({"result": {"value": 1}}),
                e if e.contains("a.shadowRoot.activeElement;if(!a") => json!({"result": {"value": ""}}),
                // O `eval` e o `text` leem o campo e devolvem o valor como a página o tem.
                e if e.contains("querySelector('input').value") => json!({"result": {"value": SECRET}}),
                e if e.contains("__hangarText") => json!({"result": {"value": {"t": SECRET, "cross": 0}}}),
                _ => json!({"result": {}}),
            },
            _ => json!({}),
        }
    }

    /// O valor saiu para a página: digitado no foco ou pela função que digita no campo.
    fn typed_secret(c: &Controller<Fake>) -> bool {
        c.page.calls.borrow().iter().any(|(m, p)| m == "Input.insertText" || p["functionDeclaration"] == FILL_SECRET)
    }

    fn fill_secret(c: &Controller<Fake>, kind: &str) -> String {
        block_on(c.run("snapshot", &[]));
        text(block_on(c.run_with("fill-secret", &s(&["@e1", kind]), Some(Secret::new(SECRET.into())))))
    }

    #[test]
    fn every_secret_filled_in_the_session_stays_masked() {
        let c = login_page("senha");
        block_on(c.run("snapshot", &[]));
        let secret = |i: usize| format!("S3nh@-distinta-{i}");
        for i in 0..9 {
            assert_eq!(text(block_on(c.run_with("fill-secret", &s(&["@e1", "password"]), Some(Secret::new(secret(i)))))), "ok: fill-secret @e1");
        }
        c.on_event("Runtime.consoleAPICalled", &json!({"type": "log", "args": [{"type": "string", "value": secret(0)}]}));
        assert!(!text(block_on(c.run("console", &[]))).contains("distinta"), "a primeira de nove segue escondida");
    }

    #[test]
    fn a_page_error_with_the_secret_reaches_the_panel_masked() {
        let c = login_page("senha");
        assert_eq!(fill_secret(&c, "password"), "ok: fill-secret @e1");
        let seen = std::rc::Rc::new(RefCell::new(None));
        let sink = seen.clone();
        c.on_page_error(move |error| *sink.borrow_mut() = error);
        c.on_event("Runtime.consoleAPICalled", &json!({"type": "error", "args": [{"type": "string", "value": format!("falhou com {SECRET}")}]}));
        let shown = seen.borrow().clone().expect("o erro chega ao painel");
        assert!(shown.contains("falhou com") && !shown.contains("S3nh"), "{shown}");
    }

    #[test]
    fn a_filled_secret_never_comes_back_in_snapshot_eval_or_text() {
        let c = login_page("senha");
        assert_eq!(fill_secret(&c, "password"), "ok: fill-secret @e1");
        let typed: Vec<Value> = c.page.calls.borrow().iter().filter(|(_, p)| p["functionDeclaration"] == FILL_SECRET).map(|(_, p)| p["arguments"].clone()).collect();
        assert_eq!(typed, vec![json!([{"value": SECRET}, {"value": null}, {"value": true}])]);
        assert!(!methods(&c).contains(&"Input.insertText".to_string()), "o valor nunca vai ao que estiver com foco");
        let snapshot = text(block_on(c.run("snapshot", &[])));
        assert_eq!(snapshot, "- RootWebArea \"Login\"\n  - textbox \"Senha\" [ref=@e1]", "o nó marcado sai sem value");
        assert_eq!(text(block_on(c.run("eval", &s(&["document.querySelector('input').value"])))), format!("ok: \"{}\"", crate::browser::preview_fmt::MASK));
        assert!(!text(block_on(c.run("text", &[]))).contains("S3nh"));
        c.on_event("Runtime.consoleAPICalled", &json!({"type": "log", "args": [{"type": "string", "value": SECRET}]}));
        assert!(!text(block_on(c.run("console", &[]))).contains("S3nh"));
    }

    #[test]
    fn a_failed_insert_still_hides_the_secret() {
        let c = ctl(|m, p| if p["functionDeclaration"] == FILL_SECRET { Err("caiu".into()) } else { Ok(login_answer("senha", m, p)) });
        assert!(!fill_secret(&c, "password").starts_with("ok:"));
        assert_eq!(text(block_on(c.run("snapshot", &[]))), "- RootWebArea \"Login\"\n  - textbox \"Senha\" [ref=@e1]");
        assert!(!text(block_on(c.run("text", &[]))).contains("S3nh"));
    }

    /// Pedido de outra máquina: o valor só entra se a página ainda é do domínio que o servidor de lá aprovou.
    #[test]
    fn a_secret_from_another_machine_only_goes_into_the_approved_domain() {
        let on = |url: &'static str| ctl(move |m, p| Ok(if m == "Page.getNavigationHistory" {
            json!({"currentIndex": 0, "entries": [{"url": url}]})
        } else { login_answer("senha", m, p) }));
        let fill = |c: &Controller<Fake>| {
            block_on(c.run("snapshot", &[]));
            text(block_on(c.run_with("fill-secret", &s(&["@e1", "password"]), Some(Secret::new(SECRET.into()).for_host("github.com".into())))))
        };
        let c = on("https://evil.io/login");
        let refused = fill(&c);
        assert!(refused.starts_with("erro: erro_cofre_dominio_diferente:") && refused.contains("evil.io") && !refused.contains("S3nh"), "{refused}");
        assert!(!methods(&c).iter().any(|m| m == "Input.insertText" || m == "Input.dispatchMouseEvent"), "nada clicado nem digitado noutro domínio");
        assert!(c.state.borrow().secrets.is_empty());
        assert_eq!(fill(&on("https://GitHub.com:443/login")), "ok: fill-secret @e1");
        assert_eq!(page_host("http://user:pw@exemplo.com.br./a").as_deref(), Some("exemplo.com.br"));
        assert_eq!(page_host("about:blank"), None);
    }

    /// A página troca de domínio depois de o alvo confirmar o foco e antes de o valor entrar. O falso confere o host
    /// como a função do campo confere: o valor nunca vai como digitação ao que estiver com foco, e o outro domínio
    /// responde com o nome dele.
    #[test]
    fn a_navigation_between_the_check_and_the_typing_never_types_the_secret() {
        let moved = std::rc::Rc::new(Cell::new(false));
        let page = moved.clone();
        let c = ctl(move |m, p| {
            let host = if page.get() { "evil.io" } else { "github.com" };
            Ok(match m {
                "Page.getNavigationHistory" => json!({"currentIndex": 0, "entries": [{"url": format!("https://{host}/login")}]}),
                "Runtime.callFunctionOn" if p["functionDeclaration"] == TARGET_FOCUS => { page.set(true); json!({"result": {"value": "senha"}}) }
                "Runtime.callFunctionOn" if p["functionDeclaration"] == FILL_SECRET => {
                    let said = if p["arguments"][1]["value"] == host { "ok".to_owned() } else { format!("dominio:{host}") };
                    json!({"result": {"value": said}})
                }
                _ => login_answer("senha", m, p),
            })
        });
        block_on(c.run("snapshot", &[]));
        let said = text(block_on(c.run_with("fill-secret", &s(&["@e1", "password"]), Some(Secret::new(SECRET.into()).for_host("github.com".into())))));
        assert!(moved.get(), "a página navegou depois da conferência de antes do clique");
        assert_eq!(said, "erro: erro_cofre_dominio_diferente: a pagina saiu de github.com para evil.io — o valor não foi digitado");
        assert!(!c.page.calls.borrow().iter().any(|(m, p)| m == "Input.insertText" || p["text"] == SECRET), "nada digitado no foco do documento novo");
    }

    /// Página cuja função de preenchimento responde `said`, com o resto da página de login.
    fn fill_answers(said: &'static str) -> Controller<Fake> {
        ctl(move |m, p| Ok(if p["functionDeclaration"] == FILL_SECRET { json!({"result": {"value": said}}) } else { login_answer("senha", m, p) }))
    }

    /// Input controlado que desfaz, `maxlength` que corta, `beforeinput` que barra: o campo releu outro valor. A
    /// resposta não é `ok`, não traz o valor nem o tamanho dele, e a senha segue escondida.
    #[test]
    fn a_field_left_with_another_value_is_never_reported_as_filled() {
        let c = fill_answers("diferente");
        let said = fill_secret(&c, "password");
        assert_eq!(said, "erro: erro_cofre_incerto: o campo não ficou com o valor (pode ter sido alterado pela página)");
        assert!(!said.contains(&SECRET.len().to_string()));
        assert_eq!(text(block_on(c.run("snapshot", &[]))), "- RootWebArea \"Login\"\n  - textbox \"Senha\" [ref=@e1]");
        assert!(!text(block_on(c.run("text", &[]))).contains("S3nh"));
    }

    /// Campo que não deu para apagar é recusado antes de digitar; nenhuma recusa diz que o valor pode ter entrado.
    #[test]
    fn a_field_that_cannot_be_cleared_is_refused_and_refusals_never_claim_typing() {
        assert_eq!(fill_secret(&fill_answers("naoapagou"), "password"),
            "erro: fill-secret @e1: recusado: campo não suportado (não deu para apagar o que havia nele) — o valor não foi digitado");
        for said in ["naoapagou", "recusado", "fora", "campo", "dominio:evil.io"] {
            let reply = fill_secret(&fill_answers(said), "password");
            assert!(reply.starts_with("erro:") && reply.contains("o valor não foi digitado"), "{said}: {reply}");
            assert!(!reply.contains("pode ter sido digitado") && !reply.contains("S3nh"), "{said}: {reply}");
        }
    }

    /// O host aprovado chega de outra máquina como veio: maiúsculas e ponto final não fazem recusar a página certa.
    #[test]
    fn the_approved_host_is_compared_in_lowercase_without_the_trailing_dot() {
        let c = ctl(|m, p| Ok(if m == "Page.getNavigationHistory" {
            json!({"currentIndex": 0, "entries": [{"url": "https://github.com./login"}]})
        } else { login_answer("senha", m, p) }));
        block_on(c.run("snapshot", &[]));
        let said = text(block_on(c.run_with("fill-secret", &s(&["@e1", "password"]), Some(Secret::new(SECRET.into()).for_host("GitHub.COM.".into())))));
        assert_eq!(said, "ok: fill-secret @e1");
        let hosts: Vec<Value> = c.page.calls.borrow().iter().filter(|(_, p)| p["functionDeclaration"] == FILL_SECRET).map(|(_, p)| p["arguments"][1]["value"].clone()).collect();
        assert_eq!(hosts, vec![json!("github.com")], "a página compara com o host já normalizado");
        assert!(FILL_SECRET.contains("location.hostname.toLowerCase()"), "e normaliza o dela do mesmo jeito");
    }

    #[test]
    fn a_password_only_goes_into_a_password_field() {
        let c = login_page("campo");
        assert!(fill_secret(&c, "password").starts_with("erro: erro_cofre_campo_nao_senha:"));
        let c = login_page("fora");
        assert!(fill_secret(&c, "password").starts_with("erro: fill-secret @e1: o foco nao ficou"));
        assert!(!typed_secret(&c), "nada digitado fora do campo de senha");
        // O usuário vai em campo de texto, e sem valor o verbo nem toca a página.
        assert_eq!(fill_secret(&login_page("campo"), "username"), "ok: fill-secret @e1");
        let c = login_page("senha");
        assert!(text(block_on(c.run("fill-secret", &s(&["@e1", "password"])))).starts_with("erro: fill-secret: so pela tool vault_fill"));
    }

    #[test]
    fn navigation_drops_the_mark_but_keeps_masking() {
        let c = login_page("senha");
        fill_secret(&c, "password");
        c.on_event("Page.frameNavigated", &json!({"frame": {"id": "f"}}));
        block_on(c.run("url", &[]));
        assert!(c.state.borrow().marked.is_empty());
        c.on_event("Network.responseReceived", &json!({"requestId": "1", "response": {"status": 302, "url": format!("https://x.test/?p={}", url::form_urlencoded::byte_serialize(SECRET.as_bytes()).collect::<String>())}}));
        assert!(!text(block_on(c.run("network", &[]))).contains("S3nh"));
    }

    #[test]
    fn a_download_reaches_the_console_without_query_or_fragment() {
        let c = ctl(|_, _| Ok(json!({})));
        c.on_event("Page.downloadWillBegin", &json!({"suggestedFilename": "nota.pdf", "url": "https://s3.test/a/nota.pdf?X-Amz-Signature=segredo&token=t#p2"}));
        let console = text(block_on(c.run("console", &[])));
        assert!(console.contains("download iniciado: nota.pdf https://s3.test/a/nota.pdf"), "{console}");
        assert!(!console.contains("segredo") && !console.contains("#p2"), "{console}");
    }

    #[test]
    fn idle_ignores_retry_loops_without_a_server_and_next_dev_overlay() {
        let c = ctl(|_, _| Ok(json!({})));
        let start = |id: &str, url: &str| c.on_event("Network.requestWillBeSent", &json!({"requestId": id, "request": {"method": "POST", "url": url}}));
        let hub = "http://localhost:8124/callbackhub/negotiate?negotiateVersion=1";
        start("1", hub);
        c.on_event("Network.loadingFailed", &json!({"requestId": "1", "errorText": "net::ERR_CONNECTION_REFUSED"}));
        start("2", hub);
        start("3", "http://localhost:3000/__nextjs_original-stack-frames");
        start("5", "http://localhost:3000/pss/geral/v1/telemetria/otlp/v1/traces");
        assert!(c.state.borrow().inflight.is_empty());
        start("4", "http://localhost:3000/api/x");
        start("6", "http://localhost:3000/v1/logs");
        assert_eq!(c.state.borrow().inflight.len(), 2);
        // O servidor subiu: a resposta tira o endereço do ruído, e a próxima chamada a ele conta.
        c.on_event("Network.responseReceived", &json!({"requestId": "2", "response": {"status": 200, "url": hub}}));
        start("7", hub);
        assert!(c.state.borrow().inflight.contains_key("7"));
        // Requisição comum permanece em `inflight` até `loadingFinished`, enquanto SSE sai nos cabeçalhos.
        c.on_event("Network.responseReceived", &json!({"requestId": "4", "response": {"status": 200, "mimeType": "application/json", "url": "http://localhost:3000/api/x"}}));
        assert!(c.state.borrow().inflight.contains_key("4"), "corpo JSON ainda em transferência segue em inflight");
        c.on_event("Network.loadingFinished", &json!({"requestId": "4"}));
        assert!(!c.state.borrow().inflight.contains_key("4"));
        start("8", "http://localhost:3000/api/events");
        c.on_event("Network.responseReceived", &json!({"requestId": "8", "response": {"status": 200, "mimeType": "text/event-stream", "url": "http://localhost:3000/api/events"}}));
        assert!(!c.state.borrow().inflight.contains_key("8"), "stream SSE não prende wait --idle");
        // Commit da navegação limpa `inflight` do documento antigo, mas `after_navigation` preserva fetches do novo documento.
        c.on_event("Page.frameNavigated", &json!({"frame": {"id": "main", "url": "http://localhost:3000/nova"}}));
        assert!(c.state.borrow().inflight.is_empty(), "requisições do documento anterior saem no commit da navegação");
        start("9", "http://localhost:3000/api/dados");
        block_on(c.after_navigation());
        assert!(c.state.borrow().inflight.contains_key("9"), "after_navigation não pode apagar fetches já iniciados na página nova");
    }

    #[test]
    fn a_detached_frame_stops_holding_the_wait() {
        let c = ctl(|_, _| Ok(json!({})));
        let start = |id: &str, frame: &str| c.on_event("Network.requestWillBeSent", &json!({"requestId": id, "type": "Document", "frameId": frame, "request": {"method": "GET", "url": "blob:null/x"}}));
        let waiting = || { let mut ids: Vec<String> = c.state.borrow().inflight.keys().cloned().collect(); ids.sort(); ids };
        start("1", "main");
        start("2", "isolated");
        start("3", "removed");
        assert_eq!(waiting(), ["1", "2", "3"], "o iframe segura a espera enquanto carrega");
        c.on_event("Page.frameDetached", &json!({"frameId": "isolated", "reason": "swap"}));
        assert_eq!(waiting(), ["1", "3"]);
        c.on_event("Page.frameDetached", &json!({"frameId": "removed", "reason": "remove"}));
        assert_eq!(waiting(), ["1"], "a do quadro principal continua contando");
    }

    #[test]
    fn click_with_stale_ref_asks_for_new_snapshot() {
        let c = ctl(|m, _| match m {
            "Accessibility.getFullAXTree" => Ok(tree()),
            "DOM.getBoxModel" => Err("No node with given id found".into()),
            _ => Ok(json!({})),
        });
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "erro: ref @e1 nao existe (rode snapshot de novo)");
        assert_eq!(text(block_on(c.run("click", &s(&["@e9"])))), "erro: ref @e9 nao existe (rode snapshot de novo)");
        assert!(!methods(&c).contains(&"Input.dispatchMouseEvent".to_string()));
    }

    #[test]
    fn picking_refuses_acting_verbs_without_touching_the_page() {
        let c = ctl(|m, _| Ok(if m == "Accessibility.getFullAXTree" { tree() } else { json!({}) }));
        block_on(c.run("snapshot", &[]));
        c.set_picking(true);
        for verb in ["click", "fill", "hover", "goto"] {
            assert_eq!(text(block_on(c.run(verb, &s(&["@e1", "x"])))), PICKING, "{verb}");
        }
        assert!(!methods(&c).contains(&"Input.dispatchMouseEvent".to_string()), "nada chega à página: viraria a escolha");
        // Ler continua livre.
        assert!(text(block_on(c.run("snapshot", &[]))).contains("@e1"));
        c.set_picking(false);
        assert_ne!(text(block_on(c.run("hover", &s(&["@e1"])))), PICKING);
    }

    #[test]
    fn click_confirms_the_event_arrived() {
        let c = ctl(|m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            // A sonda lida devolve 1 = o evento chegou.
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 1}}),
            _ => json!({}),
        }));
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "ok: click @e1");
        let presses: Vec<Value> = c.page.calls.borrow().iter().filter(|(m, _)| m == "Input.dispatchMouseEvent").map(|(_, p)| p.clone()).collect();
        assert_eq!(presses[0]["type"], "mousePressed");
        assert_eq!((presses[0]["x"].as_i64(), presses[0]["y"].as_i64()), (Some(10), Some(5)));
    }

    #[test]
    fn click_that_never_arrives_is_an_error() {
        let c = ctl(|m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 0}}),
            _ => json!({}),
        }));
        block_on(c.run("snapshot", &[]));
        let said = block_on(c.run("click", &s(&["@e1"])));
        assert_eq!(code(&said), Some("input_not_delivered"));
        assert!(text(said).starts_with("erro: click @e1: o evento nao chegou"));
    }

    /// A recusa leva a causa no código (`APP_CODES` do servidor); o texto continua o mesmo.
    #[test]
    fn refusals_carry_their_code() {
        let c = ctl(|m, p| match m {
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.contains("boom()")) =>
                Ok(json!({"exceptionDetails": {"exception": {"description": "ReferenceError: boom is not defined"}}})),
            "Page.navigate" => Ok(json!({"errorText": "net::ERR_NAME_NOT_RESOLVED"})),
            "Page.captureScreenshot" => Ok(json!({"data": ""})),
            "Page.getNavigationHistory" => Err("Target closed".into()),
            _ => Ok(json!({})),
        });
        let said = |verb: &str, args: &[&str]| { let r = block_on(c.run(verb, &s(args))); (code(&r), text(r)) };
        c.set_paused(true);
        assert_eq!(said("click", &["@e1"]), (Some("browser_paused"), PAUSED.to_owned()));
        c.set_paused(false);
        c.set_picking(true);
        assert_eq!(said("click", &["@e1"]), (Some("browser_picking"), PICKING.to_owned()));
        c.set_picking(false);
        assert_eq!(said("voar", &[]), (Some("unknown_verb"), "erro: verbo desconhecido: voar".to_owned()));
        assert_eq!(said("eval", &["boom()"]), (Some("eval_exception"), "erro: ReferenceError: boom is not defined".to_owned()));
        assert_eq!(said("goto", &["exemplo.invalid"]), (Some("navigation_failed"), "erro: goto http://exemplo.invalid: net::ERR_NAME_NOT_RESOLVED".to_owned()));
        assert_eq!(said("shot", &["/tmp/x.png"]).0, Some("no_frame"));
        assert_eq!(said("back", &[]), (Some("cdp_error"), "erro: Target closed".to_owned()));
        let stuck = Controller::new(fake(|_, _| Ok(json!({})), "Runtime.evaluate"), false);
        let r = block_on(stuck.run("eval", &s(&["1"])));
        assert_eq!((code(&r), text(r)), (Some("eval_timeout"), format!("erro: eval nao respondeu em {WAIT_MS}ms")));
    }

fn finder(p: &Value) -> bool { p["expression"].as_str().is_some_and(|e| e.contains("__hangarTarget")) }

    #[test]
    fn click_by_visible_text_resolves_and_clicks() {
        let c = ctl(|m, p| Ok(match m {
            "Runtime.evaluate" if finder(p) => json!({"result": {"type": "object", "subtype": "node", "objectId": "o9"}}),
            "DOM.describeNode" => json!({"node": {"backendNodeId": 9}}),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 1}}),
            _ => json!({}),
        }));
        assert_eq!(text(block_on(c.run("click", &s(&["Salvar"])))), "ok: click Salvar");
        let described: Vec<Value> = c.page.calls.borrow().iter().filter(|(m, _)| m == "DOM.describeNode").map(|(_, p)| p.clone()).collect();
        assert_eq!(described, vec![json!({"objectId": "o9"})]);
    }

    #[test]
    fn click_by_text_not_found_says_what_is_accepted() {
        let c = ctl(|m, p| Ok(if m == "Runtime.evaluate" && finder(p) { json!({"result": {"type": "string", "value": "nenhum"}}) } else { json!({}) }));
        assert_eq!(text(block_on(c.run("click", &s(&["Salvar"])))),
            "erro: click: nenhum elemento visível com “Salvar” (aceita @eN do snapshot, texto visível ou css=seletor)");
        assert!(!methods(&c).contains(&"Input.dispatchMouseEvent".to_string()));
    }

    #[test]
    fn click_by_text_with_many_matches_lists_them() {
        let c = ctl(|m, p| Ok(if m == "Runtime.evaluate" && finder(p) {
            json!({"result": {"type": "string", "value": "varios:3:button “Salvar”, a “Salvar”, span “Salvar”"}})
        } else { json!({}) }));
        assert_eq!(text(block_on(c.run("click", &s(&["Salvar"])))),
            "erro: click: “Salvar” casa com 3 elementos visíveis (button “Salvar”, a “Salvar”, span “Salvar”): use o @eN do snapshot --refs ou um texto mais exato");
    }

    fn quiet_answer(arm: Value, wait: &'static str) -> Controller<Fake> {
        ctl(move |m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "Runtime.evaluate" => match p["expression"].as_str().unwrap_or("") {
                e if e.starts_with("(typeof window.__hangarSonda") => json!({"result": {"value": 1}}),
                e if e.starts_with("new Promise(r=>{const s=window.__hangarQuiet") => json!({"result": {"value": wait}}),
                e if e.contains("window.__hangarQuiet={") => arm.clone(),
                _ => json!({}),
            },
            _ => json!({}),
        }))
    }

    /// Resposta calada quando assentou: aviso em toda resposta seria lido como problema.
    #[test]
    fn click_says_when_the_page_did_not_settle() {
        let c = quiet_answer(json!({"result": {"value": 1}}), "mudando");
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "ok: click @e1 (a página ainda mudava; para esperar algo, wait --text)");
        let c = quiet_answer(json!({"result": {"value": 1}}), "rede");
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "ok: click @e1 (a página ainda esperava a rede depois de 3 s)");
        let c = quiet_answer(json!({"exceptionDetails": {"exception": {"description": "TypeError: x"}}}), "ok");
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))),
            "ok: click @e1 (não deu para acompanhar a página depois da ação: confira com wait --text ou snapshot)");
    }

    /// A página não pode ficar com `fetch` trocado nem com o observador ligado depois de um clique que falhou.
    #[test]
    fn a_click_that_never_arrives_drops_the_watch() {
        let c = ctl(|m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 0}}),
            _ => json!({}),
        }));
        block_on(c.run("snapshot", &[]));
        assert!(text(block_on(c.run("click", &s(&["@e1"])))).starts_with("erro: click @e1: o evento nao chegou"));
        let dropped = c.page.calls.borrow().iter().any(|(_, p)| p["expression"].as_str() == Some(QUIET_DROP));
        assert!(dropped, "o fetch e o observador da página voltam ao que eram");
    }

    /// Alvo de várias palavras sem aspas é um alvo só: `click Excluir conta` nunca vira `click Excluir`.
    #[test]
    fn a_multi_word_target_is_searched_whole() {
        let c = ctl(|m, p| Ok(if m == "Runtime.evaluate" && finder(p) { json!({"result": {"type": "string", "value": "nenhum"}}) } else { json!({}) }));
        block_on(c.run("click", &s(&["Excluir", "conta"])));
        let asked: Vec<String> = c.page.calls.borrow().iter().filter(|(_, p)| finder(p))
            .map(|(_, p)| p["expression"].as_str().unwrap().to_owned()).collect();
        assert!(asked.iter().all(|e| e.ends_with("(\"Excluir conta\")")), "{asked:?}");
    }

    /// `eval` só de leitura não arma a espera do DOM: em página animada ele voltaria tarde e com aviso falso.
    #[test]
    fn eval_does_not_watch_the_dom() {
        let c = ctl(|_, _| Ok(json!({"result": {"value": 1}})));
        assert_eq!(text(block_on(c.run("eval", &s(&["1"])))), "ok: 1");
        assert!(!c.page.calls.borrow().iter().any(|(_, p)| p["expression"].as_str().is_some_and(|e| e.contains("__hangarQuiet"))));
    }

    /// O js que navega derruba o documento antes de o valor voltar: isso não é falha do eval.
    #[test]
    fn an_eval_that_navigates_is_not_an_error() {
        let c = ctl(|m, _| if m == "Runtime.evaluate" { Err("Execution context was destroyed.".into()) } else { Ok(json!({})) });
        assert_eq!(text(block_on(c.run("eval", &s(&["location.href='/x'"])))), "ok: undefined");
    }

    /// Diálogo aberto no meio do clique corta o verbo antes do `calm`: o verbo seguinte desfaz o que ficou na página.
    #[test]
    fn a_watch_left_by_a_cut_verb_is_dropped_by_the_next_one() {
        let c = quiet_answer(json!({"result": {"value": 1}}), "ok");
        block_on(c.arm_quiet(true));
        block_on(c.run("url", &[]));
        assert!(c.page.calls.borrow().iter().any(|(_, p)| p["expression"].as_str() == Some(QUIET_DROP)));
        assert!(!c.watching.get());
    }

    #[test]
    fn wait_with_fixed_time_points_to_the_signal() {
        let c = ctl(|_, _| Ok(json!({})));
        assert_eq!(text(block_on(c.run("wait", &s(&["3000"])))),
            "ok: wait 3000ms (click, press, goto e reload já esperam a página assentar; para esperar algo, wait --text, --url ou @eN)");
    }

    /// Iframe de outro site o navegador não deixa ler: contar diz ao agente que falta texto ali.
    #[test]
    fn text_reads_iframes_and_tells_the_cross_site_ones() {
        let c = ctl(|m, p| Ok(if m == "Runtime.evaluate" && p["expression"].as_str().is_some_and(|e| e.contains("__hangarText")) {
            json!({"result": {"value": {"t": "topo\ndentro", "cross": 1}}})
        } else { json!({}) }));
        assert_eq!(text(block_on(c.run("text", &[]))), "topo\ndentro\n[1 iframe de outro site fica fora do text: veja com shot]");
    }

    fn is_open_list(p: &Value) -> bool { p["expression"].as_str().is_some_and(|e| e.contains(":open")) }

    #[test]
    fn press_into_an_open_select_list_is_not_an_error() {
        let c = ctl(|m, p| Ok(match m {
            "Runtime.evaluate" if is_open_list(p) => json!({"result": {"value": true}}),
            // A lista nativa consome a tecla: o documento não vê o keydown.
            "Runtime.evaluate" if is_probe_read(p) => json!({"result": {"value": 0}}),
            _ => json!({}),
        }));
        let r = text(block_on(c.run("press", &s(&["ArrowDown"]))));
        assert!(r.starts_with("ok: press ArrowDown"), "{r}");
        assert_eq!(c.page.calls.borrow().iter().filter(|(m, _)| m == "Input.dispatchKeyEvent").count(), 2, "uma tecla, sem repetir");
    }

    #[test]
    fn press_that_never_arrives_without_an_open_list_is_an_error() {
        for (hidden, open) in [(false, false), (true, true)] {
            let c = Controller::new(fake(move |m, p| Ok(match m {
                "Runtime.evaluate" if is_open_list(p) => json!({"result": {"value": open}}),
                "Runtime.evaluate" if is_probe_read(p) => json!({"result": {"value": 0}}),
                _ => json!({}),
            }), ""), false);
            block_on(c.set_hidden(hidden));
            assert!(text(block_on(c.run("press", &s(&["Enter"])))).starts_with("erro: press Enter: o evento nao chegou"), "hidden={hidden} open={open}");
        }
    }

    fn is_probe_read(p: &Value) -> bool { p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) }
    fn is_probe_arm(p: &Value) -> bool { p["expression"].as_str().is_some_and(|e| e.starts_with("(()=>{window.__hangarSonda")) }
    fn boxed() -> Value { json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}) }

    #[test]
    fn click_with_unreadable_probe_is_not_confirmed() {
        let c = ctl(|m, p| match m {
            "Accessibility.getFullAXTree" => Ok(tree()),
            "DOM.getBoxModel" => Ok(boxed()),
            "Runtime.evaluate" if is_probe_read(p) => Err("Internal error".into()),
            _ => Ok(json!({})),
        });
        block_on(c.run("snapshot", &[]));
        assert!(text(block_on(c.run("click", &s(&["@e1"])))).starts_with("erro: click @e1: o evento nao chegou"));
    }

    #[test]
    fn click_that_navigates_away_counts_as_delivered() {
        let c = ctl(|m, p| match m {
            "Accessibility.getFullAXTree" => Ok(tree()),
            "DOM.getBoxModel" => Ok(boxed()),
            "Runtime.evaluate" if is_probe_read(p) => Err("Execution context was destroyed.".into()),
            _ => Ok(json!({})),
        });
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "ok: click @e1");
    }

    #[test]
    fn click_with_unarmed_probe_is_an_error() {
        let c = ctl(|m, p| match m {
            "Accessibility.getFullAXTree" => Ok(tree()),
            "DOM.getBoxModel" => Ok(boxed()),
            "Runtime.evaluate" if is_probe_arm(p) => Err("Cannot find context".into()),
            _ => Ok(json!({})),
        });
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "erro: sonda nao armada: Cannot find context");
        assert!(!methods(&c).contains(&"Input.dispatchMouseEvent".to_string()));
    }

    #[test]
    fn box_model_failure_other_than_missing_node_surfaces() {
        let c = ctl(|m, _| match m {
            "Accessibility.getFullAXTree" => Ok(tree()),
            "DOM.getBoxModel" => Err("Could not compute box model.".into()),
            _ => Ok(json!({})),
        });
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("hover", &s(&["@e1"])))), "erro: @e1: Could not compute box model.");
    }

    #[test]
    fn wait_with_invalid_target_fails_at_once() {
        let c = ctl(|_, _| Ok(json!({})));
        for args in [&["--url"][..], &["--texto", "x"], &["@x1"], &[]] {
            assert_eq!(text(block_on(c.run("wait", &s(args)))),
                format!("erro: wait: alvo invalido: {} (use @eN, --url texto, --text texto, --ready, --idle ou ms; teto com --timeout ms)", args.join(" ")));
        }
        assert!(!methods(&c).contains(&"Runtime.evaluate".to_string()));
    }

    #[test]
    fn type_without_editable_focus_is_refused() {
        let c = ctl(|m, _| Ok(if m == "Runtime.evaluate" { json!({"result": {"value": "button"}}) } else { json!({}) }));
        assert_eq!(text(block_on(c.run("type", &s(&["oi"])))),
            "erro: type: nenhum campo de texto com foco (foco em button) — use fill @eN, ou click no campo antes");
        assert!(!methods(&c).contains(&"Input.insertText".to_string()));
    }

    #[test]
    fn eval_falls_back_to_statements_on_syntax_error() {
        let c = ctl(|m, p| Ok(if m != "Runtime.evaluate" { json!({}) }
            else if p["replMode"] == true { json!({"result": {"value": 2}}) }
            else if p["expression"].as_str().is_some_and(|e| e.starts_with("(async()=>")) { json!({"exceptionDetails": {"exception": {"description": "SyntaxError: Unexpected token 'const'"}}}) }
            else { json!({"result": {}}) }));
        assert_eq!(text(block_on(c.run("eval", &s(&["const a=1; a+1"])))), "ok: 2");
    }

    #[test]
    fn eval_without_value_prints_undefined() {
        let c = ctl(|_, _| Ok(json!({"result": {}})));
        assert_eq!(text(block_on(c.run("eval", &s(&["void 0"])))), "ok: undefined");
    }

    #[test]
    fn console_keeps_the_last_200_and_clears() {
        let c = ctl(|_, _| Ok(json!({})));
        for i in 0..205 { c.on_event("Runtime.consoleAPICalled", &json!({"type": "log", "args": [{"value": i}]})); }
        let out = text(block_on(c.run("console", &[])));
        assert_eq!(out.lines().count(), 200);
        assert!(out.starts_with("log: 5\n"));
        block_on(c.run("console", &s(&["--limpar"])));
        assert_eq!(text(block_on(c.run("console", &[]))), "");
    }

    #[test]
    fn wait_gives_up_with_the_electron_text() {
        let c = ctl(|_, _| Ok(json!({"result": {"value": "http://a/"}})));
        assert_eq!(text(block_on(c.run("wait", &s(&["--url", "/done"])))), "erro: wait --url /done nao aconteceu em 15000ms");
        assert_eq!(text(block_on(c.run("wait", &s(&["300"])))), "ok: wait 300ms");
    }

    #[test]
    fn wait_gives_up_when_the_page_never_answers() {
        let c = Controller::new(fake(|_, _| Ok(json!({})), "Runtime.evaluate"), false);
        assert_eq!(text(block_on(c.run("wait", &s(&["--text", "x"])))), "erro: wait --text x nao aconteceu em 15000ms");
    }

    /// Página que muda quando o clique chega: some o "Salvar", aparecem um campo e um aviso.
    fn changing_page(changes: bool) -> Controller<Fake> {
        let clicked = Cell::new(false);
        ctl(move |m, p| Ok(match m {
            "Input.dispatchMouseEvent" => { clicked.set(true); json!({}) }
            "Accessibility.getFullAXTree" => {
                let node = |id: &str, role: &str, name: &str, backend: i64| json!({"nodeId": id, "role": {"value": role}, "name": {"value": name}, "backendDOMNodeId": backend, "childIds": []});
                let shown = if clicked.get() && changes { vec![node("2", "button", "Abrir", 7), node("4", "textbox", "Nome", 9), node("5", "alert", "Nome obrigatório", 10)] }
                    else { vec![node("2", "button", "Abrir", 7), node("3", "button", "Salvar", 8)] };
                let ids: Vec<Value> = shown.iter().map(|n| n["nodeId"].clone()).collect();
                let mut nodes = vec![json!({"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "x"}, "childIds": ids})];
                nodes.extend(shown);
                json!({"nodes": nodes})
            }
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 1}}),
            _ => json!({}),
        }))
    }

    fn click_showing(c: &Controller<Fake>, changes: bool) -> String {
        block_on(c.run("snapshot", &[]));
        text(block_on(c.run_showing("click", &s(&["@e1"]), None, Some(Left(20_000)), changes)))
    }

    /// A diferença não renumera: as refs do último `snapshot` seguem valendo, e o item novo ganha a seguinte.
    #[test]
    fn a_click_shows_what_it_changed_and_keeps_the_refs() {
        let c = changing_page(true);
        assert_eq!(click_showing(&c, true),
            "ok: click @e1\nmudou:\n+ alert \"Nome obrigatório\"\n+ textbox \"Nome\" [ref=@e3]\n- button \"Salvar\" (era @e2)");
        assert_eq!(c.state.borrow().known_ref(7).as_deref(), Some("@e1"));
        assert_eq!(c.state.borrow().known_ref(9).as_deref(), Some("@e3"));
        let same = click_showing(&changing_page(false), true);
        assert!(same.starts_with("ok: click @e1\n(nada mudou"), "{same}");
    }

    /// Quem não pede a diferença (Jev, print de antes e depois, cliente antigo) recebe a resposta de sempre, sem a
    /// leitura a mais.
    #[test]
    fn without_asking_the_click_answers_as_before() {
        let c = changing_page(true);
        assert_eq!(click_showing(&c, false), "ok: click @e1");
        assert_eq!(methods(&c).iter().filter(|m| *m == "Accessibility.getFullAXTree").count(), 1, "só a do snapshot");
    }

    #[test]
    fn a_page_is_still_when_network_and_dom_stop() {
        assert!(page_still(STILL_MS as i64, STILL_MS, &[]));
        assert!(!page_still(-1, STILL_NET_MS, &[]), "ainda carregando");
        assert!(!page_still(STILL_MS as i64, STILL_MS - 1, &[]), "a rede acabou de responder");
        assert!(!page_still(0, STILL_MS, &[]), "o DOM ainda muda");
        assert!(page_still(0, STILL_NET_MS, &[]), "relógio ou carrossel não segura");
        assert!(!page_still(STILL_MS as i64, STILL_NET_MS, &[LONG_POLL_MS + 1, 100]), "uma requisição nova ainda corre");
        assert!(page_still(STILL_MS as i64, STILL_NET_MS, &[LONG_POLL_MS + 1]), "consulta longa não segura");
    }

    /// Não assentar não é erro: a página está aberta, e a nota diz o que faltou.
    #[test]
    fn wait_ready_answers_the_address_even_when_the_page_never_settles() {
        let c = ctl(|_, p| Ok(match p["expression"].as_str().unwrap_or("") {
            e if e.starts_with("/*__hangarStill*/") => json!({"result": {"value": -1}}),
            "location.href" => json!({"result": {"value": "http://a/"}}),
            _ => json!({}),
        }));
        let said = text(block_on(c.run("wait", &s(&["--ready"]))));
        assert!(said.starts_with("ok: wait --ready http://a/ (a página ainda carregava"), "{said}");
        assert!(c.page.calls.borrow().iter().any(|(_, p)| p["expression"].as_str() == Some(QUIET_DROP)), "o observador sai da página");
    }

    /// Página com um e-mail (backend 7), uma senha (8) e um botão (9); `scope` é o que o recorte pedido acha.
    fn form_page(scope: Value) -> Controller<Fake> {
        ctl(move |m, p| Ok(match m {
            "Accessibility.getFullAXTree" => json!({"nodes": [
                {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "x"}, "childIds": ["2", "3", "4"]},
                {"nodeId": "2", "role": {"value": "textbox"}, "name": {"value": "E-mail"}, "backendDOMNodeId": 7, "childIds": []},
                {"nodeId": "3", "role": {"value": "textbox"}, "name": {"value": "Senha"}, "backendDOMNodeId": 8, "childIds": []},
                {"nodeId": "4", "role": {"value": "button"}, "name": {"value": "Entrar"}, "backendDOMNodeId": 9, "childIds": []}]}),
            "DOM.resolveNode" => json!({"object": {"objectId": format!("o{}", p["backendNodeId"])}}),
            "Runtime.callFunctionOn" => json!({"result": {"value": p["arguments"].as_array().unwrap().iter().filter_map(|a| a["objectId"].as_str())
                .map(|o| if o == "o7" { json!({"type": "email", "required": true, "value": ""}) } else { json!({"type": "password", "secret": true, "filled": true}) })
                .collect::<Vec<_>>()}}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("/*__hangarForm*/")) => json!({"result": {"value": scope}}),
            _ => json!({}),
        }))
    }

    #[test]
    fn form_lists_the_fields_and_never_the_password() {
        let c = form_page(json!({"found": true, "files": 0, "frames": 1}));
        let said = text(block_on(c.run("form", &[])));
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines[..2], ["- textbox \"E-mail\" [ref=@e1] type=email [required] value=\"\"", "- textbox \"Senha\" [ref=@e2] type=password [preenchido]"]);
        assert!(lines.len() == 3 && lines[2].contains("iframe"), "o botão não é campo e o iframe é avisado: {said}");
        assert_eq!(c.state.borrow().refs.get("@e2"), Some(&8), "a ref do form serve ao fill");
        assert!(methods(&c).contains(&"Runtime.releaseObjectGroup".to_string()), "a página não guarda os elementos lidos");
        let missing = block_on(form_page(json!({"found": false, "files": 0, "frames": 0})).run("form", &s(&["#nada"])));
        assert_eq!(code(&missing), Some("target_missing"));
    }

    fn query_page(said: Value) -> Controller<Fake> {
        ctl(move |_, p| Ok(if p["expression"].as_str().is_some_and(|e| e.starts_with("/*__hangarQuery*/")) { json!({"result": {"value": said}}) } else { json!({}) }))
    }

    #[test]
    fn query_answers_one_json_per_row_and_says_what_was_left_out() {
        let c = query_page(json!({"rows": [r#"{"Nome":"Ana"}"#], "shown": 4, "hidden": 0, "matched": 1, "frames": 0}));
        let said = text(block_on(c.run("query", &s(&["css=#t", "--fields", "Nome=td", "--limit", "1"]))));
        assert!(said.starts_with("{\"Nome\":\"Ana\"}\n[1 de 4 linhas"), "{said}");
        let asked = c.page.calls.borrow().iter().find_map(|(_, p)| p["expression"].as_str().filter(|e| e.starts_with("/*__hangarQuery*/")).map(str::to_owned)).unwrap();
        let args: Value = serde_json::from_str(&format!("[{}]", asked.rsplit_once("})(").unwrap().1.trim_end_matches(')'))).unwrap();
        assert_eq!(args, json!(["#t", [{"name": "Nome", "selector": "td", "attribute": ""}], 1]));
    }

    #[test]
    fn query_takes_quoted_fields_and_says_how_many_columns_were_cut() {
        let ask = query_args(&s(&[".item", "--fields", "\"titulo=h2 a,url=a@href\""])).ok().unwrap();
        assert_eq!(ask.fields, json!([{"name": "titulo", "selector": "h2 a", "attribute": ""}, {"name": "url", "selector": "a", "attribute": "href"}]));
        assert_eq!(query_args(&s(&["\"table.lista", "tr\""])).ok().unwrap().selector, "table.lista tr");
        let c = query_page(json!({"rows": ["{}"], "cut": 4, "shown": 1, "hidden": 0, "matched": 1, "frames": 0}));
        assert!(text(block_on(c.run("query", &s(&["table"])))).contains("[4 colunas ficaram fora"));
    }

    /// O olho de "mostrar senha" troca o tipo do campo: nem a árvore nem a diferença passam a mostrar o valor.
    #[test]
    fn a_password_shown_by_the_page_stays_hidden() {
        let shown = Cell::new(false);
        let c = ctl(move |m, _| Ok(match m {
            "Accessibility.getFullAXTree" => {
                let value = if shown.replace(true) { "hunter2" } else { "•••••••" };
                json!({"nodes": [
                    {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "x"}, "childIds": ["2"]},
                    {"nodeId": "2", "role": {"value": "textbox"}, "name": {"value": "Senha"}, "value": {"type": "string", "value": value}, "backendDOMNodeId": 8, "childIds": ["3"]},
                    {"nodeId": "3", "role": {"value": "StaticText"}, "name": {"value": value}, "childIds": []}]})
            }
            _ => json!({}),
        }));
        let before = text(block_on(c.run("snapshot", &[])));
        assert!(before.contains("textbox \"Senha\""), "{before}");
        assert_eq!(text(block_on(c.run("snapshot", &[]))), before);
    }

    #[test]
    fn an_old_long_poll_does_not_hold_the_idle_wait() {
        assert!(!holds_idle(LONG_POLL_MS + 1, true), "já corria antes da espera");
        assert!(holds_idle(LONG_POLL_MS + 1, false), "consulta lenta que saiu durante a espera");
        assert!(!holds_idle(IDLE_LONG_MS + 1, false));
    }

    /// O campo do cofre vai como objeto: a página o reconhece mesmo depois de trocar `password` por `text`.
    #[test]
    fn query_tells_the_page_which_fields_the_vault_filled() {
        let c = ctl(|m, _| Ok(match m {
            "DOM.resolveNode" => json!({"object": {"objectId": "o8"}}),
            "Runtime.callFunctionOn" => json!({"result": {"value": {"rows": [r#"{"text":"••••"}"#], "shown": 1, "hidden": 0, "matched": 1, "frames": 1}}}),
            _ => json!({}),
        }));
        c.state.borrow_mut().marked.insert(8);
        let said = text(block_on(c.run("query", &s(&["input"]))));
        assert!(said.starts_with("{\"text\":\"••••\"}") && said.contains("iframe"), "{said}");
        let calls = c.page.calls.borrow();
        let asked = &calls.iter().find(|(m, _)| m == "Runtime.callFunctionOn").unwrap().1;
        assert_eq!(asked["arguments"][3], json!({"objectId": "o8"}));
    }

    #[test]
    fn network_addresses_hide_credentials_and_keep_the_rest() {
        assert_eq!(without_credentials("https://a/cb?code=abc&page=2#access_token=xyz&x=1"), format!("https://a/cb?code={MASK}&page=2#access_token={MASK}&x=1"));
        assert_eq!(without_credentials("https://a/b?%74oken=abc"), format!("https://a/b?%74oken={MASK}"));
        assert_eq!(without_credentials("https://a/l?back=https%3A%2F%2Fa%2Fcb%3Ftoken%3Dabc&next=%2Fx%3Fpage%3D2"), format!("https://a/l?back={MASK}&next=%2Fx%3Fpage%3D2"));
        assert_eq!(without_credentials("https://a/b?postcode=1&q="), "https://a/b?postcode=1&q=");
    }

    #[test]
    fn waiting_for_an_unknown_ref_is_refused_and_keeps_the_others() {
        let c = changing_page(false);
        block_on(c.run("snapshot", &[]));
        assert_eq!(code(&block_on(c.run("wait", &s(&["@e9"])))), Some("ref_invalid"));
        assert_eq!(c.state.borrow().known_ref(7).as_deref(), Some("@e1"));
        assert_eq!(text(block_on(c.run("wait", &s(&["@e1"])))), "ok: wait @e1");
    }

    #[test]
    fn query_refusals_carry_their_code() {
        let none = json!({"rows": [], "shown": 0, "hidden": 0, "matched": 0, "frames": 0});
        assert_eq!(code(&block_on(query_page(none.clone()).run("query", &s(&["#nada"])))), Some("target_missing"));
        assert_eq!(code(&block_on(query_page(json!({"error": "seletor css invalido: x"})).run("query", &s(&["###"])))), Some("invalid_verb_args"));
        for args in [&[][..], &["tr", "--limit", "0"], &["tr", "--limit", "9999"], &["tr", "--fields", ""], &["tr", "--fields", "t=h2", "a"]] {
            assert_eq!(code(&block_on(query_page(none.clone()).run("query", &s(args)))), Some("invalid_verb_args"), "{args:?}");
        }
    }

    #[test]
    fn hidden_desktop_uses_fixed_viewport() {
        let c = ctl(|_, _| Ok(json!({})));
        block_on(c.set_hidden(true));
        let last = c.page.calls.borrow().iter().rev().find(|(m, _)| m == "Emulation.setDeviceMetricsOverride").cloned();
        assert_eq!(last.map(|(_, p)| (p["width"].clone(), p["height"].clone())), Some((json!(1280), json!(800))));
        block_on(c.set_hidden(false));
        assert_eq!(methods(&c).last().map(String::as_str), Some("Emulation.clearDeviceMetricsOverride"));
    }

    #[test]
    fn visible_desktop_draws_at_the_window_scale_and_custom_layout_stays_exact() {
        let c = ctl(|_, _| Ok(json!({})));
        block_on(c.set_scale(1.25));
        let last = |c: &Controller<Fake>| c.page.calls.borrow().iter().rev().find(|(m, _)| m == "Emulation.setDeviceMetricsOverride").cloned().map(|(_, p)| p);
        assert_eq!(last(&c), Some(json!({"width": 0, "height": 0, "deviceScaleFactor": 1.25, "mobile": false})));
        block_on(c.run("layout", &s(&["1280", "800"])));
        assert_eq!(last(&c), Some(json!({"width": 1280, "height": 800, "deviceScaleFactor": 1.0, "mobile": false})));
    }

    /// Escondida → à vista → painel cresce (barra lateral recolhida) → controlador reaplica: a página termina no
    /// tamanho e na densidade do painel, nunca limpa nem nos 1280×800 da escondida.
    #[test]
    fn visible_desktop_keeps_the_panel_size_and_a_requested_layout_holds_it() {
        let c = ctl(|_, _| Ok(json!({})));
        let last = |c: &Controller<Fake>| c.page.calls.borrow().iter().rev()
            .find(|(m, _)| m.starts_with("Emulation.") && m.ends_with("DeviceMetricsOverride")).cloned();
        let panel = |w: u32, h: u32| Some(("Emulation.setDeviceMetricsOverride".to_owned(),
            json!({"width": w, "height": h, "deviceScaleFactor": 1.25, "mobile": false})));
        block_on(c.set_hidden(true));
        c.page.panel.set(Some((1076, 729, 1.25)));
        block_on(c.set_hidden(false));
        assert_eq!(last(&c), panel(1076, 729));
        c.page.panel.set(Some((1400, 729, 1.25)));
        block_on(c.set_scale(1.25));
        assert_eq!(last(&c), panel(1400, 729));
        block_on(c.run("layout", &s(&["800", "600"])));
        assert!(c.page.held.get(), "layout pedido manda no tamanho");
        block_on(c.run("layout", &s(&["desktop"])));
        assert!(!c.page.held.get());
        assert_eq!(last(&c), panel(1400, 729));
    }

    #[test]
    fn late_hidden_request_never_overrides_a_newer_one() {
        let c = ctl(|_, _| Ok(json!({})));
        let busy = block_on(c.turn.lock());
        let waker = futures::task::noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        let (mut hide, mut show) = (Box::pin(c.set_hidden(true)), Box::pin(c.set_hidden(false)));
        assert!(hide.as_mut().poll(&mut cx).is_pending() && show.as_mut().poll(&mut cx).is_pending());
        drop(busy);
        // O pedido antigo pega o `turn` por último e ainda assim aplica o mais novo (visível).
        block_on(show);
        block_on(hide);
        assert!(!c.state.borrow().hidden);
        assert_eq!(methods(&c).last().map(String::as_str), Some("Emulation.clearDeviceMetricsOverride"));
    }

    #[test]
    fn start_applies_the_panel_shown_while_it_was_starting() {
        let c = Controller::new(fake(|_, _| Ok(json!({})), ""), true);
        let start = c.start();
        block_on(c.set_hidden(false));
        block_on(start);
        assert!(!c.state.borrow().hidden);
        assert_eq!(methods(&c).last().map(String::as_str), Some("Emulation.clearDeviceMetricsOverride"));
    }

    #[test]
    fn layout_and_theme_answer_like_electron() {
        let c = ctl(|_, _| Ok(json!({})));
        assert_eq!(text(block_on(c.run("layout", &[]))), "layout: desktop");
        assert_eq!(text(block_on(c.run("layout", &s(&["390", "844"])))), "layout: 390x844");
        assert_eq!(text(block_on(c.run("tema", &s(&["escuro"])))), "tema: escuro");
        assert_eq!(text(block_on(c.run("tema", &s(&["roxo"])))), "erro: tema desconhecido: roxo");
    }

    #[test]
    fn navigation_drops_refs() {
        let c = ctl(|m, _| Ok(if m == "Accessibility.getFullAXTree" { tree() } else { json!({}) }));
        block_on(c.run("snapshot", &[]));
        c.on_event("Page.frameNavigated", &json!({"frame": {"id": "main"}}));
        assert_eq!(text(block_on(c.run("hover", &s(&["@e1"])))), "erro: ref @e1 nao existe (rode snapshot de novo)");
    }

    #[test]
    fn runs_are_serialized() {
        let c = ctl(|_, p| Ok(match p["expression"].as_str().unwrap_or("") {
            e if e.contains("__hangarText") => json!({"result": {"value": {"t": "x", "cross": 0}}}),
            e if e.contains("__hangarQuiet") => json!({}),
            _ => json!({"result": {"value": "x"}}),
        }));
        let (a, b) = block_on(futures::future::join(c.run("eval", &s(&["1"])), c.run("text", &[])));
        assert_eq!((text(a), text(b)), ("ok: \"x\"".into(), "x".into()));
        let read: Vec<bool> = c.page.calls.borrow().iter().filter(|(m, _)| m == "Runtime.evaluate")
            .map(|(_, p)| p["expression"].as_str().is_some_and(|e| e.contains("__hangarText"))).collect();
        assert_eq!(read.iter().filter(|r| **r).count(), 1);
        assert_eq!(read.last(), Some(&true), "o text só começa depois do eval inteiro");
    }

    /// Página com o clique preso no CDP: o verbo seguinte precisa da vez de volta.
    fn stuck_click() -> Controller<Fake> {
        Controller::new(fake(|m, _| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.getBoxModel" => boxed(),
            "Page.getNavigationHistory" => json!({"currentIndex": 0, "entries": [{"url": "http://a/"}]}),
            _ => json!({}),
        }), "Input.dispatchMouseEvent"), false)
    }

    #[test]
    fn a_stuck_click_releases_the_turn_and_names_the_method() {
        let c = stuck_click();
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "erro: click não respondeu em 20000 ms (preso em Input.dispatchMouseEvent)");
        assert!(!c.busy(), "a vez voltou");
        assert_eq!(text(block_on(c.run("url", &[]))), "ok: \"http://a/\"");
    }

    /// Prazo com o que resta já decidido: o teste não depende do relógio.
    struct Left(u64);
    impl Deadline for Left { fn left_ms(&self) -> u64 { self.0 } }

    /// Cada recusa sai com o código da causa, decidido onde nasceu: é ele que vai no cabeçalho do `/cmd`.
    #[test]
    fn refusals_carry_the_code_of_their_cause() {
        let c = stuck_click();
        block_on(c.run("snapshot", &[]));
        assert_eq!(code(&block_on(c.run("hover", &s(&["@e9"])))), Some("ref_invalid"));
        assert_eq!(code(&block_on(c.run("click", &s(&["@e1"])))), Some("verb_unconfirmed"));
        assert_eq!(code(&block_on(c.run("url", &[]))), None, "resposta boa não leva código");
        c.set_dialog(Some(("confirm".into(), "Excluir?".into(), String::new())));
        assert_eq!(code(&block_on(c.run("click", &s(&["@e1"])))), Some("dialog_open"));

        let missing = ctl(|m, p| Ok(if m == "Runtime.evaluate" && finder(p) { json!({"result": {"type": "string", "value": "nenhum"}}) } else { json!({}) }));
        assert_eq!(code(&block_on(missing.run("click", &s(&["Salvar"])))), Some("target_missing"));
        let many = ctl(|m, p| Ok(if m == "Runtime.evaluate" && finder(p) { json!({"result": {"type": "string", "value": "varios:2:a, b"}}) } else { json!({}) }));
        assert_eq!(code(&block_on(many.run("hover", &s(&["Salvar"])))), Some("target_ambiguous"));
        let waiting = ctl(|_, _| Ok(json!({"result": {"value": "http://a/"}})));
        assert_eq!(code(&block_on(waiting.run("wait", &s(&["--url", "/done"])))), Some("wait_timeout"));
        assert_eq!(code(&block_on(waiting.run("goto", &s(&["http://b/"])))), Some("wait_timeout"), "carga que não termina");
        assert_eq!(code(&block_on(waiting.run("dialog", &s(&["accept"])))), Some("dialog_missing"));
        assert_eq!(code(&block_on(waiting.run("tema", &s(&["neon"])))), Some("invalid_verb_args"));
        assert_eq!(code(&block_on(waiting.run("goto", &s(&[""])))), Some("invalid_verb_args"));
        assert_eq!(code(&block_on(waiting.run("upload", &[]))), Some("invalid_verb_args"));
        let non_editable = ctl(|m, _| Ok(if m == "Runtime.evaluate" { json!({"result": {"type": "string", "value": "BODY"}}) } else { json!({}) }));
        assert_eq!(code(&block_on(non_editable.run("type", &s(&["oi"])))), Some("focus_not_editable"));
    }

    #[test]
    fn a_cdp_error_after_the_browser_left_is_cdp_closed() {
        let c = ctl(|_, _| Err("chromium_exited: o Chromium fechou".into()));
        assert_eq!(code(&block_on(c.run("text", &[]))), Some("cdp_error"), "erro da página com o navegador vivo não é queda");
        c.set_dialog(Some(("confirm".into(), "Sair?".into(), String::new())));
        c.on_dialog_answer(|_, _, done| { let _ = done.send(Err("canal fechou".into())); });
        assert_eq!(code(&block_on(c.run("dialog", &s(&["accept"])))), Some("cdp_error"));
        c.page.gone.set(true);
        assert_eq!(code(&block_on(c.run("dialog", &s(&["accept"])))), Some("cdp_closed"));
        c.set_dialog(None);
        assert_eq!(code(&block_on(c.run("text", &[]))), Some("cdp_closed"));
    }

    /// O teto que a resposta do verbo cortado cita (`… em N ms …`).
    fn ceiling_in(said: &str) -> u64 {
        said.split(" em ").nth(1).and_then(|rest| rest.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{said}"))
    }

    #[test]
    fn a_shorter_deadline_bounds_the_verb_below_it() {
        let c = stuck_click();
        block_on(c.run("snapshot", &[]));
        let said = text(block_on(c.run_until("click", &s(&["@e1"]), None, Some(Left(8000)))));
        assert!(said.starts_with("erro: click não respondeu em ") && said.ends_with("(preso em Input.dispatchMouseEvent)"), "{said}");
        assert!((5000..=6000).contains(&ceiling_in(&said)), "{said}");
        assert_eq!(verb_ceiling("click", &s(&["@e1"]), Some(8000)), Some(6000));
        // Prazo curto: a folga é no máximo um quarto dele.
        assert_eq!(verb_ceiling("click", &s(&["@e1"]), Some(2000)), Some(1500));
    }

    /// O prazo conta da chegada do pedido: o que passou antes de o verbo pegar a vez sai do teto dele.
    #[test]
    fn the_ceiling_uses_only_what_is_left_of_the_deadline() {
        let c = stuck_click();
        block_on(c.run("snapshot", &[]));
        // 50 ms dos 8 s já passaram na fila.
        let said = text(block_on(c.run_until("click", &s(&["@e1"]), None, Some(Left(7950)))));
        assert!((4000..6000).contains(&ceiling_in(&said)), "{said}");
    }

    /// Verbo na fila atrás de um preso, com o prazo de quem pediu vencido ao pegar a vez: recusa sem tocar a página.
    #[test]
    fn a_verb_whose_deadline_expired_in_the_queue_never_touches_the_page() {
        let c = stuck_click();
        block_on(c.run("snapshot", &[]));
        let (first, second) = block_on(futures::future::join(c.run("click", &s(&["@e1"])),
            c.run_until("click", &s(&["@e1"]), None, Some(Left(0)))));
        assert!(text(first).starts_with("erro: click não respondeu"));
        assert_eq!(code(&second), Some("queue_deadline"));
        assert_eq!(text(second), "erro: click não começou: o prazo de quem pediu venceu na fila");
        let input = c.page.calls.borrow().iter().filter(|(m, _)| m.starts_with("Input.")).count();
        assert_eq!(input, 2, "só o botão apertado e solto pelo primeiro");
        assert!(!c.busy());
    }

    #[test]
    fn wait_keeps_its_own_ceiling_above_the_default() {
        let c = Controller::new(fake(|_, _| Ok(json!({})), "Network.enable"), false);
        assert_eq!(text(block_on(c.run("wait", &s(&["--idle", "--timeout", "30000"])))), "erro: wait não respondeu em 32000 ms (preso em Network.enable)");
        // O prazo de quem espera continua mandando.
        assert_eq!(verb_ceiling("wait", &s(&["--idle", "--timeout", "30000"]), Some(10_000)), Some(8000));
        let said = text(block_on(c.run_until("wait", &s(&["--idle", "--timeout", "30000"]), None, Some(Left(10_000)))));
        assert!((7000..=8000).contains(&ceiling_in(&said)) && said.ends_with("(preso em Network.enable)"), "{said}");
        assert_eq!(verb_ceiling("wait", &s(&["30000"]), None), Some(32_000), "a pausa em ms é o teto dela");
        assert_eq!(verb_ceiling("click", &s(&["@e1"]), None), Some(VERB_MS));
    }

    /// A navegação fica com o limite que já tinha (o carregamento): o teto padrão não a encurta; o prazo de quem
    /// espera continua mandando.
    #[test]
    fn navigation_keeps_its_own_bound_and_only_the_deadline_caps_it() {
        for verb in ["goto", "back", "reload"] {
            assert_eq!(verb_ceiling(verb, &s(&["http://a/"]), None), None, "{verb}");
            assert_eq!(verb_ceiling(verb, &s(&["http://a/"]), Some(45_000)), Some(43_000), "{verb}");
        }
        let c = Controller::new(fake(|_, _| Ok(json!({})), "Page.navigate"), false);
        let said = text(block_on(c.run_until("goto", &s(&["http://a/"]), None, Some(Left(8000)))));
        assert!(said.starts_with("erro: goto não respondeu em ") && (5000..=6000).contains(&ceiling_in(&said)), "{said}");
    }

    /// Clique cortado com o botão apertado: o `mouseReleased` sai no mesmo ponto, e o próximo verbo não herda o botão.
    #[test]
    fn a_click_cut_with_the_button_down_releases_it() {
        let c = stuck_click();
        block_on(c.run("snapshot", &[]));
        assert!(text(block_on(c.run("click", &s(&["@e1"])))).starts_with("erro: click não respondeu"));
        let mouse: Vec<Value> = c.page.calls.borrow().iter().filter(|(m, _)| m == "Input.dispatchMouseEvent").map(|(_, p)| p.clone()).collect();
        let kinds: Vec<&str> = mouse.iter().map(|p| p["type"].as_str().unwrap_or_default()).collect();
        assert_eq!(kinds, ["mousePressed", "mouseReleased"]);
        assert_eq!((&mouse[1]["x"], &mouse[1]["y"]), (&mouse[0]["x"], &mouse[0]["y"]));
        // A soltura já saiu: não sobra para o teto do verbo seguinte.
        assert!(c.pressed.borrow().is_none());
    }

    /// `fill-secret` cortado depois de mandar o valor: a resposta diz que ele pode ter entrado, sem o valor; cortado
    /// antes, é a falha de sempre.
    #[test]
    fn a_fill_secret_cut_after_typing_says_the_value_may_be_in() {
        let c = Controller::new(fake(|m, p| Ok(login_answer("senha", m, p)), FILL_SECRET), false);
        let said = fill_secret(&c, "password");
        assert_eq!(said, "erro: erro_cofre_incerto: fill-secret não confirmou em 20000 ms; o valor pode ter sido digitado (preso em Runtime.callFunctionOn)");
        let c = Controller::new(fake(|m, p| Ok(login_answer("senha", m, p)), "DOM.resolveNode"), false);
        assert_eq!(fill_secret(&c, "password"), "erro: fill-secret não respondeu em 20000 ms (preso em DOM.resolveNode)");
        assert!(!typed_secret(&c));
    }

    /// `type` e `fill` cortados depois de mandar o texto: a resposta diz que ele pode ter entrado; cortado antes de
    /// digitar, é a falha de sempre.
    #[test]
    fn text_cut_after_it_was_sent_says_it_may_be_in() {
        let c = Controller::new(fake(|m, p| Ok(login_answer("campo", m, p)), "Input.insertText"), false);
        assert_eq!(text(block_on(c.run("type", &s(&["abc"])))), "erro: type não confirmou em 20000 ms; o texto pode ter sido aplicado (preso em Input.insertText)");
        block_on(c.run("snapshot", &[]));
        assert_eq!(text(block_on(c.run("fill", &s(&["@e1", "abc"])))), "erro: fill não confirmou em 20000 ms; o texto pode ter sido aplicado (preso em Input.insertText)");
        let c = Controller::new(fake(|m, p| Ok(login_answer("campo", m, p)), "Runtime.evaluate"), false);
        assert_eq!(text(block_on(c.run("type", &s(&["abc"])))), "erro: type não respondeu em 20000 ms (preso em Runtime.evaluate)");
    }

    /// `press` cortado com a tecla apertada: a resposta diz que ela pode ter sido aplicada, e o `keyUp` sai na hora,
    /// para o verbo seguinte não herdar a tecla.
    #[test]
    fn a_press_cut_with_the_key_down_says_so_and_releases_it() {
        let c = Controller::new(fake(|_, _| Ok(json!({})), "Input.dispatchKeyEvent"), false);
        assert_eq!(text(block_on(c.run("press", &s(&["Enter"])))), "erro: press não confirmou em 20000 ms; a tecla pode ter sido aplicada (preso em Input.dispatchKeyEvent)");
        let keys: Vec<Value> = c.page.calls.borrow().iter().filter(|(m, _)| m == "Input.dispatchKeyEvent").map(|(_, p)| p.clone()).collect();
        let kinds: Vec<&str> = keys.iter().map(|p| p["type"].as_str().unwrap_or_default()).collect();
        assert_eq!(kinds, ["keyDown", "keyUp"]);
        assert_eq!(keys[1]["key"], keys[0]["key"]);
        assert!(keys[1].get("text").is_none(), "a soltura não digita de novo");
        assert!(c.pressed.borrow().is_none());
        // Cortado antes da tecla: a falha de sempre.
        let c = Controller::new(fake(|_, _| Ok(json!({})), "Runtime.evaluate"), false);
        assert_eq!(text(block_on(c.run("press", &s(&["Enter"])))), "erro: press não respondeu em 20000 ms (preso em Runtime.evaluate)");
    }

    #[test]
    fn a_stuck_layout_from_the_panel_never_keeps_the_turn() {
        let c = Controller::new(fake(|m, _| Ok(if m == "Page.getNavigationHistory" { json!({"currentIndex": 0, "entries": [{"url": "http://a/"}]}) } else { json!({}) }),
            "Emulation.setTouchEmulationEnabled"), false);
        block_on(c.set_hidden(true));
        assert_eq!(text(block_on(c.run("url", &[]))), "ok: \"http://a/\"");
    }

    #[test]
    fn unknown_verbs_are_refused() {
        let c = ctl(|_, _| Ok(json!({})));
        assert_eq!(text(block_on(c.run("voar", &[]))), "erro: verbo desconhecido: voar");
    }

    #[test]
    fn upload_args_tell_the_target_from_the_files() {
        assert_eq!(upload_args(&s(&["@e1", "/tmp/a.mp4", "/tmp/b.png"])), Ok((Some("@e1".into()), s(&["/tmp/a.mp4", "/tmp/b.png"]))));
        assert_eq!(upload_args(&s(&["Carregar do computador", "~/v.mp4"])), Ok((Some("Carregar do computador".into()), s(&["~/v.mp4"]))));
        // Sem alvo: o primeiro já é caminho, e vale o seletor que a página abriu.
        assert_eq!(upload_args(&s(&["/tmp/a.mp4"])), Ok((None, s(&["/tmp/a.mp4"]))));
        assert_eq!(upload_args(&s(&["C:\\Users\\a.mp4"])), Ok((None, s(&["C:\\Users\\a.mp4"]))));
        assert!(upload_args(&s(&["@e1"])).is_err(), "alvo sem arquivo");
        assert!(upload_args(&s(&["css=#f"])).is_err(), "alvo sem arquivo");
        assert_eq!(upload_args(&s(&["out/demo.mp4"])), Ok((None, s(&["out/demo.mp4"]))), "um argumento só é arquivo");
        assert!(upload_args(&[]).is_err());
    }

    /// Página com um alvo `@e1` (backend 7) que é `node` (`INPUT` com atributos, ou um botão).
    fn upload_page(node: Value, chooser: Option<Value>) -> std::rc::Rc<Controller<Fake>> { upload_page_pausing(node, chooser, false) }

    /// `pause_on_arm`: a pessoa pausa enquanto o verbo arma a espera da página, logo antes de entregar.
    fn upload_page_pausing(node: Value, chooser: Option<Value>, pause_on_arm: bool) -> std::rc::Rc<Controller<Fake>> {
        let me: std::rc::Rc<RefCell<std::rc::Weak<Controller<Fake>>>> = std::rc::Rc::default();
        let weak = me.clone();
        let pause_once = Cell::new(pause_on_arm);
        let c = std::rc::Rc::new(ctl(move |m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.describeNode" => json!({"node": node}),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            // O clique no botão faz a página abrir o seletor, como o `input.click()` do "Carregar do computador".
            "Input.dispatchMouseEvent" if p["type"] == "mousePressed" => {
                if let (Some(event), Some(c)) = (&chooser, weak.borrow().upgrade()) { c.on_event("Page.fileChooserOpened", event); }
                json!({})
            }
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 1}}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with(QUIET_ARM)) && pause_once.replace(false) => {
                if let Some(c) = weak.borrow().upgrade() { c.set_paused(true); }
                json!({})
            }
            _ => json!({}),
        })));
        *me.borrow_mut() = std::rc::Rc::downgrade(&c);
        block_on(c.run("snapshot", &[]));
        c
    }

    #[test]
    fn a_pause_while_the_upload_waits_sends_nothing_and_keeps_the_chooser() {
        let opened = json!({"frameId": "f", "mode": "selectSingle", "backendNodeId": 9});
        let c = upload_page_pausing(json!({"nodeName": "BUTTON", "attributes": []}), Some(opened), true);
        c.on_event("Page.fileChooserOpened", &json!({"frameId": "f", "mode": "selectSingle", "backendNodeId": 9}));
        assert_eq!(text(block_on(c.run("upload", &s(&["/tmp/a"])))), PAUSED);
        assert!(files_set(&c).is_empty(), "pausado, nada vai à página");
        c.set_paused(false);
        assert_eq!(text(block_on(c.run("upload", &s(&["/tmp/a"])))), "ok: upload a", "o seletor continuou aberto para a próxima");
    }

    /// Fora do Linux o `upload` liga a interceptação só enquanto age; cortado no clique, o verbo seguinte a desliga.
    #[test]
    fn an_upload_cut_mid_click_gives_the_chooser_back_on_the_next_verb() {
        let c = Controller::new(fake(|m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.describeNode" => json!({"node": {"nodeName": "BUTTON", "attributes": []}}),
            "DOM.getBoxModel" => json!({"model": {"content": [0, 0, 20, 0, 20, 10, 0, 10]}}),
            "Page.getNavigationHistory" => json!({"currentIndex": 0, "entries": [{"url": "http://a/"}]}),
            "Runtime.evaluate" if p["expression"].as_str().is_some_and(|e| e.starts_with("(typeof window.__hangarSonda")) => json!({"result": {"value": 1}}),
            _ => json!({}),
        }), "Input.dispatchMouseEvent"), false);
        c.intercept_always.set(false);
        block_on(c.run("snapshot", &[]));
        assert!(text(block_on(c.run("upload", &s(&["@e1", "/tmp/a"])))).starts_with("erro: upload não respondeu"));
        block_on(c.run("url", &[]));
        let intercept: Vec<Value> = c.page.calls.borrow().iter().filter(|(m, _)| m == "Page.setInterceptFileChooserDialog").map(|(_, p)| p["enabled"].clone()).collect();
        assert_eq!(intercept, [json!(true), json!(false)]);
    }

    fn files_set(c: &Controller<Fake>) -> Vec<Value> {
        c.page.calls.borrow().iter().filter(|(m, _)| m == "DOM.setFileInputFiles").map(|(_, p)| p.clone()).collect()
    }

    #[test]
    fn upload_into_a_file_input_sends_only_the_paths() {
        let c = upload_page(json!({"nodeName": "INPUT", "attributes": ["type", "file", "multiple", ""]}), None);
        assert_eq!(text(block_on(c.run("upload", &s(&["@e1", "/tmp/a.mp4", "/tmp/b.png"])))), "ok: upload a.mp4, b.png");
        assert_eq!(files_set(&c), [json!({"files": ["/tmp/a.mp4", "/tmp/b.png"], "backendNodeId": 7})]);
        assert!(!methods(&c).iter().any(|m| m == "Input.dispatchMouseEvent"), "campo de arquivo não precisa de clique");
    }

    #[test]
    fn upload_through_a_button_fills_the_chooser_it_opened() {
        let opened = json!({"frameId": "f", "mode": "selectSingle", "backendNodeId": 9});
        let c = upload_page(json!({"nodeName": "BUTTON", "attributes": []}), Some(opened));
        assert_eq!(text(block_on(c.run("upload", &s(&["@e1", "/tmp/a.mp4"])))), "ok: upload a.mp4");
        assert_eq!(files_set(&c), [json!({"files": ["/tmp/a.mp4"], "backendNodeId": 9})]);
        assert!(methods(&c).iter().any(|m| m == "Page.setInterceptFileChooserDialog"));
        assert!(!c.awaits_chooser(), "o painel volta a mostrar o seletor do sistema para a pessoa");
    }

    #[test]
    fn upload_refuses_what_the_page_cannot_take() {
        let c = upload_page(json!({"nodeName": "BUTTON", "attributes": []}), None);
        let r = block_on(c.run("upload", &s(&["@e1", "/tmp/a.mp4"])));
        assert_eq!(code(&r), Some("target_missing"));
        assert!(text(r).contains("não abriu seletor de arquivo"));
        let r = block_on(c.run("upload", &s(&["/tmp/a.mp4"])));
        assert_eq!(code(&r), Some("target_missing"), "sem alvo e sem seletor aberto");
        let single = upload_page(json!({"nodeName": "INPUT", "attributes": ["type", "file"]}), None);
        assert!(text(block_on(single.run("upload", &s(&["@e1", "/tmp/a", "/tmp/b"])))).contains("aceita um arquivo só"));
        assert!(files_set(&c).is_empty() && files_set(&single).is_empty());
    }

    #[test]
    fn upload_after_a_click_that_opens_a_chooser() {
        let opened = json!({"frameId": "f", "mode": "selectMultiple", "backendNodeId": 9});
        let c = upload_page(json!({"nodeName": "BUTTON", "attributes": []}), Some(opened));
        assert!(text(block_on(c.run("click", &s(&["@e1"])))).ends_with("entregue os arquivos com upload <caminho...>"));
        assert_eq!(text(block_on(c.run("upload", &s(&["/tmp/a", "/tmp/b"])))), "ok: upload a, b");
        assert_eq!(code(&block_on(c.run("upload", &s(&["/tmp/a"])))), Some("target_missing"), "o seletor preenchido não vale de novo");
        assert_eq!(files_set(&c), [json!({"files": ["/tmp/a", "/tmp/b"], "backendNodeId": 9})]);
    }

    /// Seletor de um arquivo só: a recusa de dois não o gasta, e a repetição com um entra nele.
    #[test]
    fn a_refused_upload_keeps_the_open_chooser() {
        let opened = json!({"frameId": "f", "mode": "selectSingle", "backendNodeId": 9});
        let c = upload_page(json!({"nodeName": "BUTTON", "attributes": []}), Some(opened));
        block_on(c.run("click", &s(&["@e1"])));
        assert!(text(block_on(c.run("upload", &s(&["/tmp/a", "/tmp/b"])))).contains("aceita um arquivo só"));
        assert_eq!(text(block_on(c.run("upload", &s(&["/tmp/a"])))), "ok: upload a");
        assert_eq!(files_set(&c), [json!({"files": ["/tmp/a"], "backendNodeId": 9})]);
        // Com alvo: o seletor que o clique abriu também fica para a repetição sem alvo.
        let opened = json!({"frameId": "f", "mode": "selectSingle", "backendNodeId": 11});
        let c = upload_page(json!({"nodeName": "BUTTON", "attributes": []}), Some(opened));
        assert!(text(block_on(c.run("upload", &s(&["@e1", "/tmp/a", "/tmp/b"])))).contains("aceita um arquivo só"));
        assert_eq!(text(block_on(c.run("upload", &s(&["/tmp/a"])))), "ok: upload a");
        assert_eq!(files_set(&c), [json!({"files": ["/tmp/a"], "backendNodeId": 11})]);
    }

    #[test]
    fn extension_probes_are_not_page_errors() {
        let c = ctl(|_, _| Ok(json!({})));
        let seen = std::rc::Rc::new(Cell::new(0));
        let count = seen.clone();
        c.on_page_error(move |e| if e.is_some() { count.set(count.get() + 1) });
        let entry = |url: &str| json!({"entry": {"level": "error", "text": "Failed to load resource: net::ERR_FAILED", "url": url}});
        for _ in 0..3 { c.on_event("Log.entryAdded", &entry("chrome-extension://invalid/")); }
        assert_eq!((seen.get(), c.console(false).contains("ERR_FAILED")), (0, false));
        c.on_event("Log.entryAdded", &entry("https://site.test/app.js"));
        assert_eq!(seen.get(), 1, "erro da página continua contando");
    }

    #[test]
    fn desktop_agent_identifies_hangar_instead_of_official_chrome() {
        let version = json!({
            "product": "HeadlessChrome/157.0.8103.78",
            "userAgent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/157.0.8103.78 Safari/537.36",
        });
        let got = desktop_agent(&version);
        let ua = got["userAgent"].as_str().unwrap();
        let app = env!("CARGO_PKG_VERSION");
        assert!(!ua.contains("HeadlessChrome"));
        assert!(ua.ends_with(&format!("Safari/537.36 Hangar/{app}")), "UA deve carregar token Hangar após Safari: {ua}");
        let brands = got["userAgentMetadata"]["brands"].as_array().unwrap();
        assert!(brands.iter().any(|b| b["brand"] == "Chromium" && b["version"] == "157"));
        assert!(brands.iter().any(|b| b["brand"] == "Hangar"));
        assert!(!brands.iter().any(|b| b["brand"] == "Google Chrome"), "não deve declarar Google Chrome sem window.chrome.app");
        let full = got["userAgentMetadata"]["fullVersionList"].as_array().unwrap();
        assert!(full.iter().any(|b| b["brand"] == "Hangar" && b["version"] == app));
        assert!(!full.iter().any(|b| b["brand"] == "Google Chrome"));

        let webview = json!({
            "product": "Edg/134.0.0.0",
            "userAgent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/134.0.0.0 Safari/537.36 Edg/134.0.0.0",
        });
        assert_eq!(desktop_agent(&webview), json!({"userAgent": ""}));
    }

    #[test]
    fn snapshot_disables_accessibility_after_each_read_and_keeps_refs_working() {
        let c = ctl(|m, p| Ok(match m {
            "Accessibility.getFullAXTree" => tree(),
            "DOM.getBoxModel" => boxed(),
            "Runtime.evaluate" if is_probe_read(p) => json!({"result": {"value": 1}}),
            _ => json!({}),
        }));
        assert_eq!(text(block_on(c.run("snapshot", &[]))), "- RootWebArea \"x\"\n  - button \"Ok\" [ref=@e1]");
        assert_eq!(text(block_on(c.run("click", &s(&["@e1"])))), "ok: click @e1");
        assert_eq!(text(block_on(c.run("snapshot", &[]))), "- RootWebArea \"x\"\n  - button \"Ok\" [ref=@e1]");
        let ax: Vec<String> = methods(&c).into_iter().filter(|m| m.starts_with("Accessibility.")).collect();
        assert_eq!(ax, [
            "Accessibility.enable",
            "Accessibility.getFullAXTree",
            "Accessibility.disable",
            "Accessibility.getPartialAXTree",
            "Accessibility.enable",
            "Accessibility.getFullAXTree",
            "Accessibility.disable",
        ]);
    }

    #[test]
    fn snapshot_error_and_timeout_still_disable_accessibility() {
        let c = ctl(|m, _| match m {
            "Accessibility.getFullAXTree" => Err("sem arvore".into()),
            _ => Ok(json!({})),
        });
        assert!(text(block_on(c.run("snapshot", &[]))).contains("sem arvore"));
        let ax: Vec<String> = methods(&c).into_iter().filter(|m| m.starts_with("Accessibility.")).collect();
        assert_eq!(ax, ["Accessibility.enable", "Accessibility.getFullAXTree", "Accessibility.disable"]);

        // Cortado pelo teto no meio de `getFullAXTree`: desliga no corte e não deixa ligado para o próximo verbo.
        let stuck = Controller::new(fake(|m, _| match m {
            "Page.getNavigationHistory" => Ok(json!({"currentIndex": 0, "entries": [{"url": "http://a/"}]})),
            _ => Ok(json!({})),
        }, "Accessibility.getFullAXTree"), false);
        assert!(text(block_on(stuck.run("snapshot", &[]))).contains("preso em Accessibility.getFullAXTree"));
        assert!(methods(&stuck).iter().any(|m| m == "Accessibility.disable"), "corte do teto desliga Accessibility");
    }
}
