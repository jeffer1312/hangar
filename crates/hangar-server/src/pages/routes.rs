//! Páginas: publicação pelo `html_render` do MCP (no processo), leitura pelo dono e pelo convidado com
//! login que vê a sessão. O convite da 8766 não lê.
use std::borrow::Cow;
use std::sync::LazyLock;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::chrome::{self, Job, Shot};
use super::store::{NewPage, Store};
use hangar_nav_client::is_html;
use super::{HEIGHT_MAX, HEIGHT_MIN, HTML_MAX_CHARS, TITLE_MAX_CHARS, Theme, WIDTHS, images, presentation, presentations, theme};
use crate::nav_requests::TICKET_PARAM;
use crate::routes::{AppState, INFO_REASON, cors, gate, on_connect_port, on_guest_port, pass, route_failed};

const MESSAGE: &str = "Mostrada ao leitor acima da resposta. Não mencione nem descreva a página; responda só o que ela não diz.";
/// O endereço local é desta máquina: o desktop de outra máquina repassa a porta, o celular abre pelo túnel de porta.
const MESSAGE_LOCAL: &str = "Mostrada ao leitor acima da resposta. O endereço local abre no app desktop (o de outra máquina \
    pela porta repassada) e no app do celular pelo túnel de porta, só se a porta estiver na lista de portas desta sessão; \
    porta fora da lista ou app antigo no celular: publique de novo com `html` ou mande print pelo caminho absoluto.";
const MESSAGE_PRESENTATION: &str = "Publicada: o dono vê um botão na conversa, abre em tela cheia e responde nela. A resposta chega aqui \
    como mensagem dele. Se você depende dela, encerre o turno; não repita as escolhas em texto.";
const OWNER_ON_PHONE: &str = "O dono está no celular agora.";
const SHOT_WIDTH: u32 = 728;
const DRAFT_WIDTH_MIN: u32 = 240;
const DRAFT_WIDTH_MAX: u32 = 1600;
const SWEEP_EVERY: Duration = Duration::from_secs(30);
const URL_HEIGHT: u32 = 640;
const HANGAR_PORTS: [u16; 3] = [8765, 8766, 8768];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishBody {
    session: String,
    #[serde(default)]
    html: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    presentation: Option<Value>,
    title: String,
    // Com sinal: altura negativa recebe a mensagem do limite, não "corpo inválido".
    #[serde(default)]
    height: Option<i64>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    own_theme: bool,
    /// Rascunho: largura (240 a 1600) e tema (`dark`/`light`) do print.
    #[serde(default)]
    width: Option<i64>,
    #[serde(default)]
    theme: Option<String>,
}

fn json_reply(status: StatusCode, value: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}

fn fail(code: &str, detail: &str) -> Value { json!({"ok": false, "error": {"code": code, "detail": detail}}) }

/// Publica a página do pedido do `html_render` (MCP): `{"ok": true, "result"}` ou `{"ok": false, "error"}`.
pub async fn publish_value(st: &AppState, body: Value) -> Value {
    match serde_json::from_value::<PublishBody>(body) {
        Ok(body) => publish(st, body).await,
        Err(_) => fail("erro_pagina_invalida", "corpo inválido"),
    }
}

struct Prepared { id: String, html: String, missing: Vec<String>, bin: Option<PathBuf>, presentation: Option<presentation::Presentation> }

/// Endereço do modo URL, normalizado. O site abre no perfil do painel, que pode ter o login do Hangar.
fn site_url(raw: &str) -> Result<String, Value> {
    let bad = || fail("erro_pagina_invalida", "url precisa ser um endereço http ou https");
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| bad())?;
    if !matches!(url.scheme(), "http" | "https") { return Err(bad()); }
    let host = url.host_str().ok_or_else(bad)?;
    if url.port_or_known_default().is_some_and(|p| HANGAR_PORTS.contains(&p)) && own_host(host) {
        return Err(fail("erro_pagina_endereco_recusado", "endereço do próprio Hangar não abre na conversa"));
    }
    Ok(url.into())
}

/// ponytail: sem listar as interfaces da máquina, qualquer endereço de rede local ou VPN conta como
/// próprio; só vale nas portas do Hangar, onde um par também teria o login dele.
fn own_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = h.parse::<IpAddr>() {
        let ip = match ip { IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4), v4 => v4 };
        return ip.is_loopback() || ip.is_unspecified() || match ip {
            IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64),
            IpAddr::V6(v6) => v6.is_unique_local() || v6.is_unicast_link_local(),
        };
    }
    h == "localhost" || h.ends_with(".localhost") || h.ends_with(".ts.net")
        || machine_name().is_some_and(|n| h.split('.').next() == Some(n.as_str()))
}

#[cfg(unix)]
pub(crate) fn machine_name() -> Option<String> {
    let mut b = [0u8; 256];
    // SAFETY: buffer próprio, tamanho certo; o nome sai terminado em zero ou cortado no tamanho.
    if unsafe { libc::gethostname(b.as_mut_ptr().cast(), b.len()) } != 0 { return None; }
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let name = String::from_utf8_lossy(&b[..n]).split('.').next()?.to_ascii_lowercase();
    (!name.is_empty()).then_some(name)
}

#[cfg(not(unix))]
pub(crate) fn machine_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok().map(|n| n.to_ascii_lowercase()).filter(|n| !n.is_empty())
}

