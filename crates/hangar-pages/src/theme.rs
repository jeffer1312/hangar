//! Tema e script de ponte que vão no começo do `<head>` de toda página publicada.
use super::store::PageMeta;
use regex::Regex;
use std::sync::LazyLock;

const DARK: &str = "--background:#100e11;--foreground:#d2cbcd;--muted-foreground:#8d8489;--surface:#1a171a;\
--border:rgba(255,248,244,0.12);--accent:#7c87e8;--accent-foreground:#ffffff;--danger:#ff453a;--warning:#ff9f0a;\
--success:#34c759;--info:#5b9cf5;--code-background:#100e11;--chart-1:#7c87e8;--chart-2:#2dd4bf;--chart-3:#fbbf24;\
--chart-4:#c084fc;--chart-5:#fb7185;--chart-6:#a3e635;--destructive-foreground:#100e11;--warning-foreground:#100e11;\
--success-foreground:#100e11;--info-foreground:#100e11;";
const LIGHT: &str = "--background:#f8f6f2;--foreground:#221d1b;--muted-foreground:#6f6660;--surface:#fffdfa;\
--border:rgba(50,40,35,0.14);--accent:#5b6ad0;--accent-foreground:#ffffff;--danger:#b3251c;--warning:#7a5408;\
--success:#146c30;--info:#2f6fd6;--code-background:#f8f6f2;--chart-1:#5b6ad0;--chart-2:#0d9488;--chart-3:#d97706;\
--chart-4:#9333ea;--chart-5:#e11d48;--chart-6:#65a30d;--destructive-foreground:#ffffff;--warning-foreground:#ffffff;\
--success-foreground:#ffffff;--info-foreground:#ffffff;";
const COMMON: &str = "--radius:10px;--font-sans:-apple-system,BlinkMacSystemFont,\"SF Pro Text\",system-ui,sans-serif;\
--font-mono:\"JetBrains Mono\",ui-monospace,\"SF Mono\",monospace;";
/// Sem cor de fundo: a conversa aparece atrás, e o `--background` fica sendo cor de verdade, que a página usa em texto.
/// A página que pinta o `html`/`body` com ele ganha a marca `data-hangar-bare` da ponte e também deixa a conversa aparecer.
/// Os 8 px dos lados são folga para sombra, contorno de foco e canto de cartão não saírem cortados. Só dos lados: em
/// cima e embaixo eles somavam a um `body` de `100vh`, e a moldura crescia sozinha até o teto.
const BASE: &str = "html{color:var(--foreground);font:var(--font-size,14px)/var(--line-height,1.5) var(--font-sans);\
padding:0 8px;box-sizing:border-box;-webkit-font-smoothing:antialiased;scrollbar-width:none}html::-webkit-scrollbar{display:none}body{margin:0}\
html[data-hangar-bare],body[data-hangar-bare]{background-color:transparent}";
/// Nomes comuns de tema de componente, derivados das cores-base: seguem o tema do app e a troca dele. Especificidade
/// zero: a página e o cliente sobrescrevem. O `-foreground` de cada cor de estado é o texto sobre ela e mora nos
/// esquemas (escuro sobre as cores claras do tema escuro, branco sobre as escuras do claro); sobre a superfície suave o
/// texto é a própria cor. `--muted` e `--secondary` ficam um tom acima da caixa: iguais a ela, a barra de gráfico e o
/// quadro dentro de um cartão sumiam.
const DERIVED: &str = ":where(:root){--muted:color-mix(in srgb,var(--foreground) 7%,var(--surface));--card:var(--surface);--card-foreground:var(--foreground);\
--popover:var(--surface);--popover-foreground:var(--foreground);--secondary:var(--muted);\
--secondary-foreground:var(--foreground);--input:var(--border);--ring:var(--accent);--primary:var(--accent);\
--primary-foreground:var(--accent-foreground);--accent-surface:color-mix(in srgb,var(--accent) 14%,transparent);\
--accent-surface-foreground:var(--foreground);--destructive:var(--danger);\
--destructive-surface:color-mix(in srgb,var(--danger) 14%,transparent);\
--warning-surface:color-mix(in srgb,var(--warning) 14%,transparent);--code-foreground:var(--foreground)}";

