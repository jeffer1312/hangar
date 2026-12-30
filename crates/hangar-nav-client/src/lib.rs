//! Cliente do servidor do app desktop (`POST /cmd`), os mesmos verbos que o `hangar-preview` manda.
//! Endereço e token saem de `~/.hangar/nav/_srv.json`, que o app reescreve a cada subida: nada aqui
//! é guardado entre chamadas. A causa de cada recusa volta junto da resposta; quem chama decide onde
//! marcá-la (a tool do MCP, a telemetria do CLI).
#![forbid(unsafe_code)]

use std::path::Path;
use std::time::Duration;

use tokio::time::Instant;

use hangar_telemetry::events::{Code, MCP_CAUSES};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// Os verbos que o `/cmd` do app atende pelo MCP e pelo CLI; `fill-secret` fica de fora, só com o valor no corpo.
pub const VERBS: [&str; 30] = ["snapshot", "form", "query", "click", "fill", "type", "press", "hover", "wait", "eval", "upload", "tema", "layout", "console",
    "network", "text", "url", "shot", "close", "goto", "back", "reload", "dialog", "login", "estado", "tab-list", "tab-new",
    "tab-switch", "tab-close", "downloads"];
/// O cabeçalho em que o app nativo diz por que o verbo respondeu `erro:`; a rota `browser-cmd` repassa o do app de lá.
pub const BROWSER_CODE: &str = "x-hangar-browser-code";

/// O app espera até 45 s pela resposta do navegador.
pub const VERB_TIMEOUT: Duration = Duration::from_secs(45);
pub const PAUSED: &str = "o usuario pausou o navegador; espere ele clicar em Retomar no painel e tente de novo";
/// Repetir sem o app não muda nada: a frase diz o que fazer no lugar da tentativa seguinte.
const NOT_OPEN: &str = "o app desktop do Hangar não está aberto nesta máquina. Se ele estava reiniciando (atualização), tente uma vez \
    daqui a 15 s; falhou de novo, repetir não adianta: avise o usuário uma vez que ele precisa abrir o app e siga sem o navegador \
    embutido (agent-browser só se ele autorizar)";
pub const NO_HOST: &str = "o app desktop não está aberto nesta máquina e nenhum app de outra máquina está com esta sessão aberta. \
    Repetir não adianta: avise o usuário uma vez que ele precisa abrir a sessão no app desktop; até lá, siga sem o navegador embutido \
    (agent-browser só se ele autorizar)";
pub const STALE_HOST: &str = "a sessão foi usada por último no app desktop de outra máquina, e ele não está mais ligado: \
    abra a sessão no app desktop que você está usando e repita";