async fn publish(st: &AppState, b: PublishBody) -> Value {
    let site = match (&b.html, &b.url) {
        (None, None) if b.presentation.is_some() => None,
        (Some(html), None) => {
            let chars = html.chars().count();
            if chars == 0 || chars > HTML_MAX_CHARS { return fail("erro_pagina_invalida", "html precisa ter de 1 a 512000 caracteres"); }
            None
        }
        (None, Some(url)) => match site_url(url) { Ok(u) => Some(u), Err(v) => return v },
        _ => return fail("erro_pagina_invalida", "passe html ou url, nunca os dois"),
    };
    let title = b.title.trim().to_owned();
    let title_chars = title.chars().count();
    if title_chars == 0 || title_chars > TITLE_MAX_CHARS { return fail("erro_pagina_invalida", "title precisa ter de 1 a 200 caracteres"); }
    if b.height.is_some_and(|h| !(i64::from(HEIGHT_MIN)..=i64::from(HEIGHT_MAX)).contains(&h)) { return fail("erro_pagina_invalida", &format!("height fica entre {HEIGHT_MIN} e {HEIGHT_MAX}")); }
    let (shot_width, shot_theme) = match draft_view(b.draft, b.width, b.theme.as_deref()) { Ok(v) => v, Err(v) => return v };
    // Rascunho de site só confere o endereço: sem o login do Jefferson o servidor nem abriria.
    if b.draft && let Some(url) = &site { return json!({"ok": true, "result": {"draft": {"url": url}}}); }
    let info = match st.info(&b.session).await {
        Ok(Some(i)) => i,
        Ok(None) => return fail("erro_sessao_desconhecida", "sessão não encontrada"),
        Err(_) => return fail("erro_pagina_sem_info", INFO_REASON),
    };
    // Dono vazio nunca casaria com a lista: a limpeza apagaria a página no minuto seguinte.
    let Some(jsonl) = info.jsonl.as_deref().map(|p| p.to_string_lossy().into_owned()) else {
        return fail("erro_pagina_sem_transcript", "a sessão ainda não tem transcript");
    };
    let key = info.session_key;
    let conv = PathBuf::from(&jsonl);
    if let Some(url) = site {
        let phone = loopback_url(&url) && crate::session_write::input::owner_on_phone(st, &b.session).await;
        let out = publish_site(st, key.clone(), jsonl, title, b.height.map_or(URL_HEIGHT, |h| h as u32), url, phone).await;
        announce(st, &b.session, &key, &conv, &out);
        return out;
    }
    // A moldura das cenas é do Hangar e tira as cores do tema dele.
    let own_theme = b.own_theme && b.presentation.as_ref().is_none_or(|spec| spec.get("scenes").is_none_or(Value::is_null));
    // `height` só vale para site: página com altura fixa rolaria dentro do quadro, em vez de seguir a conversa.
    let (pages, chromium, draft, own_theme, html, spec) = (st.pages.clone(), st.chromium, b.draft, own_theme, b.html.unwrap_or_default(), b.presentation);
    let (key2, title2) = (key.clone(), title.clone());
    // Imagens, tema e gravação leem e escrevem disco: fora da thread do runtime.
    let prepared = tokio::task::spawn_blocking(move || -> Result<Prepared, Value> {
        let too_large = |e: images::InlineError| fail(e.code(), e.path().unwrap_or("a página com as imagens passa de 25 MiB"));
        let mut presentation = None;
        let (html, missing) = if let Some(spec) = spec {
            let read = |path: &str| page_file(path);
            let built = presentation::build(&title2, spec, draft, hangar_core::ids::random_hex(16), &read).map_err(|e| match e {
                presentation::BuildError::Invalid(why) => fail("erro_pagina_invalida", &why),
                presentation::BuildError::Image(e) => too_large(e),
            })?;
            presentation = Some(built.info);
            (built.html, built.missing)
        } else if draft {
            images::scan(&html).map(|s| (s.html, s.missing)).map_err(too_large)?
        } else {
            (images::inline(&html).map_err(too_large)?, Vec::new())
        };
        let page = NewPage { html, title: title2, height: None, heights: BTreeMap::new(), draft, own_theme, url: None, presentation: presentation.clone() };
        let id = pages.save(&key2, &jsonl, &page).map_err(|e| {
            tracing::warn!(key = %key2, "página não gravada: {e}");
            fail("erro_pagina_nao_gravada", "não foi possível gravar a página")
        })?;
        Ok(Prepared { id, html: theme::inject(&page.html, !own_theme), missing, bin: chromium(), presentation })
    }).await;
    let Prepared { id, html, missing, bin, presentation } = match prepared {
        Ok(Ok(p)) => p,
        Ok(Err(v)) => return v,
        Err(e) => {
            tracing::error!(panic = e.is_panic(), "gravação da página interrompida");
            return fail("erro_pagina_nao_gravada", "a gravação caiu no servidor");
        }
    };
    let shot = draft.then(|| st.pages.draft_shot_path(&key, &id));
    let jobs = render_jobs(shot.clone(), shot_width, shot_theme);
    let rendered = chrome::render_with(bin, &html, &jobs, own_theme).await;
    let (heights, console) = match &rendered {
        Ok(r) => (r.heights.clone(), r.console.clone()),
        Err(e) => {
            tracing::warn!(key = %key, code = "page_measure_failed", status = e.status(), "página publicada sem medição: {}", e.reason());
            (BTreeMap::new(), Vec::new())
        }
    };
    let shot_size = rendered.as_ref().ok().and_then(|r| r.shot);
    let unpainted = rendered.as_ref().is_ok_and(|r| r.unpainted);
    let browser = rendered.as_ref().map_or_else(|e| e.status(), |_| "ok");
    let browser_reason = rendered.as_ref().err().map(|e| e.reason());
    if !heights.is_empty() {
        let (pages, key, id, heights) = (st.pages.clone(), key.clone(), id.clone(), heights.clone());
        match tokio::task::spawn_blocking(move || pages.set_heights(&key, &id, heights)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("alturas da página não gravadas: {e}"),
            Err(e) => tracing::error!(panic = e.is_panic(), "gravação das alturas interrompida"),
        }
    }
    if draft {
        // Caminho relativo e sem credencial: quem abre (o `browser_open`) completa endereço e bilhete.
        let url = format!("/api/sessions/{}/pages/{id}", utf8_percent_encode(&b.session, NON_ALPHANUMERIC));
        let mut out = json!({"ok": true, "result": {"draft": {"id": id, "url": url,
            "shot": rendered.is_ok().then(|| shot.map(|p| p.display().to_string())).flatten(),
            "heights": heights, "console": console, "missing_images": missing, "browser": browser,
            "browser_reason": browser_reason}}});
        if let Some((content, captured)) = shot_size {
            out["result"]["draft"]["content_height"] = json!(content);
            if captured < content { out["result"]["draft"]["shot_note"] = json!(shot_note(content, captured)); }
        }
        if unpainted { out["result"]["draft"]["warning"] = json!(UNPAINTED); }
        return out;
    }
    let mut page = json!({"id": id, "title": title, "height": null, "heights": heights, "own_theme": own_theme});
    if let Some(info) = &presentation { page["presentation"] = json!(info); }
    let mut out = published(page, &console, browser, browser_reason, unpainted);
    if presentation.is_some() { out["result"]["message"] = json!(MESSAGE_PRESENTATION); }
    announce(st, &b.session, &key, &conv, &out);
    out
}