/// O armazenamento em memória da [`HOST`], separado para a página que abre sem a ponte.
macro_rules! memory_storage {
    () => {
        r#"const mem=()=>{const m=new Map(),api={get length(){return m.size},key:i=>{const k=[...m.keys()][i];return k===undefined?null:k},
getItem:k=>m.has(String(k))?m.get(String(k)):null,setItem:(k,v)=>{m.set(String(k),String(v))},removeItem:k=>{m.delete(String(k))},clear:()=>{m.clear()}};
for(const k of Object.keys(api))Object.defineProperty(api,k,{enumerable:false});
return new Proxy(Object.create(api),{get:(o,k)=>typeof k==="symbol"||k in api?api[k]:m.has(k)?m.get(k):undefined,
set:(o,k,v)=>{if(typeof k==="symbol")return Reflect.set(o,k,v);m.set(k,String(v));return true},has:(o,k)=>k in api||m.has(k),
deleteProperty:(o,k)=>{m.delete(k);return true},ownKeys:()=>[...m.keys()],
getOwnPropertyDescriptor:(o,k)=>m.has(k)?{value:m.get(k),writable:true,enumerable:true,configurable:true}:undefined})};
for(const n of["localStorage","sessionStorage"]){let bad;try{const s=window[n];bad=s==null;if(!bad)s.getItem("hangar-probe")}catch(e){bad=!!e&&e.name==="SecurityError"}
if(bad)try{Object.defineProperty(window,n,{configurable:true,value:mem()})}catch(_){}}
try{document.cookie}catch(_){const jar=new Map();try{Object.defineProperty(document,"cookie",{configurable:true,
get:()=>[...jar].map(([k,v])=>k+"="+v).join("; "),set:v=>{v=String(v);const p=v.split(";")[0],i=p.indexOf("="),k=i<0?"":p.slice(0,i).trim(),
e=/;\s*expires=([^;]*)/i.exec(v);if(/;\s*max-age=\s*(0|-)/i.test(v)||(e&&Date.parse(e[1])<Date.now()))jar.delete(k);else jar.set(k,i<0?p.trim():p.slice(i+1).trim())}})}catch(_){}}
"#
    };
}

/// O calço de `localStorage`, `sessionStorage` e `document.cookie` para a origem opaca; declara `mem`, e quem o usa o
/// envolve numa função.
pub const MEMORY_STORAGE: &str = memory_storage!();