/// O app não atende: a frase volta como erro, e o código (`events::MCP_CAUSES`) diz onde parou.
/// `None`: a frase é uma resposta do app sem causa conhecida.
#[derive(Debug, PartialEq, Eq)]
pub struct Unavailable(pub String, pub Option<&'static str>);

impl Unavailable {
    fn new(code: &'static str, text: impl Into<String>) -> Self { Unavailable(text.into(), Some(code)) }
}

/// O texto do app; `refusal` é a causa quando ele começa por `erro:`.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "a recusa do app (`refusal`) não pode sumir calada"]
pub struct Answer {
    pub text: String,
    pub refusal: Option<&'static str>,
}

impl Answer {
    fn of(text: String, code: &'static str) -> Self {
        let refusal = text.starts_with("erro:").then_some(code);
        Answer { text, refusal }
    }
}
const APP_CODES: &[&str] = &["page_gone", "browser_starting", "browser_start_failed", "app_closing", "app_no_answer", "cdp_closed",
    "dialog_open", "queue_deadline", "verb_unconfirmed", "target_missing", "target_ambiguous", "ref_invalid", "wait_timeout",
    "browser_not_open", "browser_paused", "browser_picking", "unknown_verb", "invalid_verb_args", "cdp_error",
    "input_not_delivered", "focus_not_editable", "eval_timeout", "eval_exception", "navigation_failed", "no_frame",
    "upload_failed", "dialog_missing", "login_not_approved", "tab_missing", "tabs_full", "login_not_finished",
    "command_too_large", "token_refused", "bad_request", "shot_write_failed", "unclassified"];

/// O código da recusa do app pelo cabeçalho: sem ele, app antigo; fora da lista, a recusa genérica.
fn app_code(header: Option<&str>) -> &'static str {
    let Some(code) = header else { return "app_without_code" };
    APP_CODES.iter().copied().find(|known| *known == code).unwrap_or("browser_verb_refused")
}

/// Sem resposta do app: prazo estourado ou conexão que não abriu.
fn unreachable(error: &reqwest::Error) -> Unavailable {
    Unavailable::new(if error.is_timeout() { "desktop_app_timeout" } else { "desktop_app_unreachable" },
        format!("o app desktop não respondeu: {error}"))
}

pub fn nav_dir(home: &Path) -> std::path::PathBuf { home.join(".hangar").join("nav") }

/// O sidecar do navegador da sessão (chave `<servidor>::<sessão>` ou só o nome). O do app nativo não
/// tem alvo CDP; aqui só a chave, a URL e o `ts` importam.
pub fn sidecar(home: &Path, name: &str) -> Option<Value> {
    sidecars(home).into_iter().find(|sc| sc["chave"].as_str().is_some_and(|k| k == name || k.ends_with(&format!("::{name}"))))
}

/// Os sidecars de navegador, em ordem de nome. Arquivo com `_` é de processo (`_srv.json`, `_focus.json`) e com `.`
/// está sendo escrito; sem `chave` não é de navegador.
pub fn sidecars(home: &Path) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(nav_dir(home)) else { return Vec::new() };
    let mut paths: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json")
            && !p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(['_', '.'])))
        .collect();
    paths.sort();
    paths.into_iter().filter_map(|p| serde_json::from_slice::<Value>(&std::fs::read(p).ok()?).ok())
        .filter(|sc| sc["chave"].is_string()).collect()
}

/// Endereço do navegador antes do `open`; `None` sem navegador.
pub fn url_before(home: &Path, name: &str) -> Option<String> {
    sidecar(home, name).map(|sc| sc["url"].as_str().unwrap_or_default().to_owned())
}

pub async fn verb(http: &reqwest::Client, home: &Path, name: &str, verb: &str, args: &[String], tab: Option<i64>, timeout: Duration)
    -> Result<Answer, Unavailable> {
    verb_on(http, home, sidecar(home, name).as_ref(), verb, args, tab, timeout, None).await
}

/// A URL da página do navegador da sessão. `erro:` do app (sessão sem navegador, página caída) também é `Unavailable`.
pub async fn page_url(http: &reqwest::Client, home: &Path, name: &str) -> Result<String, Unavailable> {
    let answer = verb(http, home, name, "url", &[], None, VERB_TIMEOUT).await?;
    ok_value(&answer.text).ok_or(Unavailable(answer.text, answer.refusal))
}

/// O texto depois de `ok:`, sem as aspas quando o app o manda como string JSON.
pub fn ok_value(text: &str) -> Option<String> {
    let value = text.strip_prefix("ok:")?.trim();
    Some(serde_json::from_str::<String>(value).unwrap_or_else(|_| value.to_owned()))
}

/// `fill-secret [ref, campo]` com o valor no campo `valor` do corpo, nunca nos `args`.
pub async fn fill_secret(http: &reqwest::Client, home: &Path, name: &str, args: &[String], value: &str) -> Result<Answer, Unavailable> {
    verb_on(http, home, sidecar(home, name).as_ref(), "fill-secret", args, None, VERB_TIMEOUT, Some(value)).await
}

/// O `_srv.json` lido; `None` = sem arquivo. Só a ausência é "sem app aqui": arquivo ilegível mandaria o verbo calado
/// ao app de outra máquina.
pub fn registration(home: &Path) -> Result<Option<Value>, Unavailable> {
    let raw = match std::fs::read(nav_dir(home).join("_srv.json")) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(&e.to_string())),
    };
    serde_json::from_slice::<Value>(&raw).map(Some).map_err(|e| unreadable(&e.to_string()))
}

/// O pid do registro sabidamente sem processo. Sem pid, ou sem resposta do sistema, não decide.
pub fn dead_pid(srv: &Value) -> bool {
    let pid = srv["pid"].as_u64().or_else(|| srv["pid"].as_str().and_then(|p| p.trim().parse().ok()));
    pid.and_then(|p| u32::try_from(p).ok()).is_some_and(|pid| matches!(hangar_core::terminal_process::pid_alive(pid), Ok(false)))
}