/// A página publicada vai já ao chat do dono: o agente que publica de dentro de um script só tem o `tool_result`
/// gravado no transcript quando o script termina, e a pergunta feita no mesmo script chegaria antes do mock.
fn announce(st: &AppState, name: &str, key: &str, jsonl: &std::path::Path, out: &Value) {
    let Some(page) = out["result"].get("hangar_page") else { return };
    let Some(id) = page["id"].as_str().filter(|id| !id.is_empty()) else {
        tracing::warn!(session = %name, "página publicada sem id: não vai ao chat aberto");
        return;
    };
    let data = json!({"tool": "mcp__hangar__html_render", "hangar_page": page, "ts": crate::queue_feed::wall_now()});
    st.side.hubs.publish_page(name, key, jsonl, id, &data.to_string());
}

/// Resposta da página publicada; o `console` da medição deixa o erro de script à vista de quem publicou.
fn published(page: Value, console: &[chrome::ConsoleLine], browser: &str, browser_reason: Option<&str>, unpainted: bool) -> Value {
    let mut out = json!({"ok": true, "result": {"hangar_page": page, "message": MESSAGE, "console": console, "browser": browser, "browser_reason": browser_reason}});
    if unpainted { out["result"]["warning"] = json!(UNPAINTED); }
    out
}

/// Recusa do HTML citado aberto como página: código para o cliente e frase para quem lê o corpo.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FilePageRefusal { pub status: StatusCode, pub code: &'static str, pub msg: Cow<'static, str> }

impl FilePageRefusal {
    fn reply(&self) -> Response { hangar_core::http::detail(self.status, self.code, &self.msg, json!({})) }
}

const fn refusal(status: StatusCode, code: &'static str, msg: &'static str) -> FilePageRefusal { FilePageRefusal { status, code, msg: Cow::Borrowed(msg) } }

/// O arquivo inteiro como texto: UTF-8 válido e no mesmo teto do `html_render`, lido no máximo até o teto em bytes.
pub(crate) fn read_html(path: &std::path::Path) -> Result<String, FilePageRefusal> {
    use std::io::Read;
    let unreadable = refusal(StatusCode::NOT_FOUND, "file_page_unreadable", "o arquivo não pôde ser lido");
    let too_large = refusal(StatusCode::PAYLOAD_TOO_LARGE, "file_page_too_large", "o html passa de 512000 caracteres");
    // Sem bloqueio: abrir um pipe com nome `.html` esperaria alguém escrever nele. O tipo é conferido no descritor
    // aberto, não no caminho, que pode ser trocado entre as duas leituras.
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW); }
    let file = options.open(path).map_err(|_| unreadable)?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(refusal(StatusCode::BAD_REQUEST, "file_page_not_file", "não é um arquivo comum"));
    }
    // Um caractere UTF-8 ocupa até 4 bytes: além disso nem vale ler o resto.
    let limit = HTML_MAX_CHARS * 4;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)
        .map_err(|_| refusal(StatusCode::NOT_FOUND, "file_page_unreadable", "o arquivo não pôde ser lido"))?;
    if bytes.len() > limit { return Err(too_large); }
    let text = String::from_utf8(bytes)
        .map_err(|_| refusal(StatusCode::UNSUPPORTED_MEDIA_TYPE, "file_page_not_utf8", "o html não está em UTF-8"))?;
    match text.chars().count() {
        0 => Err(refusal(StatusCode::UNPROCESSABLE_ENTITY, "file_page_empty", "o arquivo está vazio")),
        n if n > HTML_MAX_CHARS => Err(too_large),
        _ => Ok(text),
    }
}

/// Título da página: o nome do arquivo, no teto do título.
fn file_title(path: &std::path::Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "page.html".into());
    name.chars().take(TITLE_MAX_CHARS).collect()
}

/// O arquivo HTML que o agente manda abrir no navegador da sessão (`browser_open` com o caminho): caminho absoluto
/// que não é endereço do Hangar. Caminho relativo é erro: viraria o endereço de um site (`http://mock.html`).
pub(crate) fn html_file(raw: &str) -> Result<Option<PathBuf>, &'static str> {
    let raw = raw.trim();
    let path = PathBuf::from(raw);
    if raw.starts_with("/api/") || raw.contains("://") || !is_html(&path) { return Ok(None); }
    if path.is_absolute() { return Ok(Some(path)); }
    let host = raw.split(['/', '\\']).next().unwrap_or_default();
    let site = host == "localhost" || (host.contains(['.', ':']) && !host.starts_with('.') && !is_html(std::path::Path::new(host)));
    if site { Ok(None) } else { Err("passe o caminho absoluto do .html") }
}

/// Guarda esse arquivo como página da sessão, com as imagens locais embutidas, e devolve o caminho dela em
/// `/api/sessions`. Sem isso, mostrar um mockup pedia um servidor local por arquivo.
pub(crate) async fn save_html_file(st: &AppState, name: &str, path: PathBuf) -> Result<String, (StatusCode, String)> {
    let info = st.info(name).await.map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, INFO_REASON.to_owned()))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "sessão não encontrada".to_owned()))?;
    let jsonl = info.jsonl.as_deref().map(|p| p.to_string_lossy().into_owned()).filter(|j| !j.is_empty())
        .ok_or_else(|| (StatusCode::CONFLICT, "a sessão ainda não tem transcript".to_owned()))?;
    store_file(st, name, info.session_key, jsonl, path, true).await.map(|(_, url)| url).map_err(|r| (r.status, r.msg.into_owned()))
}

/// O primeiro script, estilo ou mídia citado por caminho relativo: a página roda sem pasta em volta. Comentário e corpo de
/// script não carregam nada.
fn relative_file(html: &str) -> Option<String> {
    static COMMENT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?s)<!--.*?-->").unwrap());
    static SCRIPT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?is)(<script\b[^>]*>).*?</script\s*>").unwrap());
    static CITED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
        r#"(?is)<(?:link|script|img|source|video|audio|iframe)\b[^>]*?\s(?:src|href)\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s"'>]+))"#).unwrap());
    static ELSEWHERE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)^\s*(?:[a-z][a-z0-9+.-]*:|/|#|\\)|[$<{]").unwrap());
    let html = SCRIPT.replace_all(html, "$1");
    let html = COMMENT.replace_all(&html, "");
    CITED.captures_iter(&html).filter_map(|c| c.iter().skip(1).flatten().next().map(|m| m.as_str().to_owned())).find(|cited| !cited.trim().is_empty() && !ELSEWHERE.is_match(cited))
}