/// Ponte com o app: tamanho, link, cópia e troca de tema, no formato JSON-RPC do MCP Apps. Em origem opaca o
/// armazenamento lança `SecurityError` no acesso e a página travaria no primeiro uso: ele cai para a memória, com a forma
/// de um `Storage` (propriedade, `delete`, `Object.keys`). Cota cheia não troca nada: a página vê o erro dela. O envio de
/// formulário navegaria a moldura para fora da página; `method="dialog"` só fecha o próprio `<dialog>`. A janela o ouve
/// primeiro, mas só cancela no fim (ou quando a página para a propagação): cancelado antes, `defaultPrevented` faria a
/// biblioteca de formulário da página desistir do envio dela. `form.submit()` não dispara o evento e vira nada. No app
/// nativo, onde a conversa é que rola, `ui/reveal` diz a ela que parte da página mostrar (link para seção, foco,
/// `scrollIntoView`), e a cópia vai direto ao app: o Chromium sem janela tem área de transferência própria e o original "daria certo" lá.
const HOST: &str = concat!(r#"(()=>{const send=m=>{const s=JSON.stringify(m);if(window.hangarHost)window.hangarHost(s);
else if(window.ReactNativeWebView)window.ReactNativeWebView.postMessage(s);else if(window.parent!==window)window.parent.postMessage(m,"*")};
"#, memory_storage!(), r#"addEventListener("submit",e=>{const f=e.target,s=e.submitter;if((f&&f.method==="dialog")||(s&&s.formMethod==="dialog"))return;
const stop=()=>e.preventDefault();for(const k of["stopPropagation","stopImmediatePropagation"]){const o=e[k];e[k]=function(){stop();return o.call(this)}}
addEventListener("submit",x=>{if(x===e)stop()},{once:true})},true);
const submit=HTMLFormElement.prototype.submit;HTMLFormElement.prototype.submit=function(){if(this.method==="dialog")return submit.call(this)};
const cb=navigator.clipboard,direct=t=>{ask(t);return Promise.resolve()};
if(cb&&cb.writeText){const w=cb.writeText.bind(cb);try{Object.defineProperty(cb,"writeText",{configurable:true,value:window.hangarHost?direct:t=>w(t).catch(e=>{if(!window.ReactNativeWebView&&window.parent===window)throw e;ask(t)})})}catch(_){}}
else try{Object.defineProperty(navigator,"clipboard",{configurable:true,value:{writeText:direct}})}catch(_){}
const ask=t=>send({jsonrpc:"2.0",method:"ui/copy",params:{text:String(t)}});
let last=0,inner=innerHeight;const size=()=>{const d=document.documentElement,b=document.body;if(!d)return;
const h=Math.ceil(d.scrollHeight>d.clientHeight?d.scrollHeight:Math.max(d.getBoundingClientRect().height,b?b.getBoundingClientRect().height:0));
const viewport=innerHeight!==inner;inner=innerHeight;
if(h!==last){last=h;send({jsonrpc:"2.0",method:"ui/notifications/size-changed",params:{height:h,viewport}})}};
const watch=()=>{const r=new ResizeObserver(size);r.observe(document.documentElement);if(document.body)r.observe(document.body);size()};
document.readyState==="loading"?document.addEventListener("DOMContentLoaded",watch):watch();addEventListener("load",size);addEventListener("resize",size);
document.addEventListener("click",e=>{if(!e.isTrusted)return;const a=e.target.closest&&e.target.closest("a[href]");if(!a)return;
const u=a.href;if(!/^https?:/i.test(u))return;e.preventDefault();
send({jsonrpc:"2.0",method:"ui/open-link",params:{url:u,ctrlKey:e.ctrlKey,metaKey:e.metaKey}})},true);
const reveal=(e,start)=>{const r=e.getBoundingClientRect(),y=scrollY,top=Math.max(0,r.top+y);
send({jsonrpc:"2.0",method:"ui/reveal",params:{top,bottom:Math.max(0,r.bottom+y),start,scroll:start?Math.max(0,Math.min(top,document.documentElement.scrollHeight-innerHeight)):y}})};
document.addEventListener("click",e=>{const a=e.isTrusted&&e.target.closest&&e.target.closest("a[href^='#']");if(a)setTimeout(()=>{if(e.defaultPrevented)return;
let h=a.getAttribute("href").slice(1);try{h=decodeURIComponent(h)}catch(_){}const t=h?document.getElementById(h)||document.getElementsByName(h)[0]:document.documentElement;if(t)reveal(t,true)})});
document.addEventListener("focusin",e=>{if(e.target instanceof Element)requestAnimationFrame(()=>reveal(e.target,false))});
const into=Element.prototype.scrollIntoView;Element.prototype.scrollIntoView=function(...a){into.apply(this,a);reveal(this,true)};
const apply=p=>{const v=(p&&p.styles&&p.styles.variables)||{};const t=p&&p.theme==="light"?"light":"dark";
const css=Object.entries(v).filter(([k])=>/^--[a-z0-9-]+$/.test(k)).map(([k,x])=>k+":"+String(x).replace(/[;{}<]/g,"")).join(";");
const el=document.getElementById("hangar-theme");if(el)el.textContent=":root{color-scheme:"+t+";"+(el.dataset[t]||"")+css+"}"+el.dataset.base;bare()};
const bare=()=>{const s=document.getElementById("hangar-theme"),d=document.documentElement,b=document.body;if(!s||!b)return;
for(const e of[d,b])delete e.dataset.hangarBare;const v=getComputedStyle(d).getPropertyValue("--background").trim();
if(![...s.textContent.matchAll(/--background:([^;}]+)/g)].some(m=>m[1].trim()===v))return;
const p=document.createElement("i");p.style.color=v;d.append(p);const c=getComputedStyle(p).color;p.remove();
for(const e of[d,b]){const g=getComputedStyle(e);if(g.backgroundImage==="none"&&g.backgroundColor===c)e.dataset.hangarBare=""}};
document.readyState==="loading"?document.addEventListener("DOMContentLoaded",bare):bare();
window.__hangarApply=apply;addEventListener("message",e=>{const d=e.data;if(d&&d.method==="ui/notifications/host-context-changed")apply(d.params)})})();"#);