/// Porta e token do app; `None` = sem arquivo ou incompleto. Pid morto no arquivo é recusa na hora: outra execução do
/// app pode tê-lo publicado e morrido.
fn server(home: &Path) -> Result<Option<(u64, String)>, Unavailable> {
    let Some(srv) = registration(home)? else { return Ok(None) };
    if dead_pid(&srv) {
        return Err(Unavailable::new("desktop_app_dead", format!("o app desktop do Hangar não está rodando nesta máquina: o registro em ~/.hangar/nav/_srv.json \
            aponta para o pid {}, que não está mais rodando. Se ele estava reiniciando (atualização), tente uma vez daqui a 15 s; \
            falhou de novo, avise o usuário que ele precisa abrir o app e siga sem o navegador embutido (agent-browser só se ele autorizar)",
            srv["pid"])));
    }
    let port = srv["porta"].as_u64().or_else(|| srv["porta"].as_str().and_then(|p| p.parse().ok())).filter(|p| *p > 0);
    Ok(port.zip(srv["token"].as_str().filter(|t| !t.is_empty()).map(str::to_owned)))
}

fn unreadable(why: &str) -> Unavailable {
    Unavailable::new("desktop_registry_unreadable", format!("não deu para ler ~/.hangar/nav/_srv.json ({why}); feche e reabra o app desktop do Hangar"))
}

/// Há app desktop nesta máquina para o `/cmd` (`true`). Sem ele, os verbos vão pela rota `browser-cmd` ao app de quem
/// usa a sessão em outra máquina. Registro com pid morto e recente é o app daqui reiniciando: a recusa, não outra máquina.
pub fn local_app(home: &Path) -> Result<bool, Unavailable> {
    // Os apps apagam o registro ao fechar: pid morto com o arquivo presente é reinício ou queda, e a recusa é daqui.
    server(home).map(|found| found.is_some())
}

/// `goto` numa sessão sem navegador aberto nesta máquina, com o app aberto: vira abertura, em vez de recusa.
pub fn goto_opens(home: &Path, name: &str) -> bool { sidecar(home, name).is_none() && local_app(home).unwrap_or(false) }