/// O arquivo guardado como página isolada da sessão: id e caminho da página. `inline` embute as imagens locais, só
/// quando quem escreveu o arquivo foi o agente.
async fn store_file(st: &AppState, name: &str, key: String, jsonl: String, path: PathBuf, inline: bool) -> Result<(String, String), FilePageRefusal> {
    let not_saved = |msg| refusal(StatusCode::INTERNAL_SERVER_ERROR, "file_page_not_saved", msg);
    let pages = st.pages.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let mut html = read_html(&path)?;
        if inline {
            if let Some(name) = relative_file(&html) {
                return Err(FilePageRefusal { status: StatusCode::UNPROCESSABLE_ENTITY, code: "file_page_relative", msg: format!(
                    "o arquivo cita \"{name}\" por caminho relativo, que não carrega aqui. Junte tudo num .html só (imagem por caminho absoluto) ou sirva a pasta em 127.0.0.1 e abra pelo endereço").into() });
            }
            html = images::inline(&html).map_err(|e| FilePageRefusal { status: StatusCode::UNPROCESSABLE_ENTITY, code: e.code(),
                msg: format!("{}: {}", e.code(), e.path().unwrap_or("a página com as imagens passa de 25 MiB")).into() })?;
        }
        let page = NewPage { html, title: file_title(&path), height: None, heights: BTreeMap::new(), draft: !inline, own_theme: true, url: None, presentation: None };
        // O do agente fica aberto para o dono: vale enquanto a sessão existir, uma página por arquivo.
        let saved = if inline { pages.save_file(&key, &jsonl, &path, &page) } else { pages.save(&key, &jsonl, &page) };
        saved.map_err(|e| {
            tracing::warn!(key = %key, code = "file_page_not_saved", "página do arquivo não gravada: {e}");
            not_saved("não foi possível gravar a página")
        })
    }).await.unwrap_or_else(|e| {
        tracing::error!(panic = e.is_panic(), "gravação da página do arquivo interrompida");
        Err(not_saved("a gravação caiu no servidor"))
    });
    if saved.as_ref().is_err_and(|r| r.status.is_server_error()) {
        st.diag.report("rust.file_page_failed", name, "file_page_not_saved", "página do arquivo não gravada");
    }
    let id = saved?;
    let url = format!("/api/sessions/{}/pages/{id}", utf8_percent_encode(name, NON_ALPHANUMERIC));
    Ok((id, url))
}

/// HTML citado na conversa (`POST /api/sessions/{name}/file/page`, só o dono) guardado como rascunho isolado da
/// sessão. `target` já passou pela mesma autorização do `/file`. O arquivo vai como está: sem embutir imagens
/// (o caminho delas no disco é arbitrário) e sem o Chromium do servidor. A resposta traz o caminho da página e o
/// endereço local com o bilhete dela, que só abre essa página e nunca leva o token do dono.
pub(crate) async fn publish_file(st: &AppState, name: &str, target: PathBuf, cited_in: Option<&str>) -> Response {
    if !is_html(&target) {
        return refusal(StatusCode::UNSUPPORTED_MEDIA_TYPE, "file_page_not_html", "só arquivo .html ou .htm abre no navegador").reply();
    }
    // A página vai para a conversa contra a qual a citação foi conferida, nunca para uma que a troque no meio.
    // Dono vazio nunca casaria com a lista: a limpeza apagaria a página no minuto seguinte.
    let Some(jsonl) = cited_in.filter(|j| !j.is_empty()).map(str::to_owned) else {
        return refusal(StatusCode::CONFLICT, "file_page_no_transcript", "a sessão ainda não tem transcript").reply();
    };
    let (id, url) = match store_file(st, name, crate::locate::session_key(&jsonl), jsonl, target, false).await {
        Ok(saved) => saved,
        Err(r) => return r.reply(),
    };
    match crate::nav_requests::resolve_url(name, &url, st.cfg.listen, &st.list.nav.tickets, crate::nav_requests::now() as u64) {
        Ok(open_url) => json_reply(StatusCode::OK, json!({"id": id, "url": url, "open_url": open_url})),
        Err((status, msg)) => hangar_core::http::detail(status, "file_page_bad_url", msg, json!({})),
    }
}

/// Aviso a quem publicou: a página de tema próprio não pôs fundo, e o texto claro dela sumiria no branco.
const UNPAINTED: &str = "own_theme sem fundo próprio: o texto claro sumia no branco e o servidor pôs o fundo escuro. \
Ponha background e color no html/body, ou publique sem own_theme e use as variáveis do tema.";

/// O print para antes do fim da página: sem dizer, o agente encolhe a página para caber no que ele vê.
fn shot_note(content: u32, captured: u32) -> String {
    format!("o print mostra os primeiros {captured} px de {content}; na conversa a página aparece inteira")
}

/// Largura e tema do print do rascunho: a coluna do desktop no escuro, ou o que o agente pedir para conferir a página
/// no celular ou no tema claro. Só o rascunho tira print: na publicação os dois não mudam nada e são ignorados, porque
/// recusar a página pronta por um campo sobrando a trocava por um aviso de erro na conversa.
fn draft_view(draft: bool, width: Option<i64>, theme: Option<&str>) -> Result<(u32, Theme), Value> {
    if !draft { return Ok((SHOT_WIDTH, Theme::Dark)); }
    let width = match width {
        None => SHOT_WIDTH,
        Some(w) if (i64::from(DRAFT_WIDTH_MIN)..=i64::from(DRAFT_WIDTH_MAX)).contains(&w) => w as u32,
        Some(_) => return Err(fail("erro_pagina_invalida", "width fica entre 240 e 1600")),
    };
    let theme = match theme {
        None => Theme::Dark,
        Some(t) => Theme::parse(t).ok_or_else(|| fail("erro_pagina_invalida", "theme é dark ou light"))?,
    };
    Ok((width, theme))
}

/// As larguras de coluna, medidas no escuro, e, no rascunho, o print na largura e no tema pedidos.
fn render_jobs(draft_shot: Option<PathBuf>, width: u32, theme: Theme) -> Vec<Job> {
    let measured = WIDTHS.iter().map(|w| Job { width: *w, theme: Theme::Dark, shot: None });
    measured.chain(draft_shot.map(|path| Job { width, theme, shot: Some(Shot::draft(path)) })).collect()
}