/// Página de tema próprio sem fundo pintado e com texto claro: no branco do navegador ela some. Ganha o fundo do tema
/// escuro e a marca `data-hangar-fallback`, que o rascunho lê para avisar. Texto escuro sem fundo continua legível e
/// fica como está.
const OWN_FALLBACK: &str = r##"(()=>{const fix=()=>{const d=document.documentElement,b=document.body;
const clear=e=>{if(!e)return true;const s=getComputedStyle(e),c=s.backgroundColor;
return s.backgroundImage==="none"&&(!c||c==="transparent"||/^rgba\(.*,\s*0\)$/.test(c))};
if(!clear(d)||!clear(b)||getComputedStyle(d).colorScheme.includes("dark"))return;
const m=(getComputedStyle(b||d).color.match(/[\d.]+/g)||[]).map(Number);if(m.length<3)return;
if((0.299*m[0]+0.587*m[1]+0.114*m[2])/255>0.5){d.style.background="#1a171a";d.dataset.hangarFallback="1"}};
document.readyState==="loading"?document.addEventListener("DOMContentLoaded",fix):fix()})();"##;

static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<head(\s[^>]*)?>").unwrap());
static HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<html(\s[^>]*)?>").unwrap());
static DOCTYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\x{FEFF}?\s*<!doctype[^>]*>").unwrap());
static INERT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<!--.*?-->|<script\b.*?</script\s*>|<style\b.*?</style\s*>|<template\b.*?</template\s*>").unwrap()
});

/// `data-dark` e `data-light` guardam os padrões de cada esquema (cores, raio e fontes), de onde a troca de tema parte
/// antes de aplicar as do cliente; `data-base`, o CSS que ela não reescreve e que vem depois, sem variável que o
/// cliente mande (senão venceria a dele).
/// Página com tema próprio leva só a ponte (tamanho e link ainda passam por ela) e a reserva de fundo.
fn block(follow_app_theme: bool) -> String {
    let host = format!("<script id=\"hangar-host\">{HOST}</script>");
    if !follow_app_theme { return format!("{host}<script id=\"hangar-own-fallback\">{OWN_FALLBACK}</script>"); }
    let css = format!(":root{{color-scheme:dark;{DARK}{COMMON}}}@media (prefers-color-scheme: light){{:root{{color-scheme:light;{LIGHT}}}}}{BASE}{DERIVED}");
    let attr = |v: &str| v.replace('"', "&quot;");
    let (dark, light, base) = (attr(&format!("{DARK}{COMMON}")), attr(&format!("{LIGHT}{COMMON}")), attr(&format!("{BASE}{DERIVED}")));
    format!("<style id=\"hangar-theme\" data-base=\"{base}\" data-dark=\"{dark}\" data-light=\"{light}\">{css}</style>{host}")
}

/// Posições cobertas por comentário, script, style ou template: um `<head>` ali dentro não conta.
fn inert_ranges(html: &str) -> Vec<(usize, usize)> {
    INERT.find_iter(html).map(|m| (m.start(), m.end())).collect()
}

fn first_live(re: &Regex, html: &str, inert: &[(usize, usize)]) -> Option<usize> {
    re.find_iter(html).find(|m| !inert.iter().any(|(a, b)| m.start() >= *a && m.start() < *b)).map(|m| m.end())
}

static INJECTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<style id="hangar-theme"[^>]*>[^<]*</style>|<script id="hangar-host">.*?</script>"#).unwrap()
});