/// Só `.html` e `.htm` viram página.
pub fn is_html(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// O registro do app desta máquina existe e o pid dele não tem processo: o app daqui reiniciando ou caído.
pub fn local_app_dead(home: &Path) -> bool { registration(home).ok().flatten().is_some_and(|srv| dead_pid(&srv)) }

/// Quando (ms) o app desktop desta máquina mostrou a sessão por último (`_focus.json`, gravado por ele).
pub fn local_focus(home: &Path, name: &str) -> Option<u64> {
    let raw = std::fs::read(nav_dir(home).join("_focus.json")).ok()?;
    serde_json::from_slice::<Value>(&raw).ok()?[name].as_u64()
}

/// O corpo do `/cmd` para a rota `browser-cmd`, com o prazo que ela espera o app. `changes`: a resposta pode trazer mais que
/// o `ok:` (o que a ação mudou, a nota do `open`); quem decide em qual verbo é o app, e o antigo ignora o campo.
pub fn host_body(verb: &str, args: &[String], tab: Option<i64>, deadline: Duration) -> Value {
    let mut body = json!({"verbo": verb, "args": args, "deadline_ms": deadline.as_millis() as u64, "changes": true});
    if let Some(tab) = tab { body["aba"] = json!(tab); }
    body
}

/// A resposta da `browser-cmd` como a rota interna a devolve: texto do app (`{"detail": texto}`) ou a recusa.
/// `local_app`: esta máquina tem app desktop, e o verbo saiu dela porque a sessão foi usada por último em outra.
pub fn host_answer(status: u16, body: &Value, local_app: bool) -> Result<Answer, Unavailable> {
    // ponytail: texto que por acaso é JSON volta reserializado; só muda espaçamento, nunca o conteúdo.
    if (200..300).contains(&status) {
        let text = body["detail"].as_str().map_or_else(|| body.to_string(), str::to_owned);
        // O app de lá responde a recusa em texto, com a causa no `code` que a rota repassa.
        return Ok(Answer::of(text, app_code(body["code"].as_str())));
    }
    let detail = &body["detail"];
    let code = detail["code"].as_str().filter(|code| code.starts_with("browser_host_"))
        .map_or_else(|| format!("http_{status}"), str::to_owned);
    Err(Unavailable(match (status, detail["code"].as_str()) {
        (409, Some("browser_host_none")) => if local_app { STALE_HOST } else { NO_HOST }.into(),
        (403, Some("browser_host_not_allowed")) => "o app desktop recusou usar o navegador dele".into(),
        _ => detail["msg"].as_str().or_else(|| detail.as_str()).map_or_else(|| format!("HTTP {status}"), str::to_owned),
    }, Some(Code::known(&code, MCP_CAUSES).as_str())))
}

/// `verb` com o sidecar já lido.
#[allow(clippy::too_many_arguments)]
async fn verb_on(http: &reqwest::Client, home: &Path, sc: Option<&Value>, verb: &str, args: &[String], tab: Option<i64>, timeout: Duration,
    secret: Option<&str>) -> Result<Answer, Unavailable> {
    let (port, token) = server(home)?.ok_or_else(|| Unavailable::new("desktop_app_closed", NOT_OPEN))?;
    let Some(key) = sc.and_then(|sc| sc["chave"].as_str()) else {
        return Err(Unavailable::new("browser_not_open", "esta sessão não tem navegador aberto: abra com browser_open <url> (hangar-preview open <url>) antes"));
    };
    // O prazo vai junto: o app desiste do verbo que ficou na fila além dele, em vez de rodá-lo sem ninguém esperar.
    let mut body = json!({"chave": key, "verbo": verb, "args": args, "deadline_ms": timeout.as_millis() as u64, "changes": true});
    if let Some(tab) = tab { body["aba"] = json!(tab); }
    let mut body = Zeroizing::new(body.to_string());
    if let Some(secret) = secret {
        // Fora do `Value`, que não zera o que guarda.
        body.pop();
        body.push_str(",\"valor\":");
        body.push_str(&Zeroizing::new(serde_json::to_string(secret).unwrap_or_default()));
        body.push('}');
    }
    // shortcut: a cópia que o reqwest leva do corpo não é zerada; trocar se o corpo passar a ficar vivo além do pedido.
    let answer = http.post(format!("http://127.0.0.1:{port}/cmd")).bearer_auth(token)
        .header("content-type", "application/json").body(body.as_bytes().to_vec()).timeout(timeout).send().await
        .map_err(|e| unreachable(&e))?;
    let code = app_code(answer.headers().get(BROWSER_CODE).and_then(|v| v.to_str().ok()));
    // Resposta fora de 2xx também é a frase do app (`erro: …`), como no `hangar-preview`.
    let text = answer.text().await.map_err(|e| unreachable(&e))?;
    Ok(Answer::of(text, code))
}

/// O navegador fica no app que mostrou a sessão por último: o de outra máquina quando ele a mostrou depois do app
/// desta (ou este não existe). `seen` é a hora do uso num app de outra máquina, `attached` diz se há um app de lá
/// ligado com a sessão em foco.
pub fn browser_is_remote(seen: Option<u64>, attached: bool, local_focus: impl FnOnce() -> Option<u64>,
                         local_app: impl FnOnce() -> Result<bool, Unavailable>, local_dead: impl FnOnce() -> bool) -> Result<bool, Unavailable> {
    if let Some(remote) = seen && local_focus().is_none_or(|local| remote > local) { return Ok(true); }
    match local_app() {
        Ok(local) => Ok(!local),
        // App daqui caído: só um app de lá ligado serve. A hora de um que já desligou fica, mas não liga ninguém: a
        // recusa diz que o daqui reinicia.
        Err(_) if attached && local_dead() => Ok(true),
        Err(e) => Err(e),
    }
}

/// O sidecar já é da página pedida: não havia navegador, o endereço mudou, ou a pedida é a de antes.
fn navigated(current: &str, before: Option<&str>, asked: &str) -> bool {
    let Some(before) = before.filter(|b| *b == current) else { return true };
    let asked = asked.trim();
    let asked = asked.strip_prefix("https://").or_else(|| asked.strip_prefix("http://")).unwrap_or(asked).trim_end_matches('/');
    !asked.is_empty() && before.contains(asked)
}

/// Onde o `open` parou, com a nota de quem não viu a página assentar.
#[derive(Debug, PartialEq, Eq)]
pub struct Opened { pub url: String, pub note: Option<String> }

impl Opened {
    /// `"url" (nota)` ou `url (nota)`, o que vem depois do `ok:` do app.
    fn read(value: &str) -> Self {
        let value = value.trim();
        let mut json = serde_json::Deserializer::from_str(value).into_iter::<String>();
        let (url, rest) = match json.next() {
            Some(Ok(url)) => (url, &value[json.byte_offset()..]),
            _ => value.split_once(' ').map_or((value.to_owned(), ""), |(url, rest)| (url.to_owned(), rest)),
        };
        let note = rest.trim().trim_start_matches('(').trim_end_matches(')');
        Opened { url, note: (!note.is_empty()).then(|| note.to_owned()) }
    }

    /// A resposta `ok:` do `open` que o app de outra máquina atendeu.
    pub fn of(text: &str) -> Option<Self> { text.strip_prefix("ok:").map(Self::read) }
}

impl std::fmt::Display for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.url)?;
        self.note.as_ref().map_or(Ok(()), |note| write!(f, " ({note})"))
    }
}