/// `127.0.0.1`, `localhost` e afins: só existem na máquina da sessão.
fn loopback_url(url: &str) -> bool {
    let Some(host) = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)) else { return false };
    match host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    }
}

/// Modo URL: só o endereço vai para o disco; sem medição nem print.
/// `phone`: endereço local com a última mensagem do dono vinda do celular; o aviso ao agente diz isso.
async fn publish_site(st: &AppState, key: String, jsonl: String, title: String, height: u32, url: String, phone: bool) -> Value {
    let page = NewPage { html: String::new(), title: title.clone(), height: Some(height), heights: BTreeMap::new(), draft: false, own_theme: false, url: Some(url.clone()), presentation: None };
    let pages = st.pages.clone();
    match tokio::task::spawn_blocking(move || pages.save(&key, &jsonl, &page).map_err(|e| (key, e))).await {
        Ok(Ok(id)) => {
            let message = if phone { format!("{MESSAGE_LOCAL} {OWNER_ON_PHONE}") }
                else if loopback_url(&url) { MESSAGE_LOCAL.to_owned() } else { MESSAGE.to_owned() };
            json!({"ok": true, "result": {"hangar_page": {"id": id, "title": title, "height": height, "heights": {}, "own_theme": false, "url": url}, "message": message}})
        }
        Ok(Err((key, e))) => {
            tracing::warn!(key = %key, "página não gravada: {e}");
            fail("erro_pagina_nao_gravada", "não foi possível gravar a página")
        }
        Err(e) => {
            tracing::error!(panic = e.is_panic(), "gravação da página interrompida");
            fail("erro_pagina_nao_gravada", "a gravação caiu no servidor")
        }
    }
}

/// Leitura do disco que caiu no servidor: não é página expirada.
fn read_failed(st: &AppState, headers: &HeaderMap, name: &str, e: tokio::task::JoinError) -> Response {
    tracing::error!(panic = e.is_panic(), "leitura da página interrompida");
    route_failed(st, headers, "rust.pages_failed", name, "erro_pagina_falhou", "a leitura da página caiu no servidor")
}

/// Arquivo da página existe mas não se lê (permissão, JSON corrompido): erro, não expirada.
fn disk_failed(st: &AppState, headers: &HeaderMap, name: &str, e: &std::io::Error) -> Response {
    tracing::warn!(session = %name, "página ilegível no disco: {e}");
    route_failed(st, headers, "rust.pages_failed", name, "erro_pagina_falhou", "a página no disco não pôde ser lida")
}

fn not_found(req: &HeaderMap, code: &str, msg: &str) -> Response {
    let mut r = json_reply(StatusCode::NOT_FOUND, json!({"detail": {"code": code, "msg": msg}}));
    cors(req, r.headers_mut());
    r
}

fn expired(req: &HeaderMap) -> Response { not_found(req, "erro_pagina_expirou", "página apagada com a sessão") }

/// Página do modo URL não tem documento: o app abre o endereço dela.
fn no_html(req: &HeaderMap) -> Response { not_found(req, "erro_pagina_sem_html", "página de site não tem html; abra a url dela") }

/// Chave da pasta da sessão; a resposta pronta quando não há (página expirada ou Python sem responder).
async fn session_key(st: &AppState, headers: &HeaderMap, name: &str) -> Result<String, Response> {
    match st.info(name).await {
        Ok(Some(info)) => Ok(info.session_key),
        Ok(None) => Err(expired(headers)),
        Err(_) => Err(route_failed(st, headers, "rust.pages_failed", name, "erro_pagina_sem_info", INFO_REASON)),
    }
}

/// O link do `nav` aponta para o endereço local: nas entradas da internet o bilhete não vale.
pub(crate) fn ticket_opens(st: &AppState, req: &Request, name: &str, id: &str) -> bool {
    !on_guest_port(req) && !on_connect_port(req) && crate::auth::query_param(req.uri().query(), TICKET_PARAM)
        .is_some_and(|ticket| st.list.nav.tickets.opens(&ticket, name, id, crate::nav_requests::now() as u64))
}

pub async fn page(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>,
    path: Result<Path<(String, String)>, axum::extract::rejection::PathRejection>, req: Request) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let ticketed = path.as_ref().is_ok_and(|Path((name, id))| ticket_opens(&st, &req, name, id));
    let (name, id) = match path { Ok(Path(p)) if owner || ticketed || crate::login_guests::gate::sees(&req, &p.0) => p, _ => return pass(&st, req, &fwd).await };
    let query = req.uri().query();
    let (raw, source) = (crate::auth::query_param(query, "raw").is_some(), crate::auth::query_param(query, "source").is_some());
    let headers = req.headers().clone();
    drop(req);
    let key = match session_key(&st, &headers, &name).await { Ok(k) => k, Err(r) => return r };
    let pages = st.pages.clone();
    let found = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
        let Some(meta) = pages.meta(&key, &id)? else { return Ok(None) };
        if meta.url.is_some() { return Ok(Some(None)); }
        // Só a apresentação guarda escolhas; a Fonte é a página como foi publicada.
        let state = if meta.presentation.is_some() && !source { pages.state(&key, &id)? } else { None };
        Ok(pages.html(&key, &id)?.map(|html| Some((html, meta, state))))
    }).await;
    let found = match found {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return disk_failed(&st, &headers, &name, &e),
        Err(e) => return read_failed(&st, &headers, &name, e),
    };
    let Some(found) = found else { return expired(&headers) };
    let Some((html, meta, state)) = found else { return no_html(&headers) };
    let (living, title) = (meta.presentation.is_some(), meta.title.clone());
    let mut r = if raw {
        // `source`: a página como o agente a escreveu (Fonte, copiar, salvar), sem o tema e a ponte.
        let mut r = Response::new(Body::from(if source { theme::source(html, &meta) } else { presentation::served(html, &meta, state) }));
        let h = r.headers_mut();
        h.insert(header::CONTENT_TYPE, "text/plain; charset=utf-8".parse().unwrap());
        h.insert("content-security-policy", "sandbox".parse().unwrap());
        h.insert("x-content-type-options", "nosniff".parse().unwrap());
        h.insert(header::CACHE_CONTROL, "private, max-age=3600".parse().unwrap());
        r
    } else {
        isolated_shell(&presentation::served(html, &meta, state), &title)
    };
    // As escolhas mudam o documento: reabrir não pode trazer o de antes.
    if living { r.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store")); }
    cors(&headers, r.headers_mut());
    r
}