/// O documento que o app mostra: tema e ponte na frente da página gravada.
pub fn served(stored: String, meta: &PageMeta) -> String {
    if meta.original { inject(&stored, !meta.own_theme) } else { stored }
}

/// A página como o agente a escreveu, para a Fonte, copiar e salvar. Só a página gravada antes de `original` precisa
/// tirar o bloco do arquivo, e ali o `<head>` que o `inject` criou fica, vazio.
pub fn source(stored: String, meta: &PageMeta) -> String {
    if meta.original { stored } else { INJECTED.replacen(&stored, 2, "").into_owned() }
}

/// Sem doctype o navegador cai em modo quirks: o `body` enche a janela, a página nunca encolhe abaixo da altura inicial
/// e sobra um vão no fim do cartão. O agente manda fragmento com frequência, e o bloco entra depois do doctype.
pub fn inject(html: &str, follow_app_theme: bool) -> String { insert_in_head(html, &block(follow_app_theme)) }

/// `ours` no começo do `<head>`, criado quando o agente não o escreveu.
pub(crate) fn insert_in_head(html: &str, ours: &str) -> String {
    let doctype = if DOCTYPE.is_match(html) { "" } else { "<!doctype html>" };
    let inert = inert_ranges(html);
    if let Some(at) = first_live(&HEAD, html, &inert) {
        return format!("{doctype}{}{ours}{}", &html[..at], &html[at..]);
    }
    if let Some(at) = first_live(&HTML, html, &inert) {
        return format!("{doctype}{}<head>{ours}</head>{}", &html[..at], &html[at..]);
    }
    let at = DOCTYPE.find(html).map_or(0, |m| m.end());
    format!("{doctype}{}<head>{ours}</head>{}", &html[..at], &html[at..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inject_goes_first_in_head() {
        let out = inject("<!doctype html><html><head><style>p{}</style></head><body>x</body></html>", true);
        let head = out.find("<head>").unwrap();
        let ours = out.find("<style id=\"hangar-theme\"").unwrap();
        let theirs = out.find("<style>p{}").unwrap();
        assert!(head < ours && ours < theirs);
        assert!(out.contains("<script id=\"hangar-host\">"));
    }

    #[test]
    fn inject_into_commented_head() {
        let out = inject("<!-- <head> --><html><head></head><body></body></html>", true);
        let comment_end = out.find("-->").unwrap();
        assert!(out.find("hangar-theme").unwrap() > comment_end);
    }

    #[test]
    fn inject_without_head_or_html() {
        let out = inject("<p>oi</p>", true);
        assert!(out.starts_with("<!doctype html><head>"), "fragmento sai do modo quirks");
        assert!(out.ends_with("<p>oi</p>"));
    }

    #[test]
    fn inject_after_doctype_without_head() {
        let out = inject("<!doctype html><p>oi</p>", true);
        assert!(out.starts_with("<!doctype html><head>"));
        assert!(out.ends_with("</head><p>oi</p>"));
    }

    #[test]
    fn storage_falls_back_to_memory_before_the_page_runs() {
        // Origem opaca (casca, PWA, about:blank do nativo) lança no acesso: o calço vem antes do script da página.
        for follow in [true, false] {
            let out = inject("<!doctype html><html><head><script>localStorage.setItem('a','1')</script></head><body></body></html>", follow);
            let host = out.find("<script id=\"hangar-host\">").unwrap();
            assert!(host < out.find("<script>localStorage").unwrap(), "calço antes da página");
            let bridge = &out[host..out[host..].find("</script>").unwrap() + host];
            for shim in ["\"localStorage\"", "\"sessionStorage\"", "defineProperty(document,\"cookie\""] {
                assert!(bridge.contains(shim), "sem {shim}");
            }
        }
    }

    #[test]
    fn storage_falls_back_only_when_access_is_refused_and_keeps_the_storage_shape() {
        // Só `SecurityError` (ou nulo) troca; cota cheia é erro da página, e a sondagem não grava nada.
        assert!(HOST.contains("e.name===\"SecurityError\"") && HOST.contains("bad=s==null"));
        assert!(!HOST.contains("setItem(\"hangar-probe\"") && !HOST.contains("QuotaExceededError"));
        // `localStorage.x = 1`, `delete localStorage.x`, `Object.keys(localStorage)` e `for…in` como num `Storage`.
        for trap in ["new Proxy(", "set:(o,k,v)=>", "deleteProperty:", "ownKeys:", "getOwnPropertyDescriptor:", "has:(o,k)=>"] {
            assert!(HOST.contains(trap), "sem {trap}");
        }
        assert!(HOST.contains("Object.defineProperty(api,k,{enumerable:false})"), "os métodos não aparecem no for…in");
    }

    #[test]
    fn form_submit_stays_in_the_page_except_method_dialog() {
        // O envio navegaria a moldura para fora da página; `<form method="dialog">` fecha o próprio diálogo.
        let listener = &HOST[HOST.find("addEventListener(\"submit\",").expect("ouvinte do envio")..];
        let listener = &listener[..listener.find("},true);").expect("em captura, antes dos ouvintes da página") + 8];
        assert!(listener.contains("===\"dialog\""));
        // Parar a propagação não deixa o envio escapar; sem isso, o cancelamento vem no fim, na própria janela.
        assert!(listener.contains("\"stopPropagation\",\"stopImmediatePropagation\"") && listener.contains("{once:true}"));
        assert!(HOST.contains("HTMLFormElement.prototype.submit=function(){if(this.method===\"dialog\")return submit.call(this)}"),
            "form.submit() não dispara o evento");
    }

    #[test]
    fn copy_tries_the_original_clipboard_before_asking_the_app() {
        let at_original = HOST.find("w(t)").expect("o writeText original primeiro");
        assert!(at_original < HOST.find("\"ui/copy\"").expect("pedido ao app"));
        assert!(HOST.contains("value:window.hangarHost?direct:"), "no app nativo a cópia vai direto ao app");
    }

    #[test]
    fn link_click_says_ctrl_and_cmd_and_ignores_synthetic_clicks() {
        // Ctrl/Cmd+clique vai ao navegador do sistema, como no chat; `a.click()` da própria página não abre nada.
        assert!(HOST.contains("ctrlKey:e.ctrlKey,metaKey:e.metaKey") && HOST.contains("if(!e.isTrusted)return;"));
    }

    fn meta(original: bool, own_theme: bool) -> PageMeta {
        PageMeta { title: "t".into(), height: None, heights: Default::default(), created: 0, draft: false, own_theme, url: None, original, file: None, presentation: None, kept_from: None }
    }

    #[test]
    fn source_is_exactly_what_the_agent_wrote_and_the_bridge_comes_on_read() {
        for original in ["<!doctype html><html><head><title>t</title></head><body><p>oi</p></body></html>", "<p>oi</p>",
            "<!doctype html><p>oi</p>", "<html><head><style id=\"hangar-theme\">:root{--a:1}</style></head><body>x</body></html>"] {
            for own_theme in [false, true] {
                let m = meta(true, own_theme);
                assert_eq!(source(original.to_owned(), &m), original);
                assert_eq!(served(original.to_owned(), &m), inject(original, !own_theme));
            }
        }
    }

    #[test]
    fn theme_block_keeps_both_schemes_for_the_live_switch() {
        let out = inject("<p></p>", true);
        // A troca ao vivo parte dos padrões do esquema do app: cliente que manda só parte das cores não apaga as outras.
        for scheme in ["dark", "light"] {
            let attr = format!(" data-{scheme}=\"");
            let at = out.find(&attr).unwrap_or_else(|| panic!("sem data-{scheme}")) + attr.len();
            let defaults = &out[at..at + out[at..].find('"').unwrap()];
            for var in ["--foreground:", "--info:", "--chart-6:", "--code-background:", "--font-sans:"] { assert!(defaults.contains(var), "{scheme} sem {var}"); }
        }
        // O que vem depois das cores do cliente não pode trazer variável que ele mande: venceria a dele.
        let at = out.find(" data-base=\"").unwrap() + 12;
        let base = &out[at..at + out[at..].find('"').unwrap()];
        assert!(["--font-sans:", "--font-mono:", "--radius:"].iter().all(|v| !base.contains(v)), "{base}");
    }

    #[test]
    fn derived_variables_follow_the_base_ones_and_yield_to_the_page() {
        let out = inject("<p></p>", true);
        for var in ["--card:var(--surface)", "--popover:var(--surface)", "--primary:var(--accent)", "--ring:var(--accent)",
            "--destructive:var(--danger)", "--input:var(--border)", "--code-foreground:var(--foreground)"] {
            assert!(out.contains(var), "sem {var}");
        }
        assert!(out.contains(":where(:root){"), "derivadas com especificidade zero: a página e o cliente sobrescrevem");
        assert!(out.contains("--destructive-surface:color-mix("));
    }

    /// Contraste WCAG entre duas cores `#rrggbb`.
    fn contrast(a: &str, b: &str) -> f64 {
        let lum = |hex: &str| {
            let c = |i: usize| f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.;
            let f = |c: f64| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
            0.2126 * f(c(1)) + 0.7152 * f(c(3)) + 0.0722 * f(c(5))
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn status_foreground_is_readable_on_its_color() {
        // `background: var(--destructive); color: var(--destructive-foreground)` é o uso comum: o texto não some no fundo.
        let value = |scheme: &str, var: &str| {
            let at = scheme.find(&format!("{var}:")).unwrap_or_else(|| panic!("sem {var}")) + var.len() + 1;
            scheme[at..at + 7].to_owned()
        };
        for scheme in [DARK, LIGHT] {
            for (color, on) in [("--danger", "--destructive-foreground"), ("--warning", "--warning-foreground"),
                ("--success", "--success-foreground"), ("--info", "--info-foreground")] {
                let ratio = contrast(&value(scheme, color), &value(scheme, on));
                assert!(ratio >= 4.5, "{on} sobre {color}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn page_saved_with_the_block_in_the_file_is_served_as_is_and_its_source_drops_it() {
        let m = meta(false, false);
        let stored = inject("<!doctype html><html><head></head><body>x</body></html>", true);
        assert_eq!(served(stored.clone(), &m), stored);
        assert_eq!(source(stored, &m), "<!doctype html><html><head></head><body>x</body></html>");
    }

    #[test]
    fn draft_backdrop_is_the_conversation_background() {
        // O fundo do print do rascunho é o mesmo `--code-background` (o `--bg-base` da conversa) de cada esquema.
        for (theme, colors) in [(super::super::Theme::Dark, DARK), (super::super::Theme::Light, LIGHT)] {
            let (r, g, b) = theme.backdrop();
            assert!(colors.contains(&format!("--code-background:#{r:02x}{g:02x}{b:02x};")), "{theme:?}");
        }
    }

    #[test]
    fn background_is_a_real_color_and_the_page_does_not_paint_it() {
        for (theme, colors) in [(super::super::Theme::Dark, DARK), (super::super::Theme::Light, LIGHT)] {
            let (r, g, b) = theme.backdrop();
            assert!(colors.contains(&format!("--background:#{r:02x}{g:02x}{b:02x};")), "{theme:?}");
        }
        assert!(!BASE.contains("var(--background)"), "a conversa aparece atrás");
    }

    #[test]
    fn own_theme_gets_only_the_bridge_and_the_background_fallback() {
        let out = inject("<!doctype html><html><head><style>p{}</style></head><body></body></html>", false);
        assert!(!out.contains("<style id=\"hangar-theme\"") && !out.contains("--background:#"), "sem as cores do app");
        assert!(out.contains("<head><script id=\"hangar-host\">"));
        assert!(out.find("hangar-own-fallback").unwrap() < out.find("<style>p{}").unwrap());
        assert!(out.find("hangar-host").unwrap() < out.find("<style>p{}").unwrap());
        assert!(inject("<!doctype html><p>oi</p>", false).starts_with("<!doctype html><head><script id=\"hangar-host\">"));
    }
}