/// O navegador já responde em `url`: espera a página terminar de se montar. Não assentar não é falha do `open`, e
/// app antigo, sem `wait --ready`, fica com a resposta de antes.
async fn settled(http: &reqwest::Client, home: &Path, sc: &Value, url: String) -> Opened {
    const PAGE_MS: u64 = 12_000;
    let args = ["--ready".to_owned(), "--timeout".to_owned(), PAGE_MS.to_string()];
    let (text, code) = match verb_on(http, home, Some(sc), "wait", &args, None, Duration::from_millis(PAGE_MS + 3_000), None).await {
        Ok(answer) => (answer.text, answer.refusal),
        Err(e) => (e.0, e.1),
    };
    if let Some(value) = text.strip_prefix("ok: wait --ready ") { return Opened::read(value); }
    if code == Some("invalid_verb_args") || text.starts_with("erro: wait: alvo invalido") { return Opened { url, note: None }; }
    Opened { url, note: Some(format!("a espera da página não terminou: {}", text.trim_start_matches("erro: "))) }
}

/// Espera o navegador que o `open` pediu: sidecar regravado depois do pedido, já na página pedida, `url` respondendo
/// e a página montada.
pub async fn wait_ready(http: &reqwest::Client, home: &Path, name: &str, since_ms: u64, before: Option<&str>, asked: &str)
    -> Result<Opened, Unavailable> {
    const LIMIT: Duration = Duration::from_secs(20);
    // Registro já regravado para o pedido é progresso: espera mais, sem passar do corte de ~60 s das tools MCP.
    const LIMIT_WITH_PROGRESS: Duration = Duration::from_secs(30);
    // O app aberto retoma um registro órfão a cada 3 s; passado isso, o pid morto não volta sozinho.
    const DEAD_GRACE: Duration = Duration::from_secs(5);
    let started = Instant::now();
    let limit = |progress: bool| if progress { LIMIT_WITH_PROGRESS } else { LIMIT };
    let left = |progress: bool| (started + limit(progress)).saturating_duration_since(Instant::now())
        .clamp(Duration::from_millis(500), VERB_TIMEOUT);
    let (mut last, mut pause_checked, mut app_seen) = (String::new(), false, false);
    let (mut stage, mut progress) = ("browser_not_ready_no_record", false);
    while started.elapsed() < limit(progress) {
        // Sem arquivo (app subindo) ou lido pela metade, a espera segue.
        match server(home) {
            Err(dead) if started.elapsed() >= DEAD_GRACE => return Err(dead),
            Ok(Some(_)) => app_seen = true,
            _ => {}
        }
        let sc = sidecar(home, name);
        // Pausado pelo usuário o app não navega: dizer na hora em vez de esgotar o prazo.
        if sc.is_some() && !pause_checked {
            pause_checked = true;
            if verb_on(http, home, sc.as_ref(), "estado", &[], None, left(progress), None).await.is_ok_and(|a| a.text.trim() == "pausado") {
                return Err(Unavailable::new("browser_paused", PAUSED));
            }
        }
        // Leitura que falha no meio (painel fechando, troca do arquivo) não desfaz o que já se viu.
        progress |= sc.as_ref().is_some_and(|sc| sc["ts"].as_f64().unwrap_or(0.0) as u64 >= since_ms);
        if sc.is_some() && stage == "browser_not_ready_no_record" { stage = "browser_not_ready_stale_record"; }
        if let Some(sc) = &sc && progress && navigated(sc["url"].as_str().unwrap_or_default(), before, asked) {
            stage = "browser_not_ready_url_failed";
            let text = verb_on(http, home, Some(sc), "url", &[], None, left(progress), None).await.map_or_else(|e| e.0, |a| a.text);
            if let Some(url) = ok_value(&text) { return Ok(settled(http, home, sc, url).await); }
            last = text;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    if !app_seen { return Err(Unavailable::new("desktop_app_closed", NOT_OPEN)); }
    let detail = if last.is_empty() { String::new() } else { format!(" ({last})") };
    Err(Unavailable::new(stage, format!("o navegador não ficou pronto em {}s{detail}, com o app desktop aparentemente aberto. \
        Tente uma vez de novo; falhou de novo, avise o usuário", started.elapsed().as_secs())))
}

#[cfg(test)]
mod tests {
    use super::{Opened, Unavailable, host_answer, local_app, local_app_dead, navigated};
    use serde_json::json;

    #[test]
    fn only_a_missing_registration_sends_the_verb_to_another_machine() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(local_app(home.path()), Ok(false), "sem arquivo: o verbo vai ao app de outra máquina");
        let nav = home.path().join(".hangar/nav");
        std::fs::create_dir_all(&nav).unwrap();
        std::fs::write(nav.join("_srv.json"), b"{not json").unwrap();
        assert!(local_app(home.path()).unwrap_err().0.contains("não deu para ler"), "corrompido: recusa daqui");
        // Ilegível não é app caído: o verbo não vai a outra máquina por um arquivo que não se leu.
        assert!(!local_app_dead(home.path()));
    }

    // Pid que sabidamente morreu só se consegue no Linux; no Windows a conferência não decide por um número inventado.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_registration_with_a_dead_pid_is_the_local_app_restarting() {
        let home = tempfile::tempdir().unwrap();
        let nav = home.path().join(".hangar/nav");
        std::fs::create_dir_all(&nav).unwrap();
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        std::fs::write(nav.join("_srv.json"), json!({"porta": 1, "token": "t", "pid": dead}).to_string()).unwrap();
        assert!(local_app(home.path()).unwrap_err().0.contains("não está mais rodando"), "pid morto: o app daqui reiniciando");
        assert!(local_app_dead(home.path()));
        std::fs::write(nav.join("_srv.json"), json!({"porta": 1, "token": "t", "pid": std::process::id()}).to_string()).unwrap();
        assert!(!local_app_dead(home.path()), "pid vivo");
        std::fs::remove_file(nav.join("_srv.json")).unwrap();
        assert!(!local_app_dead(home.path()), "sem registro não é app caído");
    }

    #[test]
    fn host_answer_reads_the_app_text_and_says_why_it_did_not_run() {
        let text = |status, body: &serde_json::Value, local| host_answer(status, body, local).map(|a| a.text);
        assert_eq!(text(200, &json!({"detail": "ok: click @e1"}), false), Ok("ok: click @e1".into()));
        assert_eq!(text(200, &json!(42), false), Ok("42".into()));
        let none = json!({"detail": {"code": "browser_host_none", "msg": "x"}});
        assert!(host_answer(409, &none, false).unwrap_err().0.starts_with("o app desktop não está aberto nesta máquina e nenhum app de outra"));
        // Com app aqui, o verbo só saiu porque a sessão foi usada por último noutra máquina, que desligou.
        assert!(host_answer(409, &none, true).unwrap_err().0.starts_with("a sessão foi usada por último no app desktop de outra máquina"));
        let denied = json!({"detail": {"code": "browser_host_not_allowed", "msg": "x"}});
        assert_eq!(host_answer(403, &denied, false), Err(Unavailable("o app desktop recusou usar o navegador dele".into(), Some("browser_host_not_allowed"))));
        let gone = json!({"detail": {"code": "browser_host_gone", "msg": "o app caiu; o shot pode ter sido executado"}});
        assert_eq!(host_answer(502, &gone, false).unwrap_err().0, "o app caiu; o shot pode ter sido executado");
    }

    /// Só o prefixo `erro:` é recusa; a causa do app de lá vem no `code` que a rota repassa, conferida na lista.
    #[test]
    fn host_answer_marks_only_the_refusal_with_the_app_cause() {
        let marked = |body: serde_json::Value| host_answer(200, &body, false).unwrap().refusal;
        assert_eq!(marked(json!({"detail": "error handling: a página fala disso"})), None, "leitura que começa com error");
        assert_eq!(marked(json!({"detail": "erro: a pagina caiu", "code": "page_gone"})), Some("page_gone"));
        assert_eq!(marked(json!({"detail": "erro: x", "code": "inventado"})), Some("browser_verb_refused"));
        assert_eq!(marked(json!({"detail": "erro: x", "code": "tabs_full"})), Some("tabs_full"));
        assert_eq!(marked(json!({"detail": "erro: x", "code": "focus_not_editable"})), Some("focus_not_editable"));
        assert_eq!(marked(json!({"detail": "erro: x", "code": "invalid_verb_args"})), Some("invalid_verb_args"));
        assert_eq!(marked(json!({"detail": "erro: x"})), Some("app_without_code"), "app antigo, sem código");
    }

    /// O app nativo diz no cabeçalho por que o verbo deu `erro:`; sem ele, a recusa genérica.
    #[tokio::test]
    async fn a_refusal_carries_the_app_code() {
        use axum::routing::post;
        let app = axum::Router::new()
            .route("/cmd", post(|body: String| async move {
                use axum::response::IntoResponse;
                if body.contains("\"url\"") { return "error handling: a página fala disso".into_response(); }
                if body.contains("\"back\"") { return "erro: app antigo".into_response(); }
                let code = if body.contains("\"click\"") { "page_gone" } else if body.contains("\"eval\"") { "eval_exception" } else { "inventado" };
                ([(super::BROWSER_CODE, code)], "erro: a página fechou").into_response()
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let nav = home.path().join(".hangar/nav");
        std::fs::create_dir_all(&nav).unwrap();
        std::fs::write(nav.join("_srv.json"), json!({"porta": port, "token": "t", "pid": std::process::id()}).to_string()).unwrap();
        std::fs::write(nav.join("s.json"), json!({"chave": "s", "url": "http://a/"}).to_string()).unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        for (verb, cause) in [("click", "page_gone"), ("eval", "eval_exception"), ("text", "browser_verb_refused"), ("back", "app_without_code")] {
            let answer = super::verb(&http, home.path(), "s", verb, &[], None, super::VERB_TIMEOUT).await.unwrap();
            assert!(answer.text.starts_with("erro:"));
            assert_eq!(answer.refusal, Some(cause), "{verb}");
        }
        let answer = super::verb(&http, home.path(), "s", "url", &[], None, super::VERB_TIMEOUT).await.unwrap();
        assert_eq!((answer.text.as_str(), answer.refusal), ("error handling: a página fala disso", None), "leitura não é recusa");
        std::fs::remove_file(nav.join("s.json")).unwrap();
        let refused = super::verb(&http, home.path(), "s", "click", &[], None, super::VERB_TIMEOUT).await.unwrap_err();
        assert!(refused.0.contains("não tem navegador aberto"));
        assert_eq!(refused.1, Some("browser_not_open"));
    }

    /// O navegador que não ficou pronto diz em que etapa parou; registro já regravado para o pedido estende a espera.
    #[tokio::test(start_paused = true)]
    async fn browser_not_ready_says_where_it_stopped() {
        let home = tempfile::tempdir().unwrap();
        let nav = home.path().join(".hangar/nav");
        std::fs::create_dir_all(&nav).unwrap();
        // App que aceita e fecha na hora: parece aberto, mas o `url` não responde. A porta fica presa ao teste.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let closer = tokio::spawn(async move { while let Ok((conn, _)) = listener.accept().await { drop(conn); } });
        std::fs::write(nav.join("_srv.json"), json!({"porta": port, "token": "t", "pid": std::process::id()}).to_string()).unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let wait = || super::wait_ready(&http, home.path(), "s", 1_000, None, "http://b/");
        let none = wait().await.unwrap_err();
        assert_eq!(none.1, Some("browser_not_ready_no_record"));
        assert!(none.0.contains("em 20s"), "{}", none.0);
        std::fs::write(nav.join("s.json"), json!({"chave": "s", "url": "http://a/", "ts": 10}).to_string()).unwrap();
        let stale = wait().await.unwrap_err();
        assert_eq!(stale.1, Some("browser_not_ready_stale_record"));
        assert!(stale.0.contains("em 20s"), "{}", stale.0);
        std::fs::write(nav.join("s.json"), json!({"chave": "s", "url": "http://b/", "ts": 2_000}).to_string()).unwrap();
        let failed = wait().await.unwrap_err();
        assert_eq!(failed.1, Some("browser_not_ready_url_failed"));
        assert!(failed.0.contains("em 30s"), "registro novo estende a espera: {}", failed.0);
        closer.abort();
    }

    #[test]
    fn opened_reads_the_address_and_the_note() {
        let opened = |url: &str, note: Option<&str>| Opened { url: url.into(), note: note.map(str::to_owned) };
        assert_eq!(Opened::of("ok: \"http://x/\""), Some(opened("http://x/", None)));
        assert_eq!(Opened::of("ok: \"http://x/a (1)\" (ainda carregava)"), Some(opened("http://x/a (1)", Some("ainda carregava"))));
        assert_eq!(Opened::of("ok: http://x/ (ainda carregava)"), Some(opened("http://x/", Some("ainda carregava"))));
        assert_eq!(Opened::of("erro: caiu"), None);
        assert_eq!(opened("http://x/", Some("ainda carregava")).to_string(), "http://x/ (ainda carregava)");
    }

    #[test]
    fn navigated_follows_the_python_rule() {
        assert!(navigated("http://a/", None, "http://b"), "sem navegador antes, qualquer sidecar novo vale");
        assert!(navigated("http://b/", Some("http://a/"), "http://b"));
        assert!(navigated("http://a/x", Some("http://a/x"), "a/x/"), "a pedida é a mesma de antes");
        assert!(!navigated("http://a/", Some("http://a/"), "http://b"));
        assert!(!navigated("http://a/", Some("http://a/"), "  "));
    }

    #[test]
    fn a_dead_local_app_hands_the_browser_only_to_an_app_still_attached() {
        let dead = || Err::<bool, _>(Unavailable("reiniciando".into(), None));
        // A frase da recusa, como a tool a devolve.
        fn browser_is_remote(seen: Option<u64>, attached: bool, local_focus: impl FnOnce() -> Option<u64>,
                             local_app: impl FnOnce() -> Result<bool, Unavailable>, local_dead: impl FnOnce() -> bool) -> Result<bool, String> {
            super::browser_is_remote(seen, attached, local_focus, local_app, local_dead).map_err(|e| e.0)
        }
        // O app de lá viu a sessão antes do foco daqui e desligou: a recusa segue dizendo que o daqui reinicia.
        assert_eq!(browser_is_remote(Some(5), false, || Some(10), dead, || true), Err("reiniciando".into()));
        assert_eq!(browser_is_remote(None, false, || None, dead, || true), Err("reiniciando".into()));
        // Ligado, com ou sem uso registrado, ele serve.
        assert_eq!(browser_is_remote(Some(5), true, || Some(10), dead, || true), Ok(true));
        assert_eq!(browser_is_remote(None, true, || None, dead, || true), Ok(true));
        // Registro ilegível (sem pid morto) nunca vai a outra máquina.
        assert_eq!(browser_is_remote(None, true, || None, dead, || false), Err("reiniciando".into()));
        // Mostrou depois do daqui: o navegador segue o de lá mesmo desligado, e a `browser-cmd` recusa.
        assert_eq!(browser_is_remote(Some(20), false, || Some(10), || Ok(true), || false), Ok(true));
        assert_eq!(browser_is_remote(Some(5), true, || Some(10), || Ok(true), || false), Ok(false));
    }
}