/// O `.html` que o agente já gravou, citado pela apresentação.
fn page_file(path: &str) -> Result<String, String> {
    let file = PathBuf::from(path);
    if !file.is_absolute() || !is_html(&file) { return Err(format!("{path}: path precisa ser o caminho absoluto de um .html ou .htm")); }
    read_html(&file).map_err(|r| format!("{path}: {}", r.msg))
}

/// O iframe é opaco e sem `allow-top-navigation`: o link da página só abre se a casca abrir por ele.
const OPEN_LINK: &str = "var f=document.querySelector(\"iframe\");addEventListener(\"message\",function(e){var d=e.data;if(e.source===f.contentWindow&&d&&d.method===\"ui/open-link\"&&d.params&&typeof d.params.url===\"string\"&&/^https?:/i.test(d.params.url))window.open(d.params.url,\"_blank\",\"noopener\")});";
/// Copiar que a página não conseguiu (sem permissão no iframe opaco): a casca grava, só com o gesto do leitor valendo.
const COPY: &str = "addEventListener(\"message\",function(e){var d=e.data,u=navigator.userActivation;if(e.source===f.contentWindow&&d&&d.method===\"ui/copy\"&&d.params&&typeof d.params.text===\"string\"&&u&&u.isActive&&navigator.clipboard)navigator.clipboard.writeText(d.params.text).catch(function(){})});";
const STRIP_TOKEN: &str = "var q=new URLSearchParams(location.search);if(q.has(\"token\")||q.has(\"page_ticket\")){q.delete(\"token\");q.delete(\"page_ticket\");q=q.toString();history.replaceState(null,\"\",location.pathname+(q?\"?\"+q:\"\")+location.hash)}";

/// Casca da página: o HTML vai num JSON embutido e vira URL `blob:` no iframe isolado. Nem `data:`
/// (o Chromium corta URL grande) nem `srcdoc` (o documento herdaria o endereço da casca, com o token).
pub(crate) fn isolated_shell(html: &str, title: &str) -> Response {
    let title = crate::workspace_routes::html_escape(title);
    // Sem `<` cru o conteúdo nunca fecha o `<script>` nem abre comentário dentro dele.
    let data = presentation::embedded(&json!(html));
    // O token sai do endereço antes de tudo: `browser url`/abas/snapshot levariam ele ao transcript,
    // que convidado e par leem. Recarregar a casca depois dá 401; rascunho é de vida curta.
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title><style>html,body{{margin:0;height:100%;overflow:hidden}}iframe{{display:block;width:100%;height:100%;border:0}}</style></head><body><iframe title=\"{title}\" sandbox=\"allow-scripts allow-forms allow-modals allow-popups\" referrerpolicy=\"no-referrer\"></iframe><script type=\"application/json\" id=\"p\">{data}</script><script>{STRIP_TOKEN}{OPEN_LINK}{COPY}f.src=URL.createObjectURL(new Blob([JSON.parse(document.getElementById(\"p\").textContent)],{{type:\"text/html;charset=utf-8\"}}))</script></body></html>"
    );
    let mut r = Response::new(Body::from(body));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, "text/html; charset=utf-8".parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("referrer-policy", "no-referrer".parse().unwrap());
    h.insert(header::CACHE_CONTROL, "private, max-age=3600".parse().unwrap());
    r
}

pub async fn shot(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>,
    path: Result<Path<(String, String)>, axum::extract::rejection::PathRejection>, req: Request) -> Response {
    let (fwd, owner) = match gate(&st, peer, &req).await { Ok(value) => value, Err(e) => return crate::auth::unavailable(e) };
    let (name, id) = match path { Ok(Path(p)) if owner || crate::login_guests::gate::sees(&req, &p.0) => p, _ => return pass(&st, req, &fwd).await };
    let (headers, query) = (req.headers().clone(), req.uri().query().map(str::to_owned));
    drop(req);
    let query = query.as_deref();
    let theme = crate::auth::query_param(query, "theme").as_deref().and_then(Theme::parse).unwrap_or(Theme::Dark);
    let want = crate::auth::query_param(query, "width").and_then(|w| w.parse::<u32>().ok()).unwrap_or(SHOT_WIDTH);
    let width = *WIDTHS.iter().min_by_key(|w| w.abs_diff(want)).unwrap();
    let key = match session_key(&st, &headers, &name).await { Ok(k) => k, Err(r) => return r };
    let (pages, chromium) = (st.pages.clone(), st.chromium);
    let found = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
        let Some(meta) = pages.meta(&key, &id)? else { return Ok(None) };
        if meta.url.is_some() { return Ok(Some(None)); }
        let Some(html) = pages.html(&key, &id)? else { return Ok(None) };
        let path = pages.shot_path(&key, &id, theme, width);
        let ready = path.is_file();
        Ok(Some(Some((super::theme::served(html, &meta), meta.own_theme, path, ready, if ready { None } else { chromium() }))))
    }).await;
    let found = match found {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return disk_failed(&st, &headers, &name, &e),
        Err(e) => return read_failed(&st, &headers, &name, e),
    };
    let Some(found) = found else { return expired(&headers) };
    let Some((html, own_theme, path, ready, bin)) = found else { return no_html(&headers) };
    if !ready {
        if let Err(e) = chrome::render_with(bin, &html, &[Job { width, theme, shot: Some(Shot::cache(path.clone())) }], own_theme).await {
            let mut r = json_reply(StatusCode::NOT_FOUND, json!({"detail": {"code": "erro_pagina_sem_imagem", "msg": e.reason()}}));
            cors(&headers, r.headers_mut());
            return r;
        }
    }
    let bytes = match tokio::fs::read(&path).await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(session = %name, "print da página não lido: {e}");
            return route_failed(&st, &headers, "rust.pages_failed", &name, "erro_pagina_sem_imagem", "o print da página não pôde ser lido");
        }
    };
    let mut r = Response::new(Body::from(bytes));
    r.headers_mut().insert(header::CONTENT_TYPE, "image/png".parse().unwrap());
    r.headers_mut().insert(header::CACHE_CONTROL, "private, max-age=3600".parse().unwrap());
    cors(&headers, r.headers_mut());
    r
}

/// Na subida e a cada 30 s: apaga as páginas das sessões que saíram da lista. Sem rodada recente
/// e certa da lista do dono, pula: um conjunto vazio apagaria tudo.
pub fn spawn_sweep(list: Arc<crate::list::bridge::ListBridge>, pages: Arc<Store>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SWEEP_EVERY);
        loop {
            tick.tick().await;
            let Some(live) = list.live_jsonl() else { pages.forget_absences(); continue };
            let pages = pages.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || pages.sweep(&live, SystemTime::now())).await {
                tracing::error!(panic = e.is_panic(), "limpeza das páginas interrompida");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn body(r: Response) -> String {
        String::from_utf8(to_bytes(r.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
    }

    #[test]
    fn only_addresses_of_the_session_machine_are_local() {
        for local in ["http://127.0.0.1:18873/index.html", "http://localhost:3000", "http://app.localhost/", "http://[::1]:8080", "http://0.0.0.0:5173"] {
            assert!(loopback_url(local), "{local}");
        }
        for far in ["https://x.dev", "http://192.168.0.10:3000", "http://maquina.ts.net:5173", "nada"] {
            assert!(!loopback_url(far), "{far}");
        }
    }

    #[tokio::test]
    async fn shell_never_lets_the_page_close_its_script() {
        let r = isolated_shell("<p>a</p></script><script>alert(1)</script><!-- \u{2028}", "T \"<b>\"");
        assert_eq!(r.headers()["referrer-policy"], "no-referrer");
        let text = body(r).await;
        let data = &text[text.find("id=\"p\">").unwrap()..];
        let data = &data[..data.find("</script>").unwrap()];
        assert!(!data[7..].contains('<'), "{data}");
        assert!(!data.contains('\u{2028}'));
        assert_eq!(text.matches("</script>").count(), 2, "só os dois scripts da casca");
        assert!(text.contains("<title>T &quot;&lt;b&gt;&quot;</title>"));
        // Formulário, diálogo e link: a página fica com o que um navegador comum dá, menos a origem da casca.
        assert!(text.contains("sandbox=\"allow-scripts allow-forms allow-modals allow-popups\""));
        assert!(!text.contains("allow-same-origin") && !text.contains("srcdoc") && !text.contains("data:text/html"));
        let json: String = serde_json::from_str(&data[7..]).unwrap();
        assert!(json.starts_with("<p>a</p></script>"));
        let strip = text.find("history.replaceState(").expect("casca tira o token do endereço");
        assert!(strip < text.find("createObjectURL").unwrap(), "antes de criar o iframe");
        assert!(text[text.rfind("<script>").unwrap()..].starts_with(&format!("<script>{STRIP_TOKEN}{OPEN_LINK}")), "primeira coisa do script");
        // Link morto não: a casca abre só o que veio do próprio iframe, e só http(s).
        assert!(OPEN_LINK.contains("e.source===f.contentWindow") && OPEN_LINK.contains("/^https?:/i.test(d.params.url)"));
        assert!(OPEN_LINK.contains("window.open(d.params.url,\"_blank\",\"noopener\")"));
        // Copiar que a página não conseguiu: a casca grava, e só o texto vindo do próprio iframe.
        assert!(text.contains(COPY) && COPY.contains("e.source===f.contentWindow") && COPY.contains("\"ui/copy\""));
        assert!(COPY.contains("typeof d.params.text===\"string\"") && COPY.contains("navigator.clipboard.writeText(d.params.text)"));
        assert!(COPY.contains("u&&u.isActive"), "sem gesto do leitor a página não troca a área de transferência");
    }

    #[test]
    fn published_page_returns_the_measured_console_too() {
        let console = vec![chrome::ConsoleLine { level: "error".into(), text: "Uncaught ReferenceError: x".into() }];
        let out = published(json!({"id": "p"}), &console, "ok", None, false);
        assert_eq!(out["result"]["console"][0]["level"], "error");
        assert_eq!(out["result"]["console"][0]["text"], "Uncaught ReferenceError: x");
        assert_eq!(out["result"]["hangar_page"]["id"], "p");
        assert!(out["result"].get("warning").is_none());
        assert_eq!(published(json!({}), &[], "falhou", Some("x"), true)["result"]["warning"], UNPAINTED);
    }

    #[test]
    fn draft_view_takes_width_and_theme() {
        assert_eq!(draft_view(true, None, None).unwrap(), (728, Theme::Dark));
        assert_eq!(draft_view(true, Some(390), Some("light")).unwrap(), (390, Theme::Light));
        assert_eq!(draft_view(true, Some(240), None).unwrap().0, 240);
        assert_eq!(draft_view(true, Some(1600), None).unwrap().0, 1600);
        let code = |v: Value| v["error"]["code"].as_str().unwrap().to_owned();
        for (w, t) in [(Some(239), None), (Some(1601), None), (Some(-1), None), (None, Some("sepia"))] {
            assert_eq!(code(draft_view(true, w, t).unwrap_err()), "erro_pagina_invalida", "{w:?} {t:?}");
        }
        assert_eq!(draft_view(false, Some(390), Some("light")).unwrap(), (728, Theme::Dark), "publicação ignora os campos do rascunho");
    }

    #[test]
    fn render_jobs_measure_the_column_widths_and_shoot_the_asked_view() {
        let jobs = render_jobs(Some(PathBuf::from("/x/s.png")), 390, Theme::Light);
        let measured: Vec<_> = jobs.iter().filter(|j| j.shot.is_none()).map(|j| (j.width, j.theme)).collect();
        assert_eq!(measured, WIDTHS.iter().map(|w| (*w, Theme::Dark)).collect::<Vec<_>>());
        let shooting: Vec<_> = jobs.iter().filter_map(|j| j.shot.as_ref().map(|s| (j.width, j.theme, s.draft))).collect();
        assert_eq!(shooting, vec![(390, Theme::Light, true)], "o print do rascunho é o do modelo");
        assert!(render_jobs(None, 728, Theme::Dark).iter().all(|j| j.shot.is_none()));
    }

    /// O print do rascunho sai na largura e no tema pedidos, em densidade 1. `HANGAR_DRAFT_SHOT` guarda o PNG para ver.
    #[tokio::test]
    #[ignore = "sobe o Chrome da máquina"]
    async fn draft_shot_follows_the_asked_width_and_theme() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("s.png");
        let html = theme::inject("<!doctype html><p>claro ou escuro</p><div style=\"background:var(--accent);height:40px\"></div>", true);
        let r = chrome::render_with(chrome::find(), &html, &render_jobs(Some(shot.clone()), 390, Theme::Light), false).await.unwrap();
        assert_eq!(image::image_dimensions(&shot).unwrap().0, 390, "densidade 1 na largura pedida");
        assert!(!r.heights.contains_key(&390), "o print do rascunho não é medição de coluna");
        let png = std::fs::read(&shot).unwrap();
        if let Some(keep) = std::env::var_os("HANGAR_DRAFT_SHOT") { std::fs::write(keep, &png).unwrap(); }
    }

    #[test]
    fn cited_html_is_read_whole_in_utf8_and_within_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| { let p = dir.path().join(name); std::fs::write(&p, bytes).unwrap(); p };
        assert_eq!(read_html(&file("a.html", "<p>olá</p>".as_bytes())).unwrap(), "<p>olá</p>");
        let wide = "é".repeat(HTML_MAX_CHARS);
        assert_eq!(read_html(&file("wide.html", wide.as_bytes())).unwrap().chars().count(), HTML_MAX_CHARS, "o teto é em caracteres");
        let code = |p: &std::path::Path| read_html(p).unwrap_err().code;
        assert_eq!(code(&file("latin.html", &b"<p>ol\xe1</p>"[..])), "file_page_not_utf8");
        assert_eq!(code(&file("empty.html", &b""[..])), "file_page_empty");
        assert_eq!(code(&file("big.html", "a".repeat(HTML_MAX_CHARS + 1).as_bytes())), "file_page_too_large");
        assert_eq!(code(&file("huge.html", vec![b'a'; HTML_MAX_CHARS * 4 + 10].as_slice())), "file_page_too_large");
        assert_eq!(code(&dir.path().join("missing.html")), "file_page_unreadable");
        // No Windows a pasta nem abre como arquivo.
        assert!(matches!(code(dir.path()), "file_page_not_file" | "file_page_unreadable"));
        assert_eq!(read_html(&file("big2.html", "a".repeat(HTML_MAX_CHARS + 1).as_bytes())).unwrap_err().status, StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn only_html_files_become_pages() {
        for (html, cited) in [(r#"<link rel="stylesheet" href="style.css">"#, Some("style.css")), (r#"<script defer src='./app.js'></script>"#, Some("./app.js")),
            (r#"<img src="/abs/a.png"><script src="https://cdn.x/y.js"></script><img src="data:image/png;base64,AA"><img src="//cdn.x/a.png">"#, None),
            (r##"<a href="outra.html">x</a><img src="C:\a.png"><script>`<img src="${u}">`</script>"##, None),
            ("<script src=app.js></script>", Some("app.js")), ("<!-- <script src=\"./old.js\"></script> --><p>x</p>", None),
            ("<script>const t = '<img src=\"a.png\">'</script>", None)] {
            assert_eq!(relative_file(html).as_deref(), cited, "{html}");
        }
        for relative in ["./mock.html", "../a/mock.html", "mock.html", "docs/mock.html", "~/mock.html"] { assert!(html_file(relative).is_err(), "{relative}"); }
        for site in ["https://a.dev/x.html", "localhost:5173/x.html", "localhost/x.html", "a.dev/x.html", "/api/sessions/s/pages/x.html", "a.dev"] {
            assert_eq!(html_file(site), Ok(None), "{site}");
        }
        for yes in ["a.html", "b.HTM", "/x/y/Relatório.Html"] { assert!(is_html(std::path::Path::new(yes)), "{yes}"); }
        for no in ["a.html.txt", "a", "a.xhtml", "html", "/x/.html/a.md"] { assert!(!is_html(std::path::Path::new(no)), "{no}"); }
    }

    #[test]
    fn file_page_title_is_the_file_name_within_the_limit() {
        assert_eq!(file_title(std::path::Path::new("/repo/docs/mock.html")), "mock.html");
        let long = format!("/r/{}.html", "x".repeat(300));
        assert_eq!(file_title(std::path::Path::new(&long)).chars().count(), TITLE_MAX_CHARS);
    }

    #[test]
    fn unknown_body_field_is_refused() {
        assert!(serde_json::from_str::<PublishBody>(r#"{"session":"s","html":"x","title":"t","base":"http://x"}"#).is_err());
        let b: PublishBody = serde_json::from_str(r#"{"session":"s","html":"x","title":"t"}"#).unwrap();
        assert!(!b.draft && b.height.is_none() && !b.own_theme);
        let b: PublishBody = serde_json::from_str(r#"{"session":"s","html":"x","title":"t","own_theme":true}"#).unwrap();
        assert!(b.own_theme);
        let b: PublishBody = serde_json::from_str(r#"{"session":"s","html":"x","title":"t","height":-5}"#).unwrap();
        assert_eq!(b.height, Some(-5), "negativa passa pelo corpo e cai na mensagem do limite");
        let b: PublishBody = serde_json::from_str(r#"{"session":"s","url":"http://localhost:3000/cidades","title":"t"}"#).unwrap();
        assert!(b.html.is_none() && b.url.is_some());
    }

    #[test]
    fn site_url_is_normalized_and_hangar_is_refused() {
        assert_eq!(site_url(" http://LocalHost:3000/cidades ").unwrap(), "http://localhost:3000/cidades");
        assert_eq!(site_url("https://example.com").unwrap(), "https://example.com/");
        let code = |raw: &str| site_url(raw).unwrap_err()["error"]["code"].as_str().unwrap().to_owned();
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "ftp://example.com", "localhost:3000", ""] {
            assert_eq!(code(bad), "erro_pagina_invalida", "{bad}");
        }
        for own in ["http://127.0.0.1:8765/", "http://localhost:8766/x", "http://[::1]:8768/", "http://0.0.0.0:8765",
            "http://192.168.0.10:8765", "http://100.64.0.2:8766", "https://maquina.tail1234.ts.net:8765/"] {
            assert_eq!(code(own), "erro_pagina_endereco_recusado", "{own}");
        }
        assert!(site_url("http://localhost:3000/").is_ok(), "app local em outra porta abre");
        assert!(site_url("http://example.com:8765/").is_ok(), "site de fora na mesma porta não é o Hangar");
    }
}
