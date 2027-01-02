//! As tools do MCP (29 fixas + integrações fixadas `int__*`). As nativas chamam a rota pública que
//! o `hangar-send`/`hangar-preview` chama, pelo roteador deste processo e como o dono; o `html_render`
//! publica direto na loja de páginas, os verbos do navegador vão ao app desktop e as integrações
//! externas passam por guarda compartilhada, filtro de projeto e aprovação antes do cliente MCP.
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request};
use base64::Engine;
use hangar_nav_client as nav;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tower_service::Service;

use super::identity::{self, Local, Origin};
use super::integrations as mcp_integrations;
use super::whatsapp::{self, Trim};
use crate::fleet::SessionsMiss;
use crate::groups::exit::segment;
use crate::groups::{link_return, link_state};
use crate::groups::model::Sidecar;
use crate::groups::peers::PeerClient;
use crate::interactions::InteractionKind;
use crate::routes::AppState;
use crate::session_write::message_source::MessageContext;
use crate::transcript::pyjson::dumps_unicode;
use crate::vault::{VaultError, exec, files, remote::WaitStatus, wire::{AskReq, UseKind, UseReq}};
use hangar_api::agent_models::{AgentModel, AgentModels, AgentPending};
use hangar_api::chat::ChatEvent;
use hangar_api::session::SessionRow;
use hangar_whatsapp::outbox;
use zeroize::Zeroizing;

const VOICE_CLOSE_REFUSED: &str = "recusado: a voz fecha sessão pela própria ferramenta close_session, que só roda \
no turno de uma fala do usuário";
const VOICE_NEEDS_SESSION: &str = "quem chama (a voz ou o Assistente) não é uma sessão: passe `sessao` com o nome da sessão em nome de \
quem agir (tool `sessions`)";
const JEV_OFF: &str = "o Jev não chegou ligado nesta chamada: ou a sessão nasceu sem ele (abra uma com \
`hangar-send --new <nome> <cwd> --jev`, ou marque o Jev em \"Mais opções\" ao criar), ou o MCP hangar desta \
conta foi registrado antes do cabeçalho X-Hangar-Jev (rode hangar-server mcp-register e abra a sessão de novo). \
Sem ele, use browser e browser_batch.";
/// O navegador da sessão vive num app desktop: no celular o dono não o vê.
const PHONE_BROWSER: &str = "o dono está no celular e não vê este navegador: o que ele precisa ver vai por print (`shot`), \
    com o caminho absoluto numa linha da resposta.";
const JEV_UNCONFIGURED: &str = "o Jev não está configurado neste servidor: cadastre a chave em Configurações do servidor > Jev.";
/// O `login` espera o usuário aprovar no painel (até 110 s no app).
const LOGIN_TIMEOUT: Duration = Duration::from_secs(120);
const ROUTE_BODY_LIMIT: usize = 16 << 20;

pub(super) type Outcome = Result<CallToolResult, String>;

tokio::task_local! {
    pub(super) static ARGUMENTS_REJECTED: std::cell::Cell<bool>;
    /// Onde a tool parou, num código de `events::MCP_CAUSES`; o último a marcar vence.
    pub(super) static FAILURE: std::cell::Cell<Option<&'static str>>;
    /// O verbo fechado do navegador em curso (`events::BROWSER_VERBS`), sem argumentos nem URLs.
    pub(super) static BROWSER_VERB: std::cell::Cell<Option<&'static str>>;
    /// O convidado com login dono da sessão que chamou: as rotas seguem pelo porteiro dele, não como o dono.
    static GUEST: Option<crate::login_guests::store::Guest>;
}

fn acting_guest() -> Option<crate::login_guests::store::Guest> { GUEST.try_with(Clone::clone).ok().flatten() }

/// Outra máquina só se alcança com a credencial do dono: a sessão de convidado fica nesta.
fn guest_stays_here() -> Result<(), String> {
    match acting_guest() {
        Some(_) => Err("erro_fora_do_convidado: a sessão de convidado só alcança esta máquina".into()),
        None => Ok(()),
    }
}

/// As tools que agem pela sessão que chama: sem saber se ela é de convidado, não rodam.
const SESSION_TOOLS: [&str; 10] = ["send", "new_session", "close_session", "interrupt", "child_status", "child_answer", "contract",
    "group", "pair", "unpair"];

/// O que a sessão de convidado com login usa; o resto do catálogo é só do dono.
fn guest_tool(name: &str) -> bool { SESSION_TOOLS.contains(&name) || matches!(name, "who_am_i" | "sessions" | "html_render" | "hangar_help") }

/// Destino resolvido para um prefixo `servidor::sessao` (pode ser apelido desta própria máquina ou um peer).
pub(super) enum PeerTarget {
    Local,
    Remote(String),
}

/// O que a chamada não deixou saber: quem chama, ou se a sessão dele é de convidado.
enum Unknown { Caller(String), Guests(String) }

/// Marca onde a tool parou; fora de uma chamada do MCP não faz nada.
pub(super) fn fail(code: &'static str) { let _ = FAILURE.try_with(|failure| failure.set(Some(code))); }

/// A frase de quando o app não atende, com o código dela marcado na chamada.
fn unavailable(refusal: nav::Unavailable) -> String {
    if let Some(code) = refusal.1 { fail(code); }
    refusal.0
}

/// O texto do app, com a causa marcada quando ele recusou (`erro:`).
fn answered(answer: nav::Answer) -> String {
    if let Some(code) = answer.refusal { fail(code); }
    answer.text
}

/// Marca qual verbo fechado do navegador estava em execução; verbo desconhecido vira `other`.
fn note_browser_verb(verb: &str) {
    let closed = hangar_telemetry::events::Code::known(verb, hangar_telemetry::events::BROWSER_VERBS).as_str();
    let _ = BROWSER_VERB.try_with(|slot| slot.set(Some(closed)));
}

/// Apaga a marca de uma tentativa que o chamador tratou e deixou para trás.
fn clear_failure() { let _ = FAILURE.try_with(|failure| failure.set(None)); }

/// `call` com o argumento recusado, o lugar da falha e o verbo fechado do navegador à vista de quem grava a telemetria.
pub(crate) async fn observed<T>(call: impl std::future::Future<Output = T>) -> (T, bool, Option<&'static str>, Option<&'static str>) {
    use std::cell::Cell;
    ARGUMENTS_REJECTED.scope(Cell::new(false), FAILURE.scope(Cell::new(None), BROWSER_VERB.scope(Cell::new(None), async move {
        let out = call.await;
        (out, ARGUMENTS_REJECTED.with(Cell::get), FAILURE.with(Cell::get), BROWSER_VERB.with(Cell::get))
    }))).await
}

pub struct Tools {
    pub(super) st: Arc<AppState>,
    pub(super) api: Router,
    http: reqwest::Client,
    server_id: String,
    /// Índice das tools fixadas (`int__<id>__<tool>`) descobertas no último `tools/list`.
    pinned_tools: mcp_integrations::PinnedToolIndex,
}

/// Resultado de dicionário: o texto indentado e o mesmo valor estruturado, como o SDK do Python.
pub(crate) fn dict(value: Value) -> CallToolResult {
    let mut result = CallToolResult::success(vec![ContentBlock::text(serde_json::to_string_pretty(&value).unwrap_or_default())]);
    result.structured_content = Some(value);
    result
}

fn text(value: impl Into<String>) -> CallToolResult { CallToolResult::success(vec![ContentBlock::text(value)]) }

fn image(path: &Path) -> Option<ContentBlock> {
    let bytes = std::fs::read(path).ok()?;
    let mime = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    };
    Some(ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(bytes), mime))
}

/// Print comprido em partes: numa imagem só, o modelo o recebe reduzido e a letra some.
fn tall_image(path: &Path) -> Vec<ContentBlock> {
    const PART: u32 = 1500;
    let whole = || image(path).into_iter().collect();
    let Ok(picture) = image::open(path) else { return whole() };
    let (width, height) = (picture.width(), picture.height());
    if height <= PART { return whole(); }
    let parts: Option<Vec<ContentBlock>> = (0..height).step_by(PART as usize).map(|top| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        picture.crop_imm(0, top, width, PART.min(height - top)).write_to(&mut bytes, image::ImageFormat::Png).ok()?;
        Some(ContentBlock::image(base64::engine::general_purpose::STANDARD.encode(bytes.into_inner()), "image/png"))
    }).collect();
    parts.unwrap_or_else(whole)
}

fn args<T: DeserializeOwned>(tool: &str, raw: JsonObject) -> Result<T, String> {
    serde_json::from_value(Value::Object(raw)).map_err(|e| {
        let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true));
        match super::expected_fields(tool) {
            Some(fields) => format!("argumentos inválidos para {tool}: {e}. Campos: {fields}"),
            None => format!("argumentos inválidos para {tool}: {e}"),
        }
    })
}

/// A frase do erro de uma rota: `detail.msg` do `erro()`, o `detail` texto, ou o status.
fn detail(status: u16, body: &Value) -> String {
    let d = &body["detail"];
    d["msg"].as_str().or_else(|| d.as_str()).map(str::to_owned)
        .unwrap_or_else(|| if d.is_null() { format!("HTTP {status}") } else { d.to_string() })
}

/// Quanto a tool `accounts` espera pela primeira leitura dos modelos; quem não coube sai em `models_loading`.
const MODELS_ROUTE: &str = "/api/agent-models?wait_ms=6000";
/// Modelos por linha na resposta da tool `accounts`; o resto vira contagem.
const MODELS_PER_ROW: usize = 25;

/// Soma às contas de `out` os modelos que casam com `query` (`*` = todos) e as linhas de Kimi, Pi, omp e OpenCode, que
/// não têm conta. Com filtro, a conta sem o modelo sai.
fn add_models(out: &mut Value, found: AgentModels, query: &str, provider: Option<&str>) {
    let query = query.to_lowercase();
    let all = query == "*";
    let matches = |model: &AgentModel| all || [&model.id, &model.name].iter().any(|text| text.to_lowercase().contains(&query));
    let wanted = |name: &str| provider.is_none_or(|p| p == name);
    let labels = |pending: &[AgentPending]| pending.iter().filter(|p| wanted(&p.provider))
        .map(|p| json!({"provider": p.provider, "name": p.label, "code": p.code})).collect::<Vec<_>>();
    for (key, pending) in [("models_loading", labels(&found.loading)), ("models_failed", labels(&found.failed))] {
        if !pending.is_empty() { out[key] = json!(pending); }
    }
    for account in found.agents.into_iter().filter(|a| wanted(&a.provider)) {
        // A oferta é do seletor dos apps: aqui só gastaria contexto do agente.
        let mut models: Vec<AgentModel> = account.models.into_iter().filter(|model| matches(model)).map(|model| AgentModel { offer: None, ..model }).collect();
        if models.is_empty() { continue; }
        let omitted = models.len().saturating_sub(MODELS_PER_ROW);
        models.truncate(MODELS_PER_ROW);
        if !out[&account.provider].is_array() { out[&account.provider] = json!([]); }
        let Some(rows) = out[&account.provider].as_array_mut() else { continue };
        let at = match &account.account {
            Some(id) => rows.iter().position(|row| row["path"] == id.as_str() || row["name"] == id.as_str()),
            None => { rows.push(json!({"name": account.label})); Some(rows.len() - 1) }
        };
        let Some(row) = at.map(|at| &mut rows[at]) else { continue };
        row["models"] = json!(models);
        if omitted > 0 { row["models_omitted"] = json!(omitted); }
    }
    if all { return; }
    for name in ["claude", "codex", "antigravity"] {
        if let Some(rows) = out[name].as_array_mut() { rows.retain(|row| row.get("models").is_some()); }
    }
}

/// O agente cujas contas o dono cadastra e ordena.
fn account_provider(raw: &str) -> Result<String, String> {
    let lower = raw.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "claude" | "codex" | "antigravity") { return Ok(lower); }
    Err(format!("provider inválido '{raw}': use claude, codex ou antigravity"))
}

/// A linha de `/api/credenciais` que `wanted` nomeia: pelo nome da tela ou da tool `accounts`; sem nenhuma, pela
/// pasta, id ou e-mail. Nome que serve a mais de uma conta é recusado.
fn find_account<'a>(rows: &[&'a Value], wanted: &str) -> Result<&'a Value, String> {
    let exact = wanted.trim();
    let wanted = exact.to_lowercase();
    let is = |value: &Value| value.as_str().is_some_and(|text| text.to_lowercase() == wanted);
    let default = |row: &Value| wanted == "default" && (row["ativa"] == true || row["id"].as_str().is_some_and(|id| id.ends_with(".gemini")));
    let by_name: Vec<&Value> = rows.iter().copied()
        .filter(|row| ["nome", "apelido", "nome_natural", "codex_account"].iter().any(|field| is(&row[*field])) || default(row)).collect();
    // Pasta e id valem como escritos: no Linux, `Work` e `work` são contas diferentes.
    let written: Vec<&Value> = rows.iter().copied().filter(|row| row["id"] == exact || row["path"] == exact).collect();
    let found = if !written.is_empty() { written } else if by_name.is_empty() {
        rows.iter().copied().filter(|row| is(&row["id"]) || is(&row["path"]) || is(&row["login"]["email"])).collect()
    } else { by_name };
    let names = |rows: &[&Value]| rows.iter().filter_map(|row| row["nome"].as_str()).collect::<Vec<_>>().join(", ");
    match found.as_slice() {
        [row] => Ok(*row),
        [] => Err(format!("conta '{wanted}' não encontrada; as deste agente são: {}", names(rows))),
        many => Err(format!("'{wanted}' serve a mais de uma conta ({}); informe a pasta (`path` da tool `accounts`)", names(many))),
    }
}

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name).and_then(|v| v.to_str().ok()).map(|v| v.trim().to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionsArgs {
    #[serde(default)]
    all_machines: Option<bool>,
    #[serde(default)]
    machine: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MachinesArgs {
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountsArgs {
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountOrderArgs {
    provider: String,
    accounts: Vec<String>,
    #[serde(default)]
    machine: Option<String>,
}

#[derive(Deserialize)]
struct Send { alvo: String, texto: String, #[serde(default, rename = "tmux")] _tmux: bool, #[serde(default)] notice: bool }

#[derive(Deserialize)]
struct Group { texto: String, #[serde(default)] tmux: bool, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct Pair { #[serde(default)] alvo: String, #[serde(default)] tarefa: String, #[serde(default)] substituir_tarefa: bool,
    #[serde(default)] orq: bool, #[serde(default)] link: bool, #[serde(default)] initial_prompt: String, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct OnlySession { #[serde(default)] sessao: String }

/// Sem `conteudo` lê; com ele grava, e `mtime` é o da leitura (nulo = o contrato ainda não existe).
#[derive(Deserialize)]
struct Contract { conteudo: Option<String>, #[serde(default)] mtime: Option<String>, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct Close { alvo: String }

/// `texto` vazio apaga; sem `alvo`, a descrição é da sessão que chama.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionDescription { texto: String, #[serde(default)] alvo: Option<String> }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRename { new_name: String, #[serde(default)] alvo: Option<String> }

/// Só a sessão que chama muda de máquina; `machine` é o id do `peers.json`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinueOnMachine { machine: String }

/// O id da máquina como a rota espera: `servidor::nome` não cabe, o nome lá é o mesmo daqui.
fn move_machine(raw: &str) -> Result<&str, String> {
    let machine = raw.trim();
    if machine.is_empty() || machine.contains("::") {
        return Err(format!("continue_on_machine: `machine` é o id da máquina (tool `sessions`), sem '::' (veio: '{raw}')"));
    }
    Ok(machine)
}

/// A resposta do `POST /move` (202 `{id}`) dita ao agente: a mudança espera o turno dele acabar.
fn move_started(answer: &Value, machine: &str, me: &str) -> Value {
    let target = format!("{machine}::{me}");
    json!({"id": answer["id"], "target": target, "text": format!(
        "mudança pedida: quando o turno atual terminar, esta sessão continua em {machine} como {target}; aqui ela fecha. \
        Falhando, ela volta aqui como estava e o aviso diz a etapa.")})
}

const VOICE_NEEDS_TARGET: &str = "quem chama (a voz ou o Assistente) não é uma sessão: passe `alvo` com o nome da sessão (tool `sessions`)";

/// Uma ação sobre `/api/scheduled-tasks`; `task` é o corpo da rota (na edição, só os campos que mudam).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduledTasks { action: String, #[serde(default)] id: Option<String>, #[serde(default)] revision: Option<u64>,
    #[serde(default)] task: Option<Map<String, Value>>, #[serde(default)] request_id: Option<String>, #[serde(default)] repo: Option<String>,
    #[serde(default)] code: Option<String> }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NotifyOwner {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    replies: Vec<String>,
    #[serde(default)]
    keep_hidden: bool,
}

/// Só o que veio: o servidor recusa campo que não conhece.
fn notify_owner_body(a: NotifyOwner) -> Value {
    let mut body = json!({});
    for (key, value) in [("reason", a.reason), ("kind", a.kind)] { if let Some(value) = value { body[key] = json!(value); } }
    if !a.replies.is_empty() { body["replies"] = json!(a.replies); }
    if a.keep_hidden { body["keep_hidden"] = json!(true); }
    body
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeArgs { action: String, #[serde(default)] id: Option<String>, #[serde(default)] theme: Option<Value>,
    #[serde(default)] fonts: Option<Map<String, Value>>, #[serde(default)] path: Option<String>, #[serde(default)] apply: Option<bool>,
    #[serde(default)] server: Option<String> }

/// A rota de cada ação do `theme`, sem efeito. Instalar aplica, salvo `apply: false`.
fn theme_request(a: ThemeArgs) -> Result<(Method, String, Option<Value>), String> {
    const ROOT: &str = "/api/themes";
    let action = a.action.as_str();
    let id = || a.id.as_deref().filter(|id| !id.is_empty()).map(segment)
        .ok_or_else(|| format!("theme {action}: informe `id` (o de `list`)"));
    Ok(match action {
        "schema" => (Method::GET, format!("{ROOT}/schema"), None),
        "list" => (Method::GET, ROOT.to_owned(), None),
        "install" => {
            if a.theme.is_some() == a.path.is_some() {
                return Err("theme install: mande `theme` (o JSON do tema) ou `path` (arquivo .hangar-theme ou .json desta máquina), um dos dois".into());
            }
            let mut body = json!({"apply": a.apply.unwrap_or(true)});
            if let Some(theme) = a.theme { body["theme"] = theme; }
            if let Some(fonts) = a.fonts { body["fonts"] = Value::Object(fonts); }
            if let Some(path) = a.path { body["path"] = json!(path); }
            (Method::POST, ROOT.to_owned(), Some(body))
        }
        "apply" => (Method::POST, format!("{ROOT}/{}/apply", id()?), None),
        "export" => match a.path.as_deref().filter(|p| !p.is_empty()) {
            Some(path) => (Method::POST, format!("{ROOT}/{}/export", id()?), Some(json!({"path": path}))),
            None => (Method::GET, format!("{ROOT}/{}", id()?), None),
        },
        "remove" => (Method::DELETE, format!("{ROOT}/{}", id()?), None),
        other => return Err(format!("theme: ação '{other}' desconhecida; use schema, list, install, apply, export ou remove")),
    })
}

/// Uma ação sobre o que toca no PC deste servidor (`/api/music/*`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MusicArgs { action: MusicAction, #[serde(default)] player: Option<hangar_music::PlayerId>,
    #[serde(default)] position_ms: Option<u64>, #[serde(default)] percent: Option<u8> }

/// As ações do `music`; as de comando têm o nome do `action` de `/api/music/command`.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MusicAction { State, Play, Pause, Toggle, Next, Previous, Seek, Volume }

/// A rota de cada ação do `music`, sem efeito; sem `player`, o serviço usa o ativo. Volume acima de 100 é o serviço
/// quem recusa.
fn music_request(a: MusicArgs) -> Result<(Method, String, Option<Value>), String> {
    use hangar_music::Command;
    let command = match a.action {
        MusicAction::State => return Ok((Method::GET, "/api/music/state".to_owned(), None)),
        MusicAction::Play => Command::Play,
        MusicAction::Pause => Command::Pause,
        MusicAction::Toggle => Command::Toggle,
        MusicAction::Next => Command::Next,
        MusicAction::Previous => Command::Previous,
        MusicAction::Seek => Command::Seek { position_ms: a.position_ms
            .ok_or_else(|| "music seek: informe `position_ms` (milissegundos desde o início da faixa)".to_owned())? },
        MusicAction::Volume => Command::Volume { percent: a.percent
            .ok_or_else(|| "music volume: informe `percent` de 0 a 100".to_owned())? },
    };
    let mut body = json!(command);
    if let Some(player) = a.player { body["player"] = json!(player); }
    Ok((Method::POST, "/api/music/command".to_owned(), Some(body)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrgMembersArgs {
    #[serde(default)]
    org: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrgPairRequestArgs {
    member: String,
    #[serde(default)]
    org: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HelpArgs {
    #[serde(default)]
    topic: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebhooksArgs {
    action: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    target_path: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    allowed_methods: Option<Vec<String>>,
    #[serde(default)]
    rate_limit_per_min: Option<u32>,
    #[serde(default)]
    max_body_bytes: Option<usize>,
    #[serde(default)]
    allowed_ips: Option<Vec<String>>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    request_id: Option<String>,
}

/// A rota de cada ação, sem efeito: criar sem destino agenda na própria sessão de quem chama.
fn scheduled_request(a: ScheduledTasks, me: &str, voice: bool) -> Result<(Method, String, Option<Value>), String> {
    const ROOT: &str = "/api/scheduled-tasks";
    // Nulo: quem pede não tem conversa de onde herdar o agente.
    let creator = if voice { Value::Null } else { json!(me) };
    let action = a.action.as_str();
    let id = || a.id.as_deref().filter(|id| !id.is_empty()).map(segment)
        .ok_or_else(|| format!("scheduled_tasks {action}: informe `id` (o `id` da tarefa no `list`)"));
    let revision = || a.revision
        .ok_or_else(|| format!("scheduled_tasks {action}: informe `revision` (a da tarefa no `list`)"));
    Ok(match action {
        "list" => (Method::GET, format!("{ROOT}?webhooks=1"), None),
        "create" => {
            let mut task = a.task.clone().ok_or("scheduled_tasks create: informe `task` com name, prompt e schedule")?;
            if !task.contains_key("target") {
                if voice { return Err("scheduled_tasks create: quem chama (a voz ou o Assistente) não é sessão; informe `task.target`".into()); }
                task.insert("target".into(), json!({"kind": "session", "name": me}));
            }
            task.entry("enabled").or_insert(json!(true));
            task.insert("creator".into(), creator);
            if let Some(request_id) = &a.request_id { task.insert("request_id".into(), json!(request_id)); }
            (Method::POST, ROOT.to_owned(), Some(Value::Object(task)))
        }
        "update" => {
            let mut task = a.task.clone().ok_or("scheduled_tasks update: informe em `task` os campos que mudam")?;
            task.insert("revision".into(), json!(revision()?));
            task.insert("creator".into(), creator);
            (Method::PUT, format!("{ROOT}/{}", id()?), Some(Value::Object(task)))
        }
        "enable" => {
            let mut body = json!({"enabled": true, "revision": revision()?, "creator": creator});
            if let Some(confirmed) = a.task.as_ref().and_then(|task| task.get("confirm_paid")) { body["confirm_paid"] = confirmed.clone(); }
            (Method::PATCH, format!("{ROOT}/{}/enabled", id()?), Some(body))
        }
        "disable" => (Method::PATCH, format!("{ROOT}/{}/enabled", id()?), Some(json!({"enabled": false, "revision": revision()?}))),
        "delete" => (Method::DELETE, format!("{ROOT}/{}?revision={}", id()?, revision()?), None),
        "run" => (Method::POST, format!("{ROOT}/{}/run", id()?), None),
        "deliveries" => (Method::GET, format!("{ROOT}/{}/webhook/deliveries", id()?), None),
        "connect_github" => {
            let repo = a.repo.as_deref().filter(|repo| !repo.is_empty()).ok_or("scheduled_tasks connect_github: informe `repo` como dono/nome")?;
            (Method::POST, format!("{ROOT}/{}/webhook/github", id()?), Some(json!({"repo": repo})))
        }
        "connect_panel" => {
            let code = a.code.as_deref().filter(|code| !code.is_empty()).ok_or("scheduled_tasks connect_panel: informe em `code` o código que o painel mostrou")?;
            (Method::POST, format!("{ROOT}/{}/webhook/panel", id()?), Some(json!({"code": code})))
        }
        other => return Err(format!("scheduled_tasks: ação desconhecida `{other}` (list, create, update, enable, disable, delete, run, deliveries, connect_github, connect_panel)")),
    })
}

#[derive(Deserialize)]
struct ChildStatus { alvo: String, #[serde(default)] offset: Option<usize>, #[serde(default)] answer_key: Option<String> }

/// `answers` no formato do corpo do `/answer`, que confere cada item.
#[derive(Deserialize)]
struct ChildAnswer { alvo: String, interaction_id: String, answers: Vec<Value> }

#[derive(Deserialize)]
struct RequestSecret { label: String, reason: String, #[serde(default)] placeholder: Option<String> }

#[derive(Deserialize)]
struct ConnectAssistant { name: String, url: String }

#[derive(Deserialize)]
struct VaultExec { entry: String, env: String, command: String, reason: String, #[serde(default)] timeout_s: Option<u64> }

#[derive(Deserialize)]
struct VaultFile { entry: String, reason: String }

#[derive(Deserialize)]
struct VaultFill { entry: String, field: String, #[serde(rename = "ref")] target: String, reason: String }

const VAULT_NO_KEY: &str = "erro_cofre_sem_chave_sessao: o cofre só atende uma sessão identificada pela chave dela (X-Hangar-Key, \
a CP_SESSION_KEY); registre o MCP de novo (hangar-server mcp-register) e reabra a sessão";
/// O alvo que o cartão mostra cabe no limite da dona.
const TARGET_CHARS: usize = 2000;

#[derive(Deserialize)]
struct NewSession {
    nome: String, cwd: Option<String>, provider: Option<String>, engine: Option<String>, model: Option<String>, effort: Option<String>,
    permissao: Option<String>, headless: Option<bool>, #[serde(default)] read_only: bool, conta: Option<String>, jev: Option<bool>, code_mode: Option<bool>,
    service_tier: Option<String>, branch: Option<String>, #[serde(default)] new_branch: bool, base: Option<String>,
    codex_account: Option<String>, subagent_model: Option<String>, initial_prompt: Option<String>, engine_account: Option<String>,
    omp_profile: Option<String>, claude_customizations: Option<Value>, inherit: Option<bool>, #[serde(default)] remember_provider: bool,
    resume: Option<String>, link: Option<bool>, #[serde(default)] forcar_conta: bool, machine: Option<String>,
    #[serde(default)] subagent: bool, #[serde(default)] assistant_folder: bool,
    /// Fora do catálogo: só para recusar o que sessão viva ainda manda.
    bench_env: Option<Value>,
}

impl NewSession {
    /// O corpo da retomada; o que ela não aceita é recusado pelo nome.
    fn clone_for_resume(&self) -> Result<Value, String> {
        // O subagente pede a ligação sozinho: a recusa nomeia o que foi pedido.
        let unsupported = [("subagent", self.subagent), ("assistant_folder", self.assistant_folder), ("effort", self.effort.is_some()), ("permissao", self.permissao.is_some()), ("read_only", self.read_only),
            ("jev", self.jev.is_some()), ("code_mode", self.code_mode.is_some()), ("service_tier", self.service_tier.is_some()), ("branch", self.branch.as_deref().is_some_and(|b| !b.is_empty())),
            ("new_branch", self.new_branch), ("subagent_model", self.subagent_model.is_some()), ("initial_prompt", self.initial_prompt.is_some()),
            ("omp_profile", self.omp_profile.is_some()), ("claude_customizations", self.claude_customizations.is_some()),
            ("inherit", self.inherit.is_some()), ("remember_provider", self.remember_provider), ("link", self.link.is_some()), ("forcar_conta", self.forcar_conta),
            ("machine", self.machine.is_some())];
        if let Some((key, _)) = unsupported.iter().find(|(_, set)| *set) { return Err(format!("{key} não combina com resume")); }
        let mut body = json!({"name": self.nome});
        for (key, value) in [("provider", &self.provider), ("engine", &self.engine), ("model", &self.model), ("config_dir", &self.conta),
                             ("codex_account", &self.codex_account), ("engine_account", &self.engine_account)] {
            if let Some(value) = value { body[key] = json!(value); }
        }
        if let Some(headless) = self.headless { body["headless"] = json!(headless); }
        Ok(body)
    }

    /// O corpo do `POST /api/sessions` com o que veio explícito; `creator` é desta máquina e quem chama acrescenta.
    fn create_body(self, cwd: String) -> Value {
        let mut body = json!({"name": self.nome});
        if self.assistant_folder { body["assistant_folder"] = json!(true); } else { body["cwd"] = json!(cwd); }
        let optional = [("provider", self.provider.map(Value::from)), ("engine", self.engine.map(Value::from)), ("model", self.model.map(Value::from)),
            ("effort", self.effort.map(Value::from)), ("permission_mode", self.permissao.map(Value::from)), ("headless", self.headless.map(Value::from)),
            ("config_dir", self.conta.map(Value::from)), ("jev", self.jev.map(Value::from)), ("code_mode", self.code_mode.map(Value::from)),
            ("inherit", self.inherit.map(Value::from)), ("link", self.link.map(Value::from)), ("service_tier", self.service_tier.map(Value::from)),
            ("branch", self.branch.filter(|b| !b.is_empty()).map(Value::from)), ("base", self.base.filter(|b| !b.is_empty()).map(Value::from)),
            ("codex_account", self.codex_account.map(Value::from)), ("subagent_model", self.subagent_model.map(Value::from)),
            ("initial_prompt", self.initial_prompt.map(Value::from)), ("engine_account", self.engine_account.map(Value::from)),
            ("omp_profile", self.omp_profile.map(Value::from)), ("claude_customizations", self.claude_customizations),
            ("read_only", self.read_only.then_some(Value::Bool(true))), ("new_branch", self.new_branch.then_some(Value::Bool(true))),
            ("remember_provider", self.remember_provider.then_some(Value::Bool(true))), ("force_account", self.forcar_conta.then_some(Value::Bool(true))),
            ("machine", self.machine.filter(|m| !m.is_empty()).map(Value::from)),
            ("subagent", self.subagent.then_some(Value::Bool(true)))];
        for (key, value) in optional {
            if let Some(value) = value { body[key] = value; }
        }
        body
    }
}

/// `servidor::nome` → `Some((servidor, nome))`; nome sem `::` é desta máquina.
pub(super) fn remote_target(nome: &str) -> Result<Option<(String, String)>, String> {
    let Some((server, name)) = nome.split_once("::") else { return Ok(None) };
    if server.is_empty() || name.is_empty() || name.contains("::") {
        fail("invalid_target_name");
        return Err(format!("nome inválido '{nome}': use servidor::nome (um '::' só)"));
    }
    Ok(Some((server.to_owned(), name.to_owned())))
}

/// Nome amigável da conta usada na sessão criada, para a resposta do `new_session` sempre dizer qual conta abriu
/// (inclusive a padrão do Antigravity, cujo `config_dir` é `null`, e provedores de conta única).
fn account_label_from_created(info: &Value) -> String {
    match info["provider"].as_str() {
        Some("antigravity") => crate::accounts::antigravity::account_name_from_config_dir(info["config_dir"].as_str()),
        Some("codex") => info["codex_account"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_owned(),
        Some("claude" | "pi" | "omp") => {
            let dir = info["config_dir"].as_str().map(str::trim).filter(|s| !s.is_empty());
            match dir {
                None => "default".to_owned(),
                Some(path) => {
                    let clean = path.replace('\\', "/");
                    let base = clean.rsplit('/').next().unwrap_or(path);
                    match base.strip_prefix(".claude-") {
                        Some(name) if !name.is_empty() => name.to_owned(),
                        _ if base == ".claude" => "default".to_owned(),
                        _ => base.to_owned(),
                    }
                }
            }
        }
        _ => "default".to_owned(),
    }
}

/// A resposta da criação, igual para esta e para outra máquina. `asked`: `link: true`, o único cuja falha é erro.
fn created(info: &Value, server: Option<&str>, asked: bool) -> Outcome {
    let mut out = json!({"name": info["name"], "cwd": info["cwd"], "provider": info["provider"], "headless": info["headless"],
        // Volta na resposta para que herdar errado nunca passe despercebido.
        "config_dir": info["config_dir"], "account_source": info["account_source"],
        "account": account_label_from_created(info)});
    if let Some(server) = server { out["server"] = json!(server); }
    if info["avisos"].as_array().is_some_and(|a| !a.is_empty()) { out["avisos"] = info["avisos"].clone(); }
    if info["placement"].is_object() { out["placement"] = info["placement"].clone(); }
    // O nome para `send`, `close_session` e `interrupt`: com a máquina quando a sessão abriu noutra.
    let name = info["name"].as_str().unwrap_or_default();
    out["target"] = match (info["target"].as_str(), server) {
        (Some(target), _) => json!(target),
        (None, Some(server)) => json!(format!("{server}::{name}")),
        (None, None) => json!(name),
    };
    // A sessão abriu: o erro diz isso e leva a resposta inteira, para nada se perder.
    if let Some(e) = info.get("link_error").filter(|e| asked && !e.is_null()) {
        fail("link_failed");
        let what = if e["uncertain"] == true { "abriu, mas a ligação não se confirmou (pode estar ligada sem o retorno sozinho)" } else { "abriu SEM a ligação" };
        return Err(format!("sessão '{}' {what}: {}: {} — {out}",
            info["name"].as_str().unwrap_or_default(), e["code"].as_str().unwrap_or_default(), e["detail"].as_str().unwrap_or_default()));
    }
    Ok(dict(out))
}

/// `new_session` com `servidor::nome`: abre lá, pela API de lá (`peers.json`), com as contas e os padrões de lá, como
/// `hangar-send --new servidor::nome`. Vai só o que veio explícito: nada herda de quem chama noutra máquina.
async fn remote_session(peers: &PeerClient, server: &str, mut a: NewSession) -> Outcome {
    if a.inherit == Some(true) { fail("remote_inherit_refused"); return Err("inherit não vale noutra máquina: lá nada herda de quem chama".into()); }
    a.inherit = None;
    let resume = a.resume.clone().filter(|s| !s.is_empty());
    // Sem pasta, a home de lá: o servidor de lá expande o `~`.
    let cwd = a.cwd.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| "~".into());
    let call = move |method, path: String, body: Option<Value>| async move {
        peers.call(server, method, &path, body.as_ref()).await.map(|v| v.unwrap_or(Value::Null)).map_err(|e| peer_failed(&e, server))
    };
    if let Some(conta) = a.conta.clone().filter(|c| !c.is_empty()) {
        use crate::accounts::on_peer::{NotFound, find};
        use crate::session_open::AgentProvider;
        let antigravity = a.provider.as_deref() == Some("antigravity");
        let provider = if antigravity { AgentProvider::Antigravity } else { AgentProvider::Claude };
        let found = find(peers, server, provider, &conta).await.map_err(|error| match error {
            NotFound::Unread(error) => peer_failed(&error, server),
            NotFound::Unknown(msg) => { fail("remote_account_unknown"); msg }
        })?;
        // A retomada não conhece o nome `default`: lá a padrão é a conta omitida.
        a.conta = Some(found).filter(|found| resume.is_none() || !antigravity || found != crate::accounts::antigravity::DEFAULT_ID);
    }
    if let Some(sid) = resume {
        let info = call(reqwest::Method::POST, format!("/api/archive/-/{}/resume", segment(&sid)), Some(a.clone_for_resume()?)).await?;
        return Ok(resumed(&info, Some(server)));
    }
    let peers = peers.with_message_source(MessageContext::current().wire_source());
    let asked = a.link == Some(true);
    let info = crate::placement::forward::open(&peers, server, &a.create_body(cwd), false).await
        .map_err(|e| {
            let text = crate::placement::forward::failure_text(server, &e);
            fail(if crate::placement::forward::certain(&e) { e.code() } else { "placement_uncertain" });
            text
        })?;
    created(&info, Some(server), asked)
}

/// Para quem vai o `close_session`: `(servidor, nome)`, sem servidor quando é desta máquina. O id daqui
/// fica aqui, senão `<id>::eu` escapava da recusa de fechar a si mesma.
fn close_target(alvo: &str, own_server: &str) -> Result<(Option<String>, String), String> {
    Ok(match remote_target(alvo)? {
        Some((server, name)) if server != own_server => (Some(server), name),
        Some((_, name)) => (None, name),
        None => (None, alvo.to_owned()),
    })
}

fn format_session_row(s: &Value, server: Option<&str>, me: Option<&str>, is_local: bool) -> Value {
    let name = s["name"].as_str().unwrap_or_default();
    let target = match server.filter(|_| !is_local) {
        Some(srv) => format!("{srv}::{name}"),
        None => name.to_owned(),
    };
    let mut row = json!({
        "name": name,
        "target": target,
        "state": s["state"],
        "cwd": s["cwd"],
        "provider": s["provider"],
        "headless": s["headless"],
        "voce": is_local && me == Some(name),
        "grupo": s["pair_gid"],
        // Membro de outra máquina vem como `servidor::sessao`; `dona` só em grupo entre máquinas.
        "membros": s["pair_peers"],
        "dona": s["pair_owner"],
        // A filha ligada diz quem a abriu (ou de quem ficou sem, se ele fechou), e a pergunta aberta dela
        // aparece sem abrir a conversa.
        "linked_by": s["linked_by"],
        "question": s["question"],
        "orphaned_from": s["orphaned_from"],
    });
    if let Some(srv) = server.filter(|s| !s.is_empty()) {
        row["server"] = json!(srv);
    }
    if let Some(desc) = s["description"].as_str().filter(|d| !d.is_empty()) {
        row["description"] = json!(desc);
    }
    if s["subagent"] == true { row["subagent"] = json!(true); }
    if let Some(branch) = s["branch"].as_str().filter(|b| !b.is_empty()) {
        row["branch"] = json!(branch);
    }
    row
}

/// O `user-agent` que o diário grava como `cliente`.
fn mcp_agent(caller: &str) -> String { format!("hangar-mcp (de {caller})") }

/// `close_session` com `servidor::sessao`: fecha lá, pela rota de lá (`peers.json`), como
/// `hangar-send --close servidor::sessao`. Par externo não está no `peers.json`: sessão de outra pessoa não fecha.
async fn remote_close(peers: &PeerClient, server: &str, name: &str, caller: &str) -> Outcome {
    // O DELETE responde ok para nome que não existe: nome errado não pode virar "fechada".
    let rows = peers.call(server, reqwest::Method::GET, "/api/sessions", None).await.map_err(|e| peer_failed(&e, server))?;
    if !rows.as_ref().and_then(Value::as_array).is_some_and(|rows| rows.iter().any(|s| s["name"] == name)) {
        return Err(format!("sessão '{name}' não existe em '{server}' (`hangar-send --list`)"));
    }
    let resp = peers.call_as(&mcp_agent(caller), server, reqwest::Method::DELETE, &format!("/api/sessions/{}", segment(name)), None).await.map_err(|e| {
        // Sem resposta legível o fechamento pode ter acontecido: quem repete ouviria "não existe" sem entender.
        let text = peer_failed(&e, server);
        if e.is_transport() { format!("{text} — a sessão pode ter fechado lá: confira com `hangar-send --list`") } else { text }
    })?;
    let mut out = Map::from_iter([("server".to_owned(), json!(server))]);
    if let Some(Value::Object(fields)) = resp { out.extend(fields); }
    Ok(dict(Value::Object(out)))
}

/// A resposta da retomada do Arquivo, igual para esta e para outra máquina.
fn resumed(info: &Value, server: Option<&str>) -> CallToolResult {
    let mut out = json!({"name": info["name"], "cwd": info["cwd"], "provider": info["provider"], "headless": info["headless"]});
    if let Some(server) = server { out["server"] = json!(server); }
    // O aviso de troca de conta por cota é a única notícia de que a sessão nasceu noutra conta.
    if info["avisos"].as_array().is_some_and(|a| !a.is_empty()) { out["avisos"] = info["avisos"].clone(); }
    dict(out)
}

#[derive(Deserialize)]
struct BrowserOpen { url: String, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct BeforeAfter { #[serde(default)] title: Option<String>, before: PathBuf, after: PathBuf }

/// A página de antes e depois; a pasta das cópias vive até a publicação.
async fn before_after_page(screens: Vec<BeforeAfter>) -> Result<(String, tempfile::TempDir), String> {
    if acting_guest().is_some() { return Err("erro_pagina_invalida: na sessão de convidado passe html, não before_after".into()); }
    let screens: Vec<_> = screens.into_iter()
        .map(|s| crate::pages::before_after::Screen { title: s.title.unwrap_or_default(), before: s.before, after: s.after }).collect();
    tokio::task::spawn_blocking(move || {
        let spare = tempfile::tempdir().map_err(|e| format!("erro_pagina_invalida: pasta temporária: {e}"))?;
        let html = crate::pages::before_after::page(&screens, spare.path()).map_err(|e| format!("erro_pagina_invalida: {e}"))?;
        Ok((html, spare))
    }).await.map_err(|_| "erro_pagina_invalida: a leitura das imagens caiu no servidor".to_owned())?
}

/// Há modelo que manda objeto aninhado como texto JSON.
fn presentation_spec(spec: Value) -> Value {
    match spec { Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)), spec => spec }
}

#[derive(Deserialize)]
struct HtmlRender { title: String, html: Option<String>, path: Option<String>, url: Option<String>, before_after: Option<Vec<BeforeAfter>>, presentation: Option<Value>, height: Option<i64>, #[serde(default)] draft: bool,
    #[serde(default)] own_theme: bool, width: Option<i64>, theme: Option<String>, #[serde(default)] sessao: String }

/// O documento do `path`: o agente que já gravou a página não a reescreve inteira na chamada nem sobe servidor para ela.
/// Na sessão de convidado não vale: a leitura seria feita por este processo, com o acesso do dono ao disco.
async fn page_file(path: String) -> Result<String, String> {
    if acting_guest().is_some() { return Err("erro_pagina_invalida: na sessão de convidado passe html, não path".into()); }
    let path = PathBuf::from(path);
    if !path.is_absolute() || !nav::is_html(&path) {
        return Err("erro_pagina_invalida: path precisa ser o caminho absoluto de um .html ou .htm".into());
    }
    match tokio::task::spawn_blocking(move || crate::pages::routes::read_html(&path)).await {
        Ok(read) => read.map_err(|refusal| format!("erro_pagina_invalida: {}", refusal.msg)),
        Err(_) => Err("erro_pagina_invalida: a leitura do arquivo caiu no servidor".into()),
    }
}

#[derive(Deserialize)]
struct Browser { verbo: String, args: Option<Value>, aba: Option<i64>, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct VisualCheck { state: String, url: Option<String>, #[serde(default)] wait_for: Option<String>, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct Batch { #[serde(deserialize_with = "steps")] passos: Vec<Map<String, Value>>, #[serde(default)] sessao: String }

/// `passos` em lista ou no texto JSON dela, como alguns modelos mandam.
fn steps<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Vec<Map<String, Value>>, D::Error> {
    use serde::de::Error;
    let raw = match Value::deserialize(de)? {
        Value::String(text) => serde_json::from_str(&text).map_err(D::Error::custom)?,
        other => other,
    };
    serde_json::from_value(raw).map_err(D::Error::custom)
}

#[derive(Deserialize)]
struct Goal { objetivo: String, dados: Option<Map<String, Value>>, #[serde(default = "fifteen")] passos: i64,
    #[serde(default)] refazer: bool, #[serde(default)] pasta: String, #[serde(default)] permitir_risco: bool,
    #[serde(default)] sessao: String }

impl Goal {
    /// Os argumentos do `hangar-preview objetivo`, sem a sessão e o cwd, que o servidor resolve.
    fn cli_args(&self) -> Vec<String> {
        let mut args = vec!["objetivo".to_owned(), self.objetivo.clone(), "--passos".into(), self.passos.clamp(1, 40).to_string()];
        if let Some(dados) = self.dados.as_ref().filter(|d| !d.is_empty()) { args.extend(["--dados".into(), dumps_unicode(&Value::Object(dados.clone()), false)]); }
        if self.refazer { args.push("--refazer".into()); }
        if self.permitir_risco { args.push("--permitir-risco".into()); }
        if !self.pasta.trim().is_empty() { args.extend(["--pasta".into(), self.pasta.trim().to_owned()]); }
        args
    }
}

fn fifteen() -> i64 { 15 }

#[derive(Deserialize)]
struct Check { estado: String, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct MissionEvidence { caminho: String, #[serde(default)] legenda: String }

#[derive(Deserialize)]
struct Mission { etapa: Option<String>, nota: Option<String>, #[serde(default)] evidencias: Vec<MissionEvidence>, #[serde(default)] sessao: String }

#[derive(Deserialize)]
struct WhatsAppChats { query: Option<String>, limit: Option<u32> }

#[derive(Deserialize)]
struct WhatsAppRead { chat: String, since: Option<String>, until: Option<String>, before_id: Option<String>, limit: Option<u32> }

#[derive(Deserialize)]
struct WhatsAppSearch { query: String, chat: Option<String>, limit: Option<u32> }

#[derive(Deserialize)]
struct WhatsAppMedia { chat: String, id: Option<String>, since: Option<String> }

#[derive(Deserialize)]
struct WhatsAppDraft { chat: String, text: String, file: Option<String>, reply_to: Option<String> }

// A rota de cada tool do WhatsApp, a mesma no despacho e no teste.
impl WhatsAppChats {
    fn path(&self) -> String { hangar_whatsapp::api_path("chats", &[("q", opt(&self.query)), ("limit", &limit_text(self.limit))]) }
}

impl WhatsAppRead {
    fn path(&self) -> String {
        hangar_whatsapp::api_path("messages", &[("chat", &self.chat), ("since", opt(&self.since)), ("until", opt(&self.until)),
            ("before_id", opt(&self.before_id)), ("limit", &limit_text(self.limit))])
    }
}

impl WhatsAppSearch {
    fn path(&self) -> String {
        hangar_whatsapp::api_path("search", &[("q", &self.query), ("chat", opt(&self.chat)), ("limit", &limit_text(self.limit))])
    }
}

impl WhatsAppDraft {
    /// O corpo do `POST /api/whatsapp/outbox`: `origin` e `origin_cwd` vêm da sessão, nunca do modelo.
    fn body(self, origin: String, cwd: Option<String>) -> Value {
        let mut body = json!({"chat": self.chat, "text": self.text, "origin": origin});
        for (field, value) in [("file", self.file), ("reply_to", self.reply_to), ("origin_cwd", cwd)] {
            if let Some(value) = value.filter(|v| !v.is_empty()) { body[field] = json!(value); }
        }
        body
    }
}

impl WhatsAppMedia {
    fn body(self) -> Value {
        let mut body = json!({"chat": self.chat});
        if let Some(id) = self.id.filter(|v| !v.is_empty()) { body["id"] = json!(id); }
        if let Some(since) = self.since.filter(|v| !v.is_empty()) { body["since"] = json!(since); }
        body
    }
}

fn opt(value: &Option<String>) -> &str { value.as_deref().unwrap_or_default() }

fn limit_text(limit: Option<u32>) -> String { limit.map(|n| n.to_string()).unwrap_or_default() }

/// Argumento do verbo: texto ou número, como o `list[str | int]` do Python.
fn verb_args(raw: &[Value]) -> Result<Vec<String>, String> {
    raw.iter().map(|a| match a {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Ok(n.to_string()),
        other => { fail("invalid_verb_args"); Err(format!("argumento de verbo inválido: {other}")) }
    }).collect()
}

/// Os `args` do verbo; um valor solto (`"@e1"`) vale como lista de um item.
fn step_args(raw: Option<&Value>) -> Result<Vec<String>, String> {
    match raw {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => verb_args(items),
        Some(one) => verb_args(std::slice::from_ref(one)),
    }
}

/// O verbo que `browser`/`browser_batch` não mandam. `fill-secret` sai só do `vault_fill`, com o valor fora dos args.
fn verb_refusal(verb: &str) -> Option<String> {
    let refusal = if verb == "fill-secret" { Some("erro_cofre_so_vault_fill: fill-secret só pela tool vault_fill".into()) }
        else { (!nav::VERBS.contains(&verb)).then(|| format!("verbo desconhecido: {verb} (aceitos: {})", nav::VERBS.join(", "))) };
    if refusal.is_some() { fail("unknown_verb"); }
    refusal
}

/// `interrupt`, `child_status` e `child_answer`: a voz não abre filha ligada (nasce sem `creator`), e Esc na própria
/// sessão mataria o turno de quem chama. `sid`: o id desta máquina, que no `alvo` também quer dizer esta.
fn interrupt_caller_refusal(me: &str, voice: bool, alvo: &str, sid: &str) -> Option<String> {
    if voice { fail("voice_has_no_child"); return Some("recusado: a voz não tem filha ligada; só a sessão que abriu a filha a alcança".into()); }
    (alvo == me || (!sid.is_empty() && alvo == format!("{sid}::{me}"))).then(|| { fail("self_target"); format!("recusado: '{alvo}' é esta sessão") })
}

/// `child_status` e `child_answer`: a voz não abre filha ligada e a própria sessão nunca é alvo.
fn child_caller_refusal(me: &str, voice: bool, alvo: &str, sid: &str) -> Option<String> {
    interrupt_caller_refusal(me, voice, alvo, sid)
}

/// O vínculo só vale com o pai ainda no grupo da filha: sair do grupo desfaz o poder sobre ela. `code` é o da tool.
fn link_refusal(me: &str, alvo: &str, sidecar: Option<&Sidecar>, code: &str) -> Option<String> {
    (sidecar.and_then(Sidecar::linked_parent) != Some(me)).then(|| {
        fail("erro_nao_ligada");
        format!("{code}: '{alvo}' não é filha ligada a você (aberta por você com new_session sem `link: false`, ou ligada por `pair`)")
    })
}

/// Só a pergunta (`AskUserQuestion`) é do pai; menu da TUI, aprovação de plano e permissão são do dono. Tipo
/// desconhecido segue à rota, que confere a identidade e só responde pergunta.
pub(crate) fn answer_refusal(kind: Option<&InteractionKind>, alvo: &str) -> Option<String> {
    matches!(kind, Some(InteractionKind::Menu | InteractionKind::Approval)).then(|| { fail("erro_permissao_do_dono"); format!(
        "erro_permissao_do_dono: o pedido aberto em '{alvo}' é menu ou permissão, e quem decide é o dono no app; child_answer só responde pergunta") })
}

/// O corpo da resposta escrita sem confirmação, igual na tool e na rota do `hangar-send --responder`.
pub(crate) fn answer_unconfirmed() -> Value {
    json!({"sent": true, "confirmed": false, "message": "enviada, sem confirmação; não tente de novo"})
}

/// Sem confirmação a escrita já foi feita (o Codex com terminal não diz quem resolveu): é resultado, não erro,
/// para o pai não repetir.
pub(crate) fn unconfirmed(status: u16, value: &Value) -> bool {
    status == 409 && value["detail"]["code"] == "erro_sem_confirmacao_resposta"
}

pub(super) fn answer_outcome(status: u16, value: Value) -> Outcome {
    if (200..300).contains(&status) { return Ok(dict(value)); }
    if unconfirmed(status, &value) { return Ok(dict(answer_unconfirmed())); }
    Err(coded(status, &value))
}

/// Janelas do histórico lidas para trás até a última mensagem do usuário: a resposta final é a do turno que ela abriu.
/// O histórico inteiro de uma conversa longa passaria do teto do corpo da rota.
const CHILD_WINDOWS: [usize; 2] = [400, 4000];

/// A rota junta a fila do Hangar e as notas dos avisos da CLI; o retorno lê sem elas. Mantidas, a nota viraria a
/// resposta e o recado ainda na fila abriria um turno vazio, e `returned` não bateria com o `returned_key` gravado.
/// `queued-agent:` e afins (com `:`) vêm do próprio transcript e ficam.
pub(crate) fn transcript_only(e: &ChatEvent) -> bool {
    let queued = e.id.starts_with("local-") || e.id.strip_prefix("queued-").is_some_and(|rest| !rest.contains(':'));
    !queued && !crate::transcript::is_cli_note(&e.id)
}

/// O 404 da rota do histórico para sessão sem transcript.
fn not_born_yet(status: u16, value: &Value) -> bool {
    status == 404 && value["detail"]["code"] == "erro_sessao_inexistente"
}

/// Uma página da resposta final, contada em `char`; `offset` além do fim volta página vazia. `key` é a identidade da
/// resposta: a página seguinte pedida com ela não junta o pedaço de outra.
pub(super) fn answer_page(text: &str, offset: usize, key: &str) -> Value {
    let total = text.chars().count();
    let page: String = text.chars().skip(offset).take(link_return::MAX_CHARS).collect();
    let end = offset.saturating_add(link_return::MAX_CHARS);
    json!({"text": page, "offset": offset, "total_chars": total, "next_offset": (end < total).then_some(end), "answer_key": key})
}

/// O que a voz chama também fora de uma fala do dono: só lê, ou confere e recusa por conta própria. O resto muda algo, e quem o pede
/// sem ele falar é um texto lido.
fn voice_reads(name: &str, raw: &JsonObject) -> bool {
    let action = raw.get("action").and_then(Value::as_str);
    match name {
        "who_am_i" | "sessions" | "child_status" | "machines" | "accounts" | "memory_search" | "memory_read" | "fleet_search" | "session_read"
            | "remote_read" | "remote_list" | "remote_status" | "vault_list" | "whatsapp_chats" | "whatsapp_read" | "whatsapp_search"
            | "integrations_list" | "integration_tools" | "org_members" | "hangar_help" => true,
        "integration_call" | "close_session" => true,
        "contract" => raw.get("conteudo").is_none_or(Value::is_null),
        "scheduled_tasks" => matches!(action, Some("list" | "deliveries")),
        "theme" => matches!(action, Some("schema" | "list")),
        "music" => action == Some("state"),
        "webhooks" => matches!(action, Some("list" | "requests")),
        _ => name.starts_with("int__"),
    }
}

/// O texto da resposta `key` voltou ao pai: o aviso de que ela não voltou grava a mesma chave e não conta.
fn returned_text(link: Option<&link_state::LinkReturn>, key: &str) -> bool {
    link.is_some_and(|l| l.returned_key.as_deref() == Some(key) && !l.returned_notice)
}

/// No lugar da resposta `key` o pai recebeu um aviso: sem resposta, laço ou turno longo demais para conferir
/// (`unchecked`: a chave desse aviso, quando o pedido do turno não foi achado).
fn notified_instead(link: Option<&link_state::LinkReturn>, key: &str, unchecked: Option<&str>) -> bool {
    link.is_some_and(|l| l.returned_notice && l.returned_key.as_deref().is_some_and(|k| k == key || Some(k) == unchecked))
}

impl Tools {
    pub fn new(st: Arc<AppState>, api: Router) -> Self {
        let http = crate::http_client().no_proxy().build().expect("cliente http do MCP");
        let server_id = st.current_server_id();
        Self {
            st,
            api,
            http,
            server_id,
            pinned_tools: mcp_integrations::PinnedToolIndex::default(),
        }
    }

    /// Lista as ferramentas de integrações fixadas visíveis para quem chama.
    pub(super) async fn list_pinned_tools(&self, headers: &HeaderMap) -> Vec<rmcp::model::Tool> {
        mcp_integrations::list_pinned_tools(&self.st, &self.api, &self.pinned_tools, headers).await
    }

    /// `draft`: o andamento do `whatsapp_draft`, lido pelo cancelamento em `mod.rs`.
    /// `external_started`: sinaliza quando `clients.call_tool` já enviou a chamada ao MCP externo.
    pub async fn call(
        &self,
        name: &str,
        raw: JsonObject,
        headers: &HeaderMap,
        draft: Option<Arc<outbox::Progress>>,
        external_started: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> CallToolResult {
        let external_started = external_started.unwrap_or_default();
        let guest = match self.calling_guest(headers).await {
            Ok(guest) => guest,
            Err(Unknown::Caller(msg)) => return CallToolResult::error(vec![ContentBlock::text(msg)]),
            // Sessão identificada sem saber de quem é: corromper o arquivo não a leva ao que é do dono.
            Err(Unknown::Guests(_)) if matches!(name, "who_am_i" | "sessions" | "hangar_help")
                // `path`, `before_after` e `presentation` leriam o disco com o acesso do dono.
                || name == "html_render" && ["path", "before_after", "presentation"].iter().all(|key| raw.get(*key).is_none_or(Value::is_null)) => None,
            Err(Unknown::Guests(msg)) => return CallToolResult::error(vec![ContentBlock::text(msg)]),
        };
        if guest.is_some() && !guest_tool(name) {
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "erro_fora_do_convidado: {name} é só do dono; a sessão de convidado não o usa"))]);
        }
        if guest.is_none() && let Some(what) = crate::night::owner_only_tool(name, &raw) {
            let refusal = match self.resolve(headers).await {
                Ok((caller, origin)) if origin.is_session() => crate::night::refuse(&self.st, &caller, what, name.to_owned()).await,
                Ok(_) => None,
                Err(_) => crate::night::refuse_unidentified(&self.st, name).await,
            };
            if let Some(refusal) = refusal { return CallToolResult::error(vec![ContentBlock::text(refusal)]); }
        }
        if headers.contains_key("x-hangar-voice") && !voice_reads(name, &raw)
            && !self.st.voice.spoken_turn().load(std::sync::atomic::Ordering::Acquire)
            && matches!(self.resolve(headers).await, Ok((_, Origin::Voice))) {
            fail("voice_not_asked");
            return CallToolResult::error(vec![ContentBlock::text(format!(
                "voice_not_asked: {name} muda algo e a voz só faz isso no pedido falado do dono; nada foi feito"))]);
        }
        let outcome = GUEST.scope(guest, async move { match name {
            "who_am_i" => self.who_am_i(headers).await,
            "sessions" => match args(name, raw) { Ok(a) => self.sessions(headers, a).await, Err(e) => Err(e) },
            "machines" => match args(name, raw) { Ok(a) => self.machines(headers, a).await, Err(e) => Err(e) },
            "accounts" => match args(name, raw) { Ok(a) => self.accounts(headers, a).await, Err(e) => Err(e) },
            "account_order" => match args(name, raw) { Ok(a) => self.account_order(headers, a).await, Err(e) => Err(e) },
            "memory_search" | "memory_read" | "memory_save" | "memory_forget" =>
                self.memory(headers, name, raw).await,
            "fleet_search" => match args(name, raw) { Ok(a) => super::fleet::fleet_search(self, headers, a).await, Err(e) => Err(e) },
            "session_read" => match args(name, raw) { Ok(a) => super::fleet::session_read(self, headers, a).await, Err(e) => Err(e) },
            "remote_read" => match args(name, raw) { Ok(a) => super::remote_fs::remote_read(self, headers, a).await, Err(e) => Err(e) },
            "remote_list" => match args(name, raw) { Ok(a) => super::remote_fs::remote_list(self, headers, a).await, Err(e) => Err(e) },
            "remote_status" => match args(name, raw) { Ok(a) => super::remote_fs::remote_status(self, headers, a).await, Err(e) => Err(e) },
            "send" => match args(name, raw) { Ok(a) => self.send(headers, a).await, Err(e) => Err(e) },
            "group" => match args(name, raw) { Ok(a) => self.group(headers, a).await, Err(e) => Err(e) },
            "pair" => match args(name, raw) { Ok(a) => self.pair(headers, a).await, Err(e) => Err(e) },
            "unpair" => match args::<OnlySession>(name, raw) { Ok(a) => self.unpair(headers, &a.sessao).await, Err(e) => Err(e) },
            "contract" => match args(name, raw) { Ok(a) => self.contract(headers, a).await, Err(e) => Err(e) },
            "new_session" => match args(name, raw) { Ok(a) => self.new_session(headers, a).await, Err(e) => Err(e) },
            "close_session" => match args::<Close>(name, raw) { Ok(a) => self.close_session(headers, &a.alvo).await, Err(e) => Err(e) },
            "interrupt" => match args::<Close>(name, raw) { Ok(a) => self.interrupt(headers, &a.alvo).await, Err(e) => Err(e) },
            "child_status" => match args(name, raw) { Ok(a) => self.child_status(headers, a).await, Err(e) => Err(e) },
            "child_answer" => match args(name, raw) { Ok(a) => self.child_answer(headers, a).await, Err(e) => Err(e) },
            "browser_open" => match args(name, raw) { Ok(a) => self.browser_open(headers, a).await, Err(e) => Err(e) },
            "html_render" => match args(name, raw) { Ok(a) => self.html_render(headers, a).await, Err(e) => Err(e) },
            "browser" => match args(name, raw) { Ok(a) => self.browser(headers, a).await, Err(e) => Err(e) },
            "browser_batch" => match args(name, raw) { Ok(a) => self.browser_batch(headers, a).await, Err(e) => Err(e) },
            "browser_goal" => match args(name, raw) { Ok(a) => self.browser_goal(headers, a).await, Err(e) => Err(e) },
            "browser_check" => match args(name, raw) { Ok(a) => self.browser_check(headers, a).await, Err(e) => Err(e) },
            "visual_check" => match args(name, raw) { Ok(a) => self.visual_check(headers, a).await, Err(e) => Err(e) },
            "request_secret" => match args(name, raw) { Ok(a) => self.request_secret(headers, a).await, Err(e) => Err(e) },
            "connect_assistant" => match args(name, raw) { Ok(a) => self.connect_assistant(headers, a).await, Err(e) => Err(e) },
            "mission" => match args(name, raw) { Ok(a) => self.mission(headers, a).await, Err(e) => Err(e) },
            "scheduled_tasks" => match args(name, raw) { Ok(a) => self.scheduled_tasks(headers, a).await, Err(e) => Err(e) },
            "notify_owner" => match args(name, raw) { Ok(a) => self.notify_owner(headers, a).await, Err(e) => Err(e) },
            "theme" => match args(name, raw) { Ok(a) => self.theme(headers, a).await, Err(e) => Err(e) },
            "music" => match args(name, raw) { Ok(a) => self.music(headers, a).await, Err(e) => Err(e) },
            "session_description" => match args(name, raw) { Ok(a) => self.session_description(headers, a).await, Err(e) => Err(e) },
            "session_rename" => match args(name, raw) { Ok(a) => self.session_rename(headers, a).await, Err(e) => Err(e) },
            "continue_on_machine" => match args(name, raw) { Ok(a) => self.continue_on_machine(headers, a).await, Err(e) => Err(e) },
            "vault_list" => self.vault_list(headers).await,
            "vault_exec" => match args(name, raw) { Ok(a) => self.vault_exec(headers, a).await, Err(e) => Err(e) },
            "vault_file" => match args(name, raw) { Ok(a) => self.vault_file(headers, a).await, Err(e) => Err(e) },
            "vault_fill" => match args(name, raw) { Ok(a) => self.vault_fill(headers, a).await, Err(e) => Err(e) },
            "whatsapp_chats" => match args::<WhatsAppChats>(name, raw) {
                Ok(a) => self.whatsapp(headers, Method::GET, &a.path(), None, Trim::Tail("chats")).await,
                Err(e) => Err(e),
            },
            "whatsapp_read" => match args::<WhatsAppRead>(name, raw) {
                Ok(a) => self.whatsapp(headers, Method::GET, &a.path(), None, Trim::OldestFirst("messages")).await,
                Err(e) => Err(e),
            },
            "whatsapp_search" => match args::<WhatsAppSearch>(name, raw) {
                Ok(a) => self.whatsapp(headers, Method::GET, &a.path(), None, Trim::Tail("messages")).await,
                Err(e) => Err(e),
            },
            "whatsapp_request_media" => match args::<WhatsAppMedia>(name, raw) {
                Ok(a) => self.whatsapp(headers, Method::POST, "/api/whatsapp/media/request", Some(a.body()), Trim::None).await,
                Err(e) => Err(e),
            },
            "whatsapp_draft" => match args::<WhatsAppDraft>(name, raw) {
                Ok(a) => self.whatsapp_draft(headers, a, draft.unwrap_or_default()).await,
                Err(e) => Err(e),
            },
            "integrations_list" => match args::<mcp_integrations::IntegrationsListArgs>(name, raw) {
                Ok(a) => mcp_integrations::integrations_list(&self.st, &self.api, headers, a).await.map(dict),
                Err(e) => Err(e),
            },
            "integration_tools" => match args::<mcp_integrations::IntegrationToolsArgs>(name, raw) {
                Ok(a) => mcp_integrations::integration_tools(&self.st, &self.api, headers, a).await.map(dict),
                Err(e) => Err(e),
            },
            "integration_call" => match args::<mcp_integrations::IntegrationCallArgs>(name, raw) {
                Ok(a) => mcp_integrations::integration_call(&self.st, &self.api, &self.server_id, headers, a, external_started).await,
                Err(e) => Err(e),
            },
            "org_members" => match args::<OrgMembersArgs>(name, raw) {
                Ok(a) => self.org_members(headers, a).await,
                Err(e) => Err(e),
            },
            "org_pair_request" => match args::<OrgPairRequestArgs>(name, raw) {
                Ok(a) => self.org_pair_request(headers, a).await,
                Err(e) => Err(e),
            },
            "webhooks" => match args::<WebhooksArgs>(name, raw) {
                Ok(a) => self.webhooks(headers, a).await,
                Err(e) => Err(e),
            },
            "hangar_help" => match args::<HelpArgs>(name, raw) {
                Ok(a) => {
                    let show_ardia = acting_guest().is_none() && self.feature_flags_async().await.ardia;
                    Ok(text(super::help::lookup_with_ardia(a.topic.as_deref(), show_ardia)))
                }
                Err(e) => Err(e),
            },
            other if other.starts_with("int__") => {
                mcp_integrations::call_pinned_tool(
                    &self.st,
                    &self.api,
                    &self.server_id,
                    &self.pinned_tools,
                    headers,
                    other,
                    raw,
                    external_started,
                ).await
            }
            _ => Err(format!("Unknown tool: {name}")),
        }}).await;
        outcome.unwrap_or_else(|msg| CallToolResult::error(vec![ContentBlock::text(msg)]))
    }

    /// O convidado com login dono da sessão que chama. A voz e o cliente sem cabeçalho de identidade agem como
    /// o dono; cabeçalho que não resolve é recusa, nunca o dono.
    async fn calling_guest(&self, headers: &HeaderMap) -> Result<Option<crate::login_guests::store::Guest>, Unknown> {
        if !identity::presented(headers) { return Ok(None); }
        let (name, origin) = self.resolve(headers).await.map_err(|reason| {
            tracing::warn!(code = "mcp_caller_unknown", %reason, "MCP: cabeçalho de identidade sem sessão viva");
            Unknown::Caller(reason)
        })?;
        if origin == Origin::Voice { return Ok(None); }
        self.login_guest_of(&name).await.map_err(Unknown::Guests)
    }

    pub(super) fn telemetry(&self) -> Option<&hangar_telemetry::Telemetry> { self.st.counting() }

    pub(super) fn feature_flags(&self) -> super::FeatureFlags {
        super::feature_flags(&self.st)
    }

    pub(super) async fn feature_flags_async(&self) -> super::FeatureFlags {
        let st = Arc::clone(&self.st);
        tokio::task::spawn_blocking(move || super::feature_flags(&st))
            .await
            .unwrap_or_else(|_| super::feature_flags(&self.st))
    }

    /// O bearer também serve a agentes de convidados; só a chave da vida, a propriedade e o
    /// compartilhamento conferidos em conjunto permitem atribuir a ação ao dono.
    pub(super) async fn owner_session(&self, headers: &HeaderMap) -> Option<(String, String)> {
        Self::verified_owner(&self.st, Some(&self.api), headers, self.resolve(headers).await.ok()?).await
    }

    pub(super) async fn verified_owner(st: &AppState, api: Option<&Router>, headers: &HeaderMap,
                                       resolved: (String, Origin)) -> Option<(String, String)> {
        let (name, Origin::Key) = resolved else { return None };
        if st.login_guests.opening_owner(&name).is_some() { return None; }
        let key = header(headers, "x-hangar-key").filter(|key| !key.is_empty())?;
        let life = crate::login_guests::gate::fresh_session_life(st, &name).await?;
        let binding = if let Some(life_key) = life.strip_prefix("k:") { life_key == key }
            else if life.starts_with("t:") { st.list.env().mux.session_env(&name, "CP_SESSION_KEY").await.as_deref() == Some(key.as_str()) }
            else { false };
        if !binding { return None; }
        let base = st.accounts.env.claude_base.clone();
        let (checked_name, checked_life) = (name.clone(), life.clone());
        let owner = tokio::task::spawn_blocking(move || counts_as_owner(
            crate::session_open::server::read_guests(&base), &checked_name, Some(&checked_life)))
            .await.ok()?;
        if !owner { return None; }
        if let Some(api) = api {
            super::shared_guard::ensure_unshared(st, api, &name, super::shared_guard::INTEGRATIONS).await.ok()?;
        } else {
            super::shared_guard::ensure_unshared_http(st, &name, super::shared_guard::INTEGRATIONS).await.ok()?;
        }
        if st.login_guests.opening_owner(&name).is_some()
            || crate::login_guests::gate::fresh_session_life(st, &name).await.as_deref() != Some(life.as_str()) { return None; }
        Some((name, life))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn observe(&self, period: hangar_telemetry::Collection, epoch: u64, name: &str,
                                stage: &'static str, code: Option<&str>, cause: Option<&'static str>,
                                browser_verb: Option<&'static str>, session: &str,
                                took: std::time::Duration) {
        use hangar_telemetry::events::{Code, Dims, Event};
        let Some(telemetry) = self.telemetry() else { return };
        let tool = Code::known(name, super::tool_names());
        let dims = Dims::new().with("tool", tool).with("error", code.is_some());
        telemetry.count_in(epoch, Event::McpTool, dims, 1);
        let extra = browser_verb.map(|verb| vec![("browser_verb", verb.to_owned())]).unwrap_or_default();
        crate::telemetry_hooks::record_action_with_ctx(&self.st, period, hangar_usage_diary::OwnerAction::Mcp, tool.as_str(), stage, code, cause,
            Some(session), extra, took).await;
    }

    /// O convidado com login dono da sessão `name`; `None` = sessão do dono. Convidados ilegíveis sem última leitura
    /// boa é erro: a lista inteira não sai sem saber quem pergunta.
    pub(super) async fn login_guest_of(&self, name: &str) -> Result<Option<crate::login_guests::store::Guest>, String> {
        // Nascendo para um convidado, antes do dono gravado: já é dele.
        if let Some(id) = self.st.login_guests.opening_owner(name) {
            let store = self.st.login_guests.store.clone();
            return tokio::task::spawn_blocking(move || store.by_id(&id)).await.ok().and_then(|read| read.ok().flatten()).map(Some)
                .ok_or_else(|| "sessions_guests_unreadable: o convidado da sessão que nasce não foi lido".to_owned());
        }
        let life = crate::login_guests::gate::session_life(&self.st, name).await;
        let (store, name) = (self.st.login_guests.store.clone(), name.to_owned());
        tokio::task::spawn_blocking(move || {
            if store.snapshot(true).is_none() { return Err("sessions_guests_unreadable: arquivo de convidados ilegível".to_owned()); }
            Ok(store.owner(&name, life.as_deref(), true))
        }).await.map_err(|_| "sessions_guests_unreadable: a leitura dos convidados foi interrompida".to_owned())?
    }

    pub(super) fn home(&self) -> PathBuf {
        self.st.list.env().dirs.as_ref().map(|d| d.home.clone()).or_else(std::env::home_dir).unwrap_or_default()
    }

    async fn resolve(&self, headers: &HeaderMap) -> Result<(String, Origin), String> {
        let home = self.home();
        let local = Local { home: &home, mux: &self.st.list.env().mux };
        identity::resolve(headers, &local, &self.st.cfg.internal_secret).await.map_err(|e| { fail("caller_unknown"); format!("sessao_desconhecida: {e}") })
    }

    /// `(nome, não é sessão)` (`Origin::is_session`).
    pub(super) async fn caller(&self, headers: &HeaderMap) -> Result<(String, bool), String> {
        self.resolve(headers).await.map(|(name, origin)| (name, !origin.is_session()))
    }

    /// A tool chamada pela rodada do Assistente, que não é sessão nem manda cabeçalho de identidade.
    pub(crate) async fn call_as_assistant(&self, name: &str, raw: JsonObject) -> CallToolResult {
        // Em debug o futuro de todas as tools junto estoura a pilha do worker, como no `/mcp/`.
        identity::as_assistant(Box::pin(self.call(name, raw, &HeaderMap::new(), None, None))).await
    }

    /// A memória: a sessão alcança o projeto dela; a voz do dono, o da sessão de `sessao` ou só as camadas.
    async fn memory(&self, headers: &HeaderMap, name: &str, mut raw: JsonObject) -> Outcome {
        let session = raw.remove("sessao");
        let state = self.st.memory_state();
        if !matches!(self.resolve(headers).await, Ok((_, Origin::Voice | Origin::App))) {
            return crate::memory::tool(state, headers, name, raw).await.map(dict);
        }
        let session = session.as_ref().and_then(Value::as_str).unwrap_or_default();
        crate::memory::voice_tool(state, session, name, raw).await.map(dict)
    }

    /// A sessão em nome de quem a tool age. A voz não tem grupo, navegador nem conversa: diz qual.
    async fn me(&self, headers: &HeaderMap, sessao: &str) -> Result<String, String> {
        let (name, voice) = self.caller(headers).await?;
        if !voice { return Ok(name); }
        let sessao = sessao.trim();
        if sessao.is_empty() { fail("voice_needs_session"); return Err(VOICE_NEEDS_SESSION.into()); }
        Ok(sessao.to_owned())
    }

    /// A rota pública, como o dono desta máquina; `(status, corpo)`.
    pub(super) async fn route(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) { self.route_from(None, method, path, body).await }

    /// `caller`: a sessão que chamou a tool. Vai no `user-agent`, que o diário grava como `cliente`:
    /// sem ele, fechar ou mandar pelo MCP fica igual a um clique do dono.
    pub(super) async fn route_from(&self, caller: Option<&str>, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        self.route_marked(caller, method, path, body, false).await
    }

    /// `notice`: a mensagem é só aviso e não acorda a sessão.
    async fn route_marked(&self, caller: Option<&str>, method: Method, path: &str, body: Option<Value>, notice: bool) -> (u16, Value) {
        let guest = acting_guest().map(|guest| (&self.st, guest));
        call_route_marked(self.api.clone(), &self.st.cfg.auth_token, guest, caller, method, path, body, notice).await
    }

    /// Corpo de sucesso da rota, ou a frase do erro.
    async fn ok(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.ok_from(None, method, path, body).await
    }

    async fn ok_from(&self, caller: Option<&str>, method: Method, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.answer(caller, method, path, body, detail).await
    }

    /// Corpo de sucesso da rota, ou o erro na forma de `fail` (`detail`, ou `coded` com o código na frente).
    async fn answer(&self, caller: Option<&str>, method: Method, path: &str, body: Option<Value>, fail: fn(u16, &Value) -> String)
        -> Result<Value, String> {
        let (status, value) = self.route_from(caller, method, path, body).await;
        if (200..300).contains(&status) { Ok(value) } else { Err(fail(status, &value)) }
    }

    /// Uma leitura do WhatsApp pela rota do dono, depois de conferir que a sessão não é vista por mais ninguém. A voz
    /// não é sessão: fala só com o dono.
    async fn whatsapp(&self, headers: &HeaderMap, method: Method, path: &str, body: Option<Value>, trim: Trim) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if !voice { self.whatsapp_unshared(&me).await?; }
        let sends = method == Method::POST;
        // Depois do envio, quem chama precisa saber que o pedido de mídia pode ter saído, para não pedir de novo.
        let value = self.answer(Some(&me), method, path, body, coded).await
            .map_err(|e| if sends && whatsapp::reply_lost(&e) { format!("{e}; {}", whatsapp::MEDIA_MAYBE_SENT) } else { e })?;
        // Um convite ou par feito enquanto a rota respondia não recebe a leitura: confere de novo antes de devolver.
        if !voice {
            self.whatsapp_unshared(&me).await.map_err(|e| if sends { format!("{e}; {}", whatsapp::MEDIA_MAYBE_SENT) } else { e })?;
        }
        Ok(dict(whatsapp::third_party(value, trim, whatsapp::LIMIT)))
    }

    /// Falha fechada: delega à guarda compartilhada preservando os códigos de erro do WhatsApp.
    async fn whatsapp_unshared(&self, me: &str) -> Result<(), String> {
        whatsapp::ensure_unshared(&self.st, &self.api, me).await
    }

    /// Rascunho de WhatsApp: cria pela rota do dono e espera a resposta dele no cartão, dentro do prazo da chamada. Só
    /// a sessão sem convidado e com o prazo longo do MCP pede; erro depois da criação leva o id.
    async fn whatsapp_draft(&self, headers: &HeaderMap, a: WhatsAppDraft, progress: Arc<outbox::Progress>) -> Outcome {
        let deadline = chrono::Utc::now() + outbox::TOOL_DEADLINE;
        let (me, voice) = self.caller(headers).await?;
        if voice { return Err(whatsapp::DRAFT_NEEDS_SESSION.into()); }
        self.whatsapp_unshared(&me).await?;
        let cwd = whatsapp::draft_cwd(&exec::agent(&self.st.vault_service(), &me).await?)?;
        let body = a.body(format!("{}::{me}", self.vault_origin()), cwd);
        // Assinada antes de criar: a resposta do dono que chegar antes de a espera começar ainda a acorda.
        let wa = self.st.whatsapp.get().cloned();
        let feed = wa.as_ref().map(|wa| wa.outbox().feed());
        // A criação corre numa tarefa própria: a chamada largada no meio dela (cópia de um anexo grande) não a corta, e a
        // guarda que ela devolve cai com o resultado não lido e recusa o rascunho que nasceu.
        let creation = tokio::spawn(create_draft(self.api.clone(), self.st.cfg.auth_token.clone(), me.clone(), body, wa, deadline, progress.clone()));
        let (created, id, _decline) = creation.await
            .map_err(|e| format!("whatsapp_draft_failed: a criação do rascunho parou ({e}); {}", outbox::DRAFT_MAYBE_CREATED))??;
        let mut port = DraftRoute { tools: self, me, feed };
        outbox::wait_draft(&mut port, &progress, &id, created, deadline).await.map(dict)
    }

    async fn draft_read(&self, me: &str, id: &str) -> outbox::Read {
        let (status, value) = self.route_from(Some(me), Method::GET, &whatsapp::draft_path(id, ""), None).await;
        match (status, value["detail"]["code"].as_str()) {
            (200, _) => outbox::Read::Found(value),
            // Os dados do WhatsApp foram apagados: o rascunho não volta.
            (404, Some("whatsapp_not_found")) => outbox::Read::Gone,
            _ => outbox::Read::Failed(coded(status, &value)),
        }
    }

    async fn who_am_i(&self, headers: &HeaderMap) -> Outcome {
        let (name, origin) = self.resolve(headers).await?;
        if origin == Origin::Voice {
            return Ok(dict(json!({"name": name, "origem": origin.as_str(), "kind": "voice", "label": "assistente de voz do Hangar"})));
        }
        if origin == Origin::App {
            return Ok(dict(json!({"name": name, "origem": origin.as_str(), "kind": "app", "label": "app de fora conectado ao Hangar"})));
        }
        if origin == Origin::Assistant {
            return Ok(dict(json!({"name": name, "origem": origin.as_str(), "kind": "assistant", "label": "Assistente do Hangar"})));
        }
        let mut out = Map::from_iter([("name".into(), json!(name)), ("origem".into(), json!(origin.as_str()))]);
        let can_see_fleet = acting_guest().is_none()
            && matches!(self.login_guest_of(&name).await, Ok(None))
            && super::shared_guard::ensure_unshared(&self.st, &self.api, &name, super::shared_guard::FLEET).await.is_ok();
        if can_see_fleet {
            let sid = self.st.current_server_id();
            if !sid.is_empty() {
                out.insert("server_id".into(), json!(sid));
            }
            let home = self.home();
            if let Ok(Ok(profile)) = tokio::task::spawn_blocking(move || hangar_placement::profile::load_profile(&home)).await {
                if let Some(label) = profile.label {
                    out.insert("label".into(), json!(label));
                }
                if let Some(notes) = profile.notes {
                    out.insert("notes".into(), json!(notes));
                }
            }
            if let Some(summary) = self.st.fleet.cached(&self.st.hangar_dir).await.as_ref().and_then(crate::fleet::render_context_summary) {
                out.insert("fleet".into(), json!(summary));
            }
            if let Some(line) = hangar_agent_hooks::integrations_line(&self.st.hangar_dir) {
                out.insert("integrations".into(), json!(line));
            }
            out.insert("owner_view".into(), json!(crate::presence::owner_view(&name).as_str()));
            if out.contains_key("server_id")
                || out.contains_key("label")
                || out.contains_key("notes")
                || out.contains_key("fleet")
            {
                out.insert("os".into(), json!(std::env::consts::OS));
                out.insert("arch".into(), json!(std::env::consts::ARCH));
            }
        }
        Ok(dict(Value::Object(out)))
    }

    async fn machines(&self, headers: &HeaderMap, a: MachinesArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::FLEET).await?;
        }
        let snap = self.st.fleet.snapshot(&self.st, a.refresh).await;
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::FLEET).await?;
        }
        let total = snap.machines.len();
        let filtered = match a.query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            Some(q) => crate::fleet::filter_machines(&snap.machines, q),
            None => snap.machines,
        };
        Ok(dict(json!({
            "this_machine": snap.local_id,
            "updated_at": snap.updated_at,
            "total": total,
            "machines": filtered,
        })))
    }

    async fn accounts(&self, headers: &HeaderMap, a: AccountsArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let model = a.model.as_deref().map(str::trim).filter(|m| !m.is_empty());
        let provider = match a.provider.as_deref().map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty()) {
            None => None,
            // Sem conta para listar, estes só respondem pelos modelos.
            Some(raw) if model.is_some() && matches!(raw.as_str(), "kimi" | "pi" | "omp" | "opencode") => Some(raw),
            Some(raw) => Some(account_provider(&raw)?),
        };
        let peer = match a.machine.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            None => None,
            Some(raw) => {
                if !voice {
                    super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::FLEET).await?;
                }
                self.resolve_peer_or_local(raw).await?
            }
        };
        let machine_id = self.account_machine(peer.as_deref());
        let get = |path: &'static str| self.ok_at(peer.as_deref(), Method::GET, path, None);
        // As duas leituras esperam a rede das contas: em sequência, os prazos somariam.
        let (quotas, models) = tokio::join!(get("/api/cotas"), async {
            match model { Some(_) => Some(get(MODELS_ROUTE).await), None => None }
        });
        let quotas = quotas.ok();
        let mut usage_by_id: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        if let Some(rows) = quotas.as_ref().and_then(Value::as_array) {
            for row in rows {
                let Some(id) = row["id"].as_str() else { continue };
                let mut summary = json!({"state": row["estado"]});
                if let Some(windows) = row["janelas"].as_array() { summary["windows"] = Value::Array(windows.clone()); }
                if row["limit_switch_off"] == true { summary["limit_switch_off"] = json!(true); }
                usage_by_id.insert(id.to_owned(), summary);
            }
        }
        let order = match &peer {
            // Máquina com versão anterior não tem a rota: lá nenhuma conta está posicionada.
            Some(srv) => match self.st.peers.call(srv, Method::GET, "/api/accounts/order", None).await {
                Err(crate::groups::peers::PeerError::Refused { status: 404, .. }) => Ok(Value::Null),
                answer => answer.map(|v| v.unwrap_or(Value::Null)).map_err(|e| peer_failed(&e, srv)),
            },
            None => self.ok(Method::GET, "/api/accounts/order", None).await,
        };
        let order_error = order.as_ref().err().cloned();
        let order = order.unwrap_or(Value::Null);
        let place = |row: &mut Value, provider: &str, id: &str| {
            let position = order[provider].as_array().and_then(|ids| ids.iter().position(|placed| placed == id));
            if let Some(position) = position { row["order"] = json!(position + 1); }
        };
        let want = |name: &str| provider.as_deref().is_none_or(|p| p == name);
        let mut out = json!({"machine": machine_id});
        if let Some(error) = order_error { out["order_error"] = json!(error); }
        if want("claude") {
            let configs = get("/api/claude-configs").await?;
            let list: Vec<Value> = configs.as_array().into_iter().flatten().map(|c| {
                let path = c["path"].as_str().unwrap_or_default();
                let mut row = json!({
                    "name": c["label"],
                    "path": path,
                    "default": c["active"] == true,
                });
                let cred = format!("claude:{path}");
                if let Some(usage) = usage_by_id.get(&cred) { row["usage"] = usage.clone(); }
                place(&mut row, "claude", &cred);
                row
            }).collect();
            out["claude"] = Value::Array(list);
        }
        if want("codex") {
            let configs = get("/api/codex-contas").await?;
            let list: Vec<Value> = configs.as_array().into_iter().flatten().map(|c| {
                let cred = c["credential_id"].as_str().unwrap_or_default();
                let signed_in = match c["auth"]["status"].as_str() {
                    Some("connected") => json!(true),
                    Some("disconnected") => json!(false),
                    _ => Value::Null,
                };
                let mut row = json!({
                    "name": c["id"],
                    "default": c["is_default"] == true,
                    "signed_in": signed_in,
                });
                if let Some(email) = c["auth"]["email"].as_str().filter(|s| !s.is_empty()) { row["email"] = json!(email); }
                if let Some(usage) = usage_by_id.get(cred) { row["usage"] = usage.clone(); }
                place(&mut row, "codex", cred);
                row
            }).collect();
            out["codex"] = Value::Array(list);
        }
        if want("antigravity") {
            let configs = get("/api/antigravity-contas").await?;
            let list: Vec<Value> = configs["contas"].as_array().into_iter().flatten().map(|c| {
                let cred = c["credencial"].as_str().unwrap_or_default();
                let is_default = c["padrao"] == true;
                let mut row = json!({
                    "name": c["id"],
                    "default": is_default,
                    "signed_in": c["logado"],
                    "in_use": c["em_uso"] == true,
                    "headless_only": !is_default,
                });
                if let Some(email) = c["email"].as_str().filter(|s| !s.is_empty()) { row["email"] = json!(email); }
                if let Some(usage) = usage_by_id.get(cred) { row["usage"] = usage.clone(); }
                place(&mut row, "antigravity", cred);
                row
            }).collect();
            out["antigravity"] = Value::Array(list);
        }
        if let (Some(model), Some(found)) = (model, models) {
            // Máquina com versão anterior não tem a rota: as contas saem assim mesmo.
            match found.and_then(|found| serde_json::from_value(found).map_err(|error| error.to_string())) {
                Ok(found) => add_models(&mut out, found, model, provider.as_deref()),
                Err(error) => out["models_error"] = json!(error),
            }
        }
        if peer.is_some() && !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::FLEET).await?;
        }
        Ok(dict(out))
    }

    /// `ok` nesta máquina ou em outra do dono.
    async fn ok_at(&self, peer: Option<&str>, method: Method, path: &str, body: Option<Value>) -> Result<Value, String> {
        match peer {
            Some(srv) => self.st.peers.call(srv, method, path, body.as_ref()).await
                .map(|v| v.unwrap_or(Value::Null)).map_err(|e| peer_failed(&e, srv)),
            None => self.ok(method, path, body).await,
        }
    }

    /// O id da máquina de quem são as contas, na resposta.
    fn account_machine(&self, peer: Option<&str>) -> String {
        match peer {
            Some(id) => id.to_owned(),
            None => Some(self.st.current_server_id()).filter(|own| !own.is_empty()).unwrap_or_else(|| "local".into()),
        }
    }

    /// Troca a ordem das contas de um agente; lista vazia volta à escolha automática.
    async fn account_order(&self, headers: &HeaderMap, a: AccountOrderArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::ACCOUNTS).await?;
        }
        let provider = account_provider(&a.provider)?;
        let peer = match a.machine.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            None => None,
            Some(raw) => self.resolve_peer_or_local(raw).await?,
        };
        let call = |method: Method, path: &'static str, body: Option<Value>| self.ok_at(peer.as_deref(), method, path, body);
        // Voltar ao automático não depende da lista de contas.
        let credentials = if a.accounts.is_empty() { Value::Null } else { call(Method::GET, "/api/credenciais", None).await? };
        let prefix = format!("{provider}:");
        let rows: Vec<&Value> = credentials.as_array().into_iter().flatten()
            .filter(|row| row["id"].as_str().is_some_and(|id| id.starts_with(&prefix))).collect();
        let chosen = a.accounts.iter().map(|wanted| find_account(&rows, wanted)).collect::<Result<Vec<_>, _>>()?;
        let ids: Vec<&Value> = chosen.iter().map(|row| &row["id"]).collect();
        call(Method::PUT, "/api/accounts/order", Some(json!({"provider": provider, "accounts": ids}))).await?;

        let mut out = json!({
            "machine": self.account_machine(peer.as_deref()),
            "provider": provider,
            "order": chosen.iter().map(|row| &row["nome"]).collect::<Vec<_>>(),
            "automatic": chosen.is_empty(),
        });
        if chosen.is_empty() { return Ok(dict(out)); }
        // Sem cota lida a abertura não sabe se há folga e passa para a próxima.
        let unread: Vec<&Value> = chosen.iter().filter(|row| row["cota"]["estado"] != "lida").map(|row| &row["nome"]).collect();
        if !unread.is_empty() { out["quota_unread"] = json!(unread); }
        // A desligada da troca automática nunca recebe sessão sozinha: posicioná-la não a liga de volta.
        match call(Method::GET, "/api/limit-switch/config", None).await {
            Ok(config) => {
                let off: Vec<&Value> = chosen.iter().filter(|row| config["disabled_accounts"].as_array().is_some_and(|off| off.contains(&row["id"])))
                    .map(|row| &row["nome"]).collect();
                if !off.is_empty() { out["switched_off"] = json!(off); }
            }
            Err(error) => out["warning"] = json!(format!("ordem gravada; não consegui conferir se alguma conta está desligada da troca automática: {error}")),
        }
        Ok(dict(out))
    }

    pub(super) async fn resolve_peer_or_local(&self, raw: &str) -> Result<Option<String>, String> {
        match self.st.fleet.resolve_machine(&self.st, raw).await {
            crate::fleet::ResolveResult::Local => Ok(None),
            crate::fleet::ResolveResult::Peer(id) => Ok(Some(id)),
            crate::fleet::ResolveResult::Ambiguous(ids) => Err(format!(
                "máquina '{raw}' é ambígua entre: {} — informe o id exato (tool `machines`)",
                ids.join(", ")
            )),
            crate::fleet::ResolveResult::NotFound => Err(format!(
                "máquina '{raw}' não encontrada nos peers (tool `machines`)"
            )),
        }
    }

    pub(super) async fn resolve_peer_target(&self, raw: &str) -> Result<PeerTarget, String> {
        if self.st.peers.addressable().await.contains(raw) {
            return Ok(PeerTarget::Remote(raw.to_owned()));
        }
        match self.st.fleet.resolve_machine(&self.st, raw).await {
            crate::fleet::ResolveResult::Local => Ok(PeerTarget::Local),
            crate::fleet::ResolveResult::Peer(id) => Ok(PeerTarget::Remote(id)),
            crate::fleet::ResolveResult::Ambiguous(ids) => Err(format!(
                "máquina '{raw}' é ambígua entre: {} — informe o id exato (tool `machines`)",
                ids.join(", ")
            )),
            crate::fleet::ResolveResult::NotFound => Ok(PeerTarget::Remote(raw.to_owned())),
        }
    }

    /// Traduz `cwd` curto (nome de repositório, ex.: `acme-api`) para o caminho real na máquina destino.
    async fn resolve_remote_repo_cwd(&self, server: &str, cwd: &str) -> Option<String> {
        if !crate::fleet::is_short_repo_name(cwd) {
            return None;
        }
        let snap = self.st.fleet.snapshot(&self.st, false).await;
        let machine = snap.machines.iter().find(|m| m.id == server || m.server_id.as_deref() == Some(server))?;
        crate::fleet::find_repo_root(&machine.repos, cwd)
    }

    async fn sessions(&self, headers: &HeaderMap, a: SessionsArgs) -> Outcome {
        let (me, voice) = if identity::presented(headers) {
            let (name, voice) = self.caller(headers).await?;
            (Some(name), voice)
        } else {
            (None, false)
        };
        let me_session = (!voice).then_some(me).flatten();
        let guest = match acting_guest() {
            Some(guest) => Some(guest),
            None => match &me_session {
                Some(name) => self.login_guest_of(name).await?,
                None => None,
            },
        };
        let requested_machine = a.machine.as_deref().map(str::trim).filter(|m| !m.is_empty());
        let own_server = self.st.current_server_id();
        let is_explicit_local = |m: &str| m.eq_ignore_ascii_case("local") || (!own_server.is_empty() && m == own_server);
        if guest.is_some()
            && (a.all_machines == Some(true) || requested_machine.is_some_and(|m| !is_explicit_local(m)))
        {
            return Err("erro_fora_do_convidado: a sessão de convidado só alcança esta máquina".into());
        }
        let fleet_refusal = if guest.is_none() && let Some(name) = me_session.as_deref() {
            super::shared_guard::ensure_unshared(&self.st, &self.api, name, super::shared_guard::FLEET).await.err()
        } else {
            None
        };
        if let Some(ref refusal) = fleet_refusal
            && (a.all_machines == Some(true) || requested_machine.is_some_and(|m| !is_explicit_local(m)))
        {
            return Err(refusal.clone());
        }
        let own_label = (!own_server.is_empty()).then_some(own_server.as_str());

        let (fetch_local, remote_peers): (bool, Vec<String>) = if guest.is_some() || fleet_refusal.is_some() {
            (true, Vec::new())
        } else if let Some(machine) = requested_machine {
            match self.resolve_peer_or_local(machine).await? {
                None => (true, Vec::new()),
                Some(peer_id) => (false, vec![peer_id]),
            }
        } else if a.all_machines == Some(false) {
            (true, Vec::new())
        } else {
            (true, crate::fleet::other_ids(&self.st).await)
        };

        let mut out_rows: Vec<Value> = Vec::new();
        if fetch_local {
            let rows = self.ok(Method::GET, "/api/sessions", None).await?;
            let mut rows: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
            // A rota é lida com o token do dono: a sessão de um convidado com login só vê o que ele alcança.
            if let Some(guest) = guest {
                let store = self.st.login_guests.store.clone();
                rows = tokio::task::spawn_blocking(move || guest_view(rows, |name, life| store.visible(Some(&guest), name, life))).await
                    .map_err(|_| "sessions_guests_unreadable: a leitura dos convidados foi interrompida".to_owned())?;
            }
            for s in &rows {
                out_rows.push(format_session_row(s, own_label, me_session.as_deref(), true));
            }
        }

        if !remote_peers.is_empty() {
            let single_explicit = requested_machine.is_some();
            for (peer_id, res) in crate::fleet::peer_sessions(&self.st.peers, remote_peers, None).await {
                match res {
                    Ok(items) => {
                        for s in &items {
                            out_rows.push(format_session_row(s, Some(peer_id.as_str()), None, false));
                        }
                    }
                    Err(SessionsMiss::Failed(e)) if single_explicit => return Err(peer_failed(&e, &peer_id)),
                    Err(miss) if single_explicit => return Err(miss.text(&peer_id)),
                    Err(_) => {}
                }
            }
            if let Some(name) = me_session.as_deref() {
                super::shared_guard::ensure_unshared(&self.st, &self.api, name, super::shared_guard::FLEET).await?;
            }
        }

        let content = out_rows.iter().map(|r| ContentBlock::text(serde_json::to_string_pretty(r).unwrap_or_default())).collect();
        let mut result = CallToolResult::success(content);
        result.structured_content = Some(json!({"result": out_rows}));
        Ok(result)
    }

    async fn send(&self, headers: &HeaderMap, a: Send) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let sid = &self.server_id;
        // A voz não é sessão: recado dela para uma sessão chamada "voz" não volta para ela mesma.
        if !voice && (a.alvo == me || (!sid.is_empty() && a.alvo == format!("{sid}::{me}"))) {
            fail("self_target");
            return Err(format!("recusado: '{}' é esta sessão — o recado voltaria pra você. Quem é quem: tool `sessions` (campo `voce`).", a.alvo));
        }
        // Modelo que escreve "[de: eu] …" por conta própria não ganha o prefixo em dobro.
        let server = if sid.is_empty() { String::new() } else { format!("(?:{}::)?", regex::escape(sid)) };
        let prefix = regex::Regex::new(&format!(r"^\s*\[de:\s*{server}{}\]\s*", regex::escape(&me))).map_err(|e| e.to_string())?;
        let texto = prefix.replace(&a.texto, "").into_owned();
        let with_target = |resp: Value| {
            let mut out = Map::from_iter([("alvo".to_owned(), json!(a.alvo))]);
            if let Value::Object(fields) = resp { out.extend(fields); }
            dict(Value::Object(out))
        };
        let (app_server, app) = a.alvo.split_once("::").map_or((None, a.alvo.as_str()), |(server, name)| (Some(server), name));
        if hangar_outside_apps::Service::is_address(app) { return self.note_to_app(&me, app_server, app, &texto).await; }
        let Some((server_id, session)) = a.alvo.split_once("::") else {
            let body = json!({"text": format!("[de: {me}] {texto}"), "steer": true});
            return self.send_here(&me, &a.alvo, body, a.notice).await.map(with_target);
        };
        guest_stays_here()?;
        // Par externo primeiro (só o Rust sabe chamar a máquina de outra pessoa); apelido que não é
        // par desta sessão segue como máquina própria.
        if self.st.share.is_some() {
            let body = json!({"sender": me, "target": a.alvo, "text": texto});
            let (status, value) = self.route(Method::POST, "/api/external-pairs/send", Some(body)).await;
            if (200..300).contains(&status) { return Ok(with_target(value)); }
            let code = value["detail"]["code"].as_str().unwrap_or_default();
            if code != "erro_par_inexistente" {
                let msg = value["detail"]["msg"].as_str().filter(|m| !m.is_empty()).unwrap_or(code);
                return Err(format!("'{}': {}", a.alvo, if msg.is_empty() { detail(status, &value) } else { msg.to_owned() }));
            }
        }
        let resolved_server = match self.resolve_peer_target(server_id).await? {
            PeerTarget::Local => {
                if !voice && session == me {
                    fail("self_target");
                    return Err(format!("recusado: '{}' é esta sessão — o recado voltaria pra você. Quem é quem: tool `sessions` (campo `voce`).", a.alvo));
                }
                let body = json!({"text": format!("[de: {me}] {texto}"), "steer": true});
                return self.send_here(&me, session, body, a.notice).await.map(with_target);
            }
            PeerTarget::Remote(id) => id,
        };
        if sid.is_empty() { fail("server_id_missing"); return Err("CP_SERVER_ID ausente no backend/.env — obrigatório pra envio cross-server".into()); }
        let body = json!({"text": format!("[de: {sid}::{me}] {texto}"), "steer": true});
        let peers = self.st.peers.with_message_source(MessageContext::current().wire_source()).with_notice(a.notice);
        match peers.call(&resolved_server, reqwest::Method::POST, &format!("/api/sessions/{session}/input"), Some(&body)).await {
            Ok(resp) => {
                let answer = resp.unwrap_or_else(|| json!({}));
                // Guardado lá como aviso, a sessão ainda não leu nada novo.
                if answer["notice"] != true { crate::groups::notice_hold::wrote_to(&format!("{resolved_server}::{session}")); }
                Ok(with_target(answer))
            }
            Err(e) => {
                let text = peer_failed(&e, &resolved_server);
                // A recusa da rota de lá leva o código dela: quem manda separa a sessão que não existe da escrita que caiu.
                if let crate::groups::peers::PeerError::Refused { detail, .. } = &e
                    && let Some(code) = detail["code"].as_str()
                {
                    let known = hangar_telemetry::events::Code::known(code, hangar_telemetry::events::MCP_CAUSES);
                    if known != hangar_telemetry::events::Code::OTHER { fail(known.as_str()); }
                }
                Err(text)
            }
        }
    }

    /// Recado a um app de fora: ninguém o acorda, ele lê quando se conectar. Sem máquina no endereço e sem o app aqui, vale o da
    /// principal, que é onde os apps se conectam.
    async fn note_to_app(&self, me: &str, server: Option<&str>, address: &str, text: &str) -> Outcome {
        guest_stays_here()?;
        let apps = self.st.outside_apps.clone();
        let own = self.st.current_server_id();
        let here = apps.addressed(address, crate::outside_apps::device_active(&self.st));
        let server = match server {
            Some(server) => match self.resolve_peer_target(server).await? { PeerTarget::Local => None, PeerTarget::Remote(id) => Some(id) },
            None if here.is_some() => None,
            None => {
                let home = self.home();
                let choice = tokio::task::spawn_blocking(move || hangar_main_machine::load_choice(&home)).await.map_err(std::io::Error::other).flatten()
                    .map_err(|error| format!("outside_app_unknown: não li qual é a máquina principal ({:?})", error.kind()))?;
                choice.map(|choice| choice.main).filter(|main| !main.is_empty() && *main != own)
            }
        };
        let unknown = |known: Vec<String>| format!("outside_app_unknown: '{address}' não está conectado; conectados: {}", if known.is_empty() { "nenhum".into() } else { known.join(", ") });
        let kept = |name: &str| dict(json!({"alvo": address, "delivered": false, "note": format!("recado guardado: {name} lê quando se conectar ao Hangar")}));
        if let Some(server) = server {
            let listed = self.st.peers.call(&server, reqwest::Method::GET, "/api/outside-apps", None).await.map_err(|error| peer_failed(&error, &server))?.unwrap_or_default();
            let listed = listed["apps"].as_array().cloned().unwrap_or_default();
            let Some(app) = listed.iter().find(|app| app["address"].as_str().is_some_and(|known| known.eq_ignore_ascii_case(address.trim()))) else {
                return Err(unknown(listed.iter().filter_map(|app| app["address"].as_str().map(str::to_owned)).collect()));
            };
            let from = if own.is_empty() { me.to_owned() } else { format!("{own}::{me}") };
            let path = format!("/api/outside-apps/{}/notes", segment(app["id"].as_str().unwrap_or_default()));
            self.st.peers.call(&server, reqwest::Method::POST, &path, Some(&json!({"text": text, "from": from}))).await.map_err(|error| peer_failed(&error, &server))?;
            return Ok(kept(app["name"].as_str().unwrap_or(address)));
        }
        let Some((id, name)) = here else { return Err(unknown(apps.addresses(crate::outside_apps::device_active(&self.st)))) };
        let (text, from) = (text.to_owned(), me.to_owned());
        let left = tokio::task::spawn_blocking(move || apps.leave_note(&id, &text, Some(&from))).await.map_err(|_| "outside_apps_write_failed: recado não gravado")?;
        match left {
            Ok(_) => Ok(kept(&name)),
            Err(hangar_outside_apps::Refusal::Empty) => Err("recado vazio".into()),
            Err(hangar_outside_apps::Refusal::TooLong) => Err("recado grande demais para a caixa do app (até 4000 caracteres)".into()),
            Err(error) => Err(format!("outside_apps_write_failed: recado não gravado ({error:?})")),
        }
    }

    async fn send_here(&self, me: &str, session: &str, body: Value, notice: bool) -> Result<Value, String> {
        let (status, value) = self.route_marked(Some(me), Method::POST, &format!("/api/sessions/{}/input", segment(session)), Some(body), notice).await;
        if (200..300).contains(&status) { Ok(value) } else { Err(detail(status, &value)) }
    }

    async fn group(&self, headers: &HeaderMap, a: Group) -> Outcome {
        let me = self.me(headers, &a.sessao).await?;
        let body = json!({"text": a.texto, "forcar_tmux": a.tmux});
        self.ok(Method::POST, &format!("/api/sessions/{}/group-message", segment(&me)), Some(body)).await.map(dict)
    }

    async fn pair(&self, headers: &HeaderMap, a: Pair) -> Outcome {
        let me = self.me(headers, &a.sessao).await?;
        let body = json!({"peer": a.alvo, "task": a.tarefa, "replace_task": a.substituir_tarefa, "orq": a.orq, "link": a.link,
            "adopt": a.link, "initial_prompt": a.initial_prompt});
        self.ok(Method::POST, &format!("/api/sessions/{}/pair", segment(&me)), Some(body)).await.map(dict)
    }

    async fn unpair(&self, headers: &HeaderMap, sessao: &str) -> Outcome {
        let me = self.me(headers, sessao).await?;
        self.ok(Method::DELETE, &format!("/api/sessions/{}/pair", segment(&me)), None).await.map(dict)
    }

    async fn contract(&self, headers: &HeaderMap, a: Contract) -> Outcome {
        let me = self.me(headers, &a.sessao).await?;
        let path = format!("/api/sessions/{}/pair/contract", segment(&me));
        let (status, value) = match a.conteudo {
            None => self.route(Method::GET, &path, None).await,
            Some(content) => self.route(Method::PUT, &path, Some(json!({"content": content, "mtime": a.mtime}))).await,
        };
        if (200..300).contains(&status) { return Ok(dict(value)); }
        // O código vai na frente: `erro_contrato_mudou` é o sinal de ler de novo antes de gravar.
        Err(coded(status, &value))
    }

    async fn scheduled_tasks(&self, headers: &HeaderMap, a: ScheduledTasks) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let (method, path, body) = scheduled_request(a, &me, voice)
            .inspect_err(|_| { let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true)); })?;
        self.answer(Some(&me), method, &path, body, coded).await.map(dict)
    }

    /// Abre ou fecha o pedido desta sessão ao dono; sem `kind`, revela a oculta e envia push (`POST /notify-owner`).
    async fn notify_owner(&self, headers: &HeaderMap, a: NotifyOwner) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if voice {
            return Err("notify_owner só pode ser chamado de dentro de uma sessão".into());
        }
        let path = format!("/api/sessions/{}/notify-owner", segment(&me));
        self.ok_from(Some(&me), Method::POST, &path, Some(notify_owner_body(a))).await.map(dict)
    }

    /// Temas do app nativo pelas rotas do dono; `server` leva a outra máquina do `peers.json`, onde o app de lá aplica.
    async fn theme(&self, headers: &HeaderMap, mut a: ThemeArgs) -> Outcome {
        let (me, _) = self.caller(headers).await?;
        // A identidade muda em execução pelo painel: `self.server_id` é a da subida.
        let own = self.st.current_server_id();
        let server = match a.server.take().filter(|s| !s.is_empty() && *s != own) {
            Some(raw) => match self.st.fleet.resolve_machine(&self.st, &raw).await {
                crate::fleet::ResolveResult::Local => None,
                crate::fleet::ResolveResult::Peer(id) => Some(id),
                crate::fleet::ResolveResult::Ambiguous(ids) => return Err(format!(
                    "máquina '{raw}' é ambígua entre: {} — informe o id exato (tool `machines`)",
                    ids.join(", ")
                )),
                crate::fleet::ResolveResult::NotFound => Some(raw),
            },
            None => None,
        };
        let (method, path, body) = theme_request(a)
            .inspect_err(|_| { let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true)); })?;
        match server {
            Some(server) => self.st.peers.call(&server, method, &path, body.as_ref()).await
                .map(|value| dict(value.unwrap_or(Value::Null))).map_err(|e| peer_failed(&e, &server)),
            None => self.answer(Some(&me), method, &path, body, coded).await.map(dict),
        }
    }

    /// O que toca no PC deste servidor, pela rota do dono em processo. A voz é o dono e não passa pela guarda.
    async fn music(&self, headers: &HeaderMap, a: MusicArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if !voice { super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::MUSIC).await?; }
        let (method, path, body) = music_request(a)
            .inspect_err(|_| { let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true)); })?;
        let sent = method == Method::POST;
        let answer = self.answer((!voice).then_some(me.as_str()), method, &path, body, coded).await;
        // Um convite ou par feito enquanto o app respondia não recebe o estado do player; quem repetisse o comando pularia
        // outra faixa.
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::MUSIC).await
                .map_err(|refusal| if sent { format!("{refusal} O comando já foi enviado ao app: não o repita.") } else { refusal })?;
        }
        answer.map(dict)
    }

    async fn new_session(&self, headers: &HeaderMap, mut a: NewSession) -> Outcome {
        if a.bench_env.is_some() {
            use hangar_session_open_policy::{BENCH_OPEN_REFUSED, BENCH_OWNER_ONLY};
            fail(BENCH_OPEN_REFUSED);
            return Err(format!("{BENCH_OPEN_REFUSED}: {BENCH_OWNER_ONLY}"));
        }
        if a.headless == Some(true) && let Some(provider) = a.provider.as_deref().filter(|p| !matches!(*p, "claude" | "codex" | "antigravity" | "opencode")) {
            fail("headless_provider_unsupported");
            return Err(format!("headless só vale com provider claude, codex, antigravity ou opencode (veio: {provider})"));
        }
        // Quem chama precisa ser resolvido também para abrir noutra máquina, mesmo sem herdar nada.
        let (me, voice) = self.caller(headers).await?;
        if a.assistant_folder && a.cwd.as_deref().is_some_and(|c| !c.is_empty()) {
            fail("erro_corpo_invalido");
            return Err("use `cwd` ou `assistant_folder`, não os dois".into());
        }
        // O subagente exige a ligação; com `link: false` quem recusa é a abertura.
        if a.subagent && a.link.is_none() { a.link = Some(true); }
        if let Some((server, name)) = remote_target(&a.nome)? {
            guest_stays_here()?;
            if a.machine.is_some() { fail("target_conflict"); return Err("use `servidor::nome` ou `machine`, não os dois".into()); }
            match self.resolve_peer_target(&server).await? {
                PeerTarget::Local => {
                    let local = self.st.current_server_id();
                    a.nome = name;
                    a.machine = Some(if !local.is_empty() { local } else { "local".into() });
                }
                PeerTarget::Remote(server) => {
                    a.nome = name;
                    // Só o `link: true` passa pelo servidor daqui, onde a criadora existe; sem ele, a sessão em grupo `orq` ou
                    // convidada seria recusada aqui (`placement_not_here`).
                    if a.link == Some(true) {
                        a.machine = Some(server);
                    } else {
                        if let Some(cwd) = a.cwd.as_deref()
                            && let Some(resolved_cwd) = self.resolve_remote_repo_cwd(&server, cwd).await
                        {
                            a.cwd = Some(resolved_cwd);
                        }
                        return remote_session(&self.st.peers, &server, a).await;
                    }
                }
            }
        }
        if let Some(ref raw_machine) = a.machine.clone().filter(|m| !m.is_empty() && m != crate::placement::suggest::AUTO) {
            guest_stays_here()?;
            match self.st.fleet.resolve_machine(&self.st, raw_machine).await {
                crate::fleet::ResolveResult::Peer(id) => {
                    // Com conta explícita e sem `link: true`, vai direto para a API do peer: o `placement` daqui não retoma
                    // conversa de lá e recusa quem conduz orquestração.
                    let has_remote_account = a.conta.as_deref().is_some_and(|c| !c.is_empty())
                        || a.codex_account.as_deref().is_some_and(|c| !c.is_empty());
                    if a.link != Some(true) && has_remote_account {
                        a.machine = None;
                        if let Some(cwd) = a.cwd.as_deref()
                            && let Some(resolved_cwd) = self.resolve_remote_repo_cwd(&id, cwd).await
                        {
                            a.cwd = Some(resolved_cwd);
                        }
                        return remote_session(&self.st.peers, &id, a).await;
                    }
                    a.machine = Some(id);
                }
                crate::fleet::ResolveResult::Local => {
                    let local = self.st.current_server_id();
                    a.machine = Some(if !local.is_empty() { local } else { "local".into() });
                }
                crate::fleet::ResolveResult::Ambiguous(ids) => {
                    return Err(format!(
                        "máquina '{raw_machine}' é ambígua entre: {} — informe o id exato (tool `machines`)",
                        ids.join(", ")
                    ));
                }
                crate::fleet::ResolveResult::NotFound => {}
            }
        }
        if let Some(sid) = a.resume.as_deref().filter(|s| !s.is_empty()) { return self.resume_session(sid, a.clone_for_resume()).await; }
        // No Antigravity, `conta` aceita nome amigável (ex.: `"secundaria"`, `"default"`) além do caminho absoluto.
        if a.provider.as_deref() == Some("antigravity")
            && let Some(raw_conta) = a.conta.clone().filter(|c| !c.is_empty())
        {
            let own = self.st.current_server_id();
            let remote_peer = a.machine.as_deref().filter(|m| {
                !m.is_empty() && *m != crate::placement::suggest::AUTO && !m.eq_ignore_ascii_case("local") && *m != own
            });
            // De outra máquina, quem procura a conta é a abertura, na lista de lá.
            if remote_peer.is_none() {
                // Escolha explícita de `default` preserva `"default"` até a política para não herdar conta adicional da criadora.
                a.conta = match crate::accounts::antigravity::resolve_account_arg(&self.home(), &raw_conta)
                    .map_err(|msg| { fail("invalid_antigravity_account"); msg })?
                {
                    Some(dir) => Some(dir.to_string_lossy().into_owned()),
                    None => Some(crate::accounts::antigravity::DEFAULT_ID.to_owned()),
                };
            }
        }
        let cwd = a.cwd.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| self.home().display().to_string());
        let asked = a.link == Some(true);
        let mut body = a.create_body(cwd);
        // Sem máquina pedida o servidor escolhe; o modo do agente gravado lá diz se balanceia.
        if body.get("machine").is_none() { body["machine"] = json!(crate::placement::suggest::AUTO); }
        // A voz não tem conta nem modo para herdar: o omitido fica com o padrão do servidor.
        if !voice { body["creator"] = Value::from(me); }
        // Com o código na frente: `placement_ask` é o sinal de perguntar à pessoa.
        let info = self.answer(None, Method::POST, "/api/sessions", Some(body), coded).await?;
        created(&info, None, asked)
    }

    /// `resume`: a conversa volta pela rota do Arquivo (`-` = a pasta que a guarda), com nome e superfície.
    async fn resume_session(&self, sid: &str, a: Result<Value, String>) -> Outcome {
        let body = a?;
        let info = self.ok(Method::POST, &format!("/api/archive/-/{}/resume", segment(sid)), Some(body)).await?;
        Ok(resumed(&info, None))
    }

    async fn close_session(&self, headers: &HeaderMap, alvo: &str) -> Outcome {
        let (me, origin) = self.resolve(headers).await?;
        if origin == Origin::Voice { return Err(VOICE_CLOSE_REFUSED.into()); }
        // A identidade muda em execução pelo painel: `self.server_id` é a da subida.
        let own = self.st.current_server_id();
        let (server, alvo) = close_target(alvo, &own)?;
        if let Some(server) = server {
            guest_stays_here()?;
            if let PeerTarget::Remote(server) = self.resolve_peer_target(&server).await? {
                let caller = if own.is_empty() { me } else { format!("{own}::{me}") };
                return remote_close(&self.st.peers, &server, &alvo, &caller).await;
            }
        }
        let alvo = alvo.as_str();
        if alvo == me { return Err(format!("recusado: '{alvo}' é esta sessão — peça pra outra fechar")); }
        // O DELETE responde ok para nome que não existe: nome errado não pode virar "fechada".
        let home = self.home();
        // Para o convidado responde o porteiro: o erro não diz se a sessão do dono existe.
        if acting_guest().is_none() && !identity::exists(&Local { home: &home, mux: &self.st.list.env().mux }, alvo).await {
            return Err(format!("sessão '{alvo}' não existe (tool `sessions`)"));
        }
        self.ok_from(Some(&me), Method::DELETE, &format!("/api/sessions/{}", segment(alvo)), None).await.map(dict)
    }

    async fn interrupt(&self, headers: &HeaderMap, alvo: &str) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let sid = self.server_id.as_str();
        if let Some(refusal) = interrupt_caller_refusal(&me, voice, alvo, sid) { return Err(refusal); }
        let alvo = match remote_target(alvo)? {
            Some((server, name)) if server != sid => {
                guest_stays_here()?;
                match self.resolve_peer_target(&server).await? {
                    PeerTarget::Local => {
                        if name == me {
                            fail("self_target");
                            return Err(format!("recusado: '{alvo}' é esta sessão"));
                        }
                        name
                    }
                    PeerTarget::Remote(server) => {
                        if sid.is_empty() { fail("server_id_missing"); return Err("CP_SERVER_ID ausente no backend/.env — obrigatório pra interromper filha noutra máquina".into()); }
                        // Lá é que o vínculo da filha é conferido.
                        let body = json!({"parent": format!("{sid}::{me}")});
                        let path = format!("/api/sessions/{}/linked-interrupt", segment(&name));
                        return self.st.peers.call(&server, reqwest::Method::POST, &path, Some(&body)).await
                            .map(|answer| dict(answer.unwrap_or_else(|| json!({})))).map_err(|e| peer_failed(&e, &server));
                    }
                }
            }
            Some((_, name)) => name,
            None => alvo.to_owned(),
        };
        let alvo = alvo.as_str();
        let home = self.home();
        if acting_guest().is_none() && !identity::exists(&Local { home: &home, mux: &self.st.list.env().mux }, alvo).await {
            return Err(format!("sessão '{alvo}' não existe (tool `sessions`)"));
        }
        self.linked_child(&me, alvo, "erro_interromper_nao_ligada").await?;
        self.ok_from(Some(&me), Method::POST, &format!("/api/sessions/{}/interrupt", segment(alvo)), None).await.map(dict)
    }

    /// A descrição do cabeçalho pela rota do dono (`PUT /description`), que normaliza e recusa o texto longo.
    async fn session_description(&self, headers: &HeaderMap, a: SessionDescription) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let alvo = self.local_target(&me, voice, a.alvo.as_deref(), "session_description")?;
        let path = format!("/api/sessions/{}/description", segment(&alvo));
        self.ok_from(Some(&me), Method::PUT, &path, Some(json!({"text": a.texto}))).await.map(dict)
    }

    /// O nome pela rota do app (`POST /rename`), que confere o nome novo e leva grupo, filhas e conversa junto.
    async fn session_rename(&self, headers: &HeaderMap, a: SessionRename) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let alvo = self.local_target(&me, voice, a.alvo.as_deref(), "session_rename")?;
        let path = format!("/api/sessions/{}/rename", segment(&alvo));
        self.ok_from(Some(&me), Method::POST, &path, Some(json!({"new": a.new_name}))).await.map(dict)
    }

    /// `alvo` desta máquina (`servidor::nome` daqui vira `nome`); sem ele, quem chama.
    fn local_target(&self, me: &str, voice: bool, alvo: Option<&str>, tool: &str) -> Result<String, String> {
        match alvo.map(str::trim).filter(|alvo| !alvo.is_empty()) {
            Some(alvo) => match remote_target(alvo)? {
                // A identidade muda em execução pelo painel: `self.server_id` é a da subida.
                Some((server, name)) if server == self.st.current_server_id() => Ok(name),
                Some(_) => Err(format!("{tool} só alcança sessão desta máquina")),
                None => Ok(alvo.to_owned()),
            },
            None if voice => { fail("voice_needs_session"); Err(VOICE_NEEDS_TARGET.into()) }
            None => Ok(me.to_owned()),
        }
    }

    /// A rota `POST /move` da própria sessão. Sessão compartilhada recusa: quem a vê não muda o trabalho do dono de máquina.
    async fn continue_on_machine(&self, headers: &HeaderMap, a: ContinueOnMachine) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if voice { fail("voice_needs_session"); return Err("a assistente de voz não é uma sessão: continue_on_machine muda a sessão que chama".into()); }
        let raw_machine = move_machine(&a.machine).inspect_err(|_| { let _ = ARGUMENTS_REJECTED.try_with(|rejected| rejected.set(true)); })?;
        super::shared_guard::ensure_movable(&self.st, &me).await.map_err(|e| format!("{}: {}", e.code.unwrap_or_default(), e.msg))?;
        let machine = match self.st.fleet.resolve_machine(&self.st, raw_machine).await {
            crate::fleet::ResolveResult::Peer(id) => id,
            crate::fleet::ResolveResult::Local => {
                return Err(format!("continue_on_machine: '{raw_machine}' já é esta máquina"));
            }
            crate::fleet::ResolveResult::Ambiguous(ids) => {
                return Err(format!(
                    "continue_on_machine: máquina '{raw_machine}' é ambígua entre: {} — informe o id exato (tool `machines`)",
                    ids.join(", ")
                ));
            }
            crate::fleet::ResolveResult::NotFound => raw_machine.to_owned(),
        };
        let path = format!("/api/sessions/{}/move", segment(&me));
        let answer = self.answer(Some(&me), Method::POST, &path, Some(json!({"machine": machine})), coded).await?;
        Ok(dict(move_started(&answer, &machine, &me)))
    }

    /// `alvo` é filha ligada a `me`, pelo arquivo de grupo dela; senão a recusa com o código da tool.
    async fn linked_child(&self, me: &str, alvo: &str, code: &str) -> Result<(), String> {
        let Some(groups) = self.st.groups.as_ref() else {
            fail("groups_unavailable");
            return Err("groups_unavailable: grupos indisponíveis neste servidor: o vínculo da filha não pode ser conferido".into());
        };
        let sidecar = groups.link(alvo).await.map_err(|e| { fail("group_file_unreadable"); format!("group_file_unreadable: arquivo de grupo de '{alvo}' ilegível: {e}") })?;
        link_refusal(me, alvo, sidecar.as_ref(), code).map_or(Ok(()), Err)
    }

    /// Estado e resposta final da filha ligada (desta máquina ou `servidor::filha`), sem `sleep` nem recado:
    /// o histórico pela rota de sempre e os fatos da linha da lista. A resposta só existe com o turno terminado;
    /// enquanto a filha trabalha ou pergunta, `answer` é nulo.
    async fn child_status(&self, headers: &HeaderMap, a: ChildStatus) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let sid = self.st.current_server_id();
        let alvo = a.alvo.as_str();
        if let Some(refusal) = child_caller_refusal(&me, voice, alvo, &sid) { return Err(refusal); }
        let alvo = match remote_target(alvo)? {
            Some((server, name)) if server != sid => {
                guest_stays_here()?;
                match self.resolve_peer_target(&server).await? {
                    PeerTarget::Local => {
                        if name == me {
                            fail("self_target");
                            return Err(format!("recusado: '{alvo}' é esta sessão"));
                        }
                        name
                    }
                    PeerTarget::Remote(server) => {
                        if sid.is_empty() {
                            fail("server_id_missing");
                            return Err("CP_SERVER_ID ausente no backend/.env — obrigatório pra consultar filha noutra máquina".into());
                        }
                        let mut body = json!({"parent": format!("{sid}::{me}")});
                        if let Some(offset) = a.offset { body["offset"] = json!(offset); }
                        if let Some(key) = a.answer_key.filter(|k| !k.is_empty()) { body["answer_key"] = json!(key); }
                        let path = format!("/api/sessions/{}/linked-child-status", segment(&name));
                        return self.st.peers.call(&server, reqwest::Method::POST, &path, Some(&body)).await
                            .map(|answer| dict(answer.unwrap_or_else(|| json!({}))))
                            .map_err(|e| remote_child_error(&e, &server));
                    }
                }
            }
            Some((_, name)) => name,
            None => alvo.to_owned(),
        };
        let alvo = alvo.as_str();
        self.linked_child(&me, alvo, "erro_nao_ligada").await?;
        let me_for_events = me.clone();
        let alvo_for_events = alvo.to_owned();
        let out = local_child_status(
            &self.st,
            alvo,
            a.offset.unwrap_or(0),
            a.answer_key.as_deref(),
            |listed| async move { self.child_events(&me_for_events, &alvo_for_events, listed).await },
        )
        .await?;
        Ok(dict(out))
    }

    /// Responde a pergunta aberta na filha ligada (desta máquina ou `servidor::filha`) pela rota `/answer`,
    /// uma vez só: a rota confere o `interaction_id` e recusa o que mudou (`erro_interacao_desatualizada`).
    async fn child_answer(&self, headers: &HeaderMap, a: ChildAnswer) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        let sid = self.st.current_server_id();
        if let Some(refusal) = child_caller_refusal(&me, voice, &a.alvo, &sid) { return Err(refusal); }
        let local_alvo = match remote_target(&a.alvo)? {
            Some((server, name)) if server != sid => {
                guest_stays_here()?;
                match self.resolve_peer_target(&server).await? {
                    PeerTarget::Local => {
                        if name == me {
                            fail("self_target");
                            return Err(format!("recusado: '{}' é esta sessão", a.alvo));
                        }
                        name
                    }
                    PeerTarget::Remote(server) => {
                        if sid.is_empty() {
                            fail("server_id_missing");
                            return Err("CP_SERVER_ID ausente no backend/.env — obrigatório pra responder filha noutra máquina".into());
                        }
                        let body = json!({
                            "parent": format!("{sid}::{me}"),
                            "interaction_id": a.interaction_id,
                            "answers": a.answers,
                        });
                        let path = format!("/api/sessions/{}/linked-child-answer", segment(&name));
                        let peers = self.st.peers.with_message_source(MessageContext::current().wire_source());
                        crate::groups::notice_hold::wrote_to(&format!("{server}::{name}"));
                        let sent = peers.call_unsent(&server, reqwest::Method::POST, &path, Some(&body)).await;
                        return remote_answer_outcome(sent, &server, "child_status");
                    }
                }
            }
            Some((_, name)) => name,
            None => a.alvo.clone(),
        };
        self.linked_child(&me, &local_alvo, "erro_nao_ligada").await?;
        let (status, value) = self.answer_child(&me, &local_alvo, &a.interaction_id, a.answers).await?;
        answer_outcome(status, value)
    }

    /// Quem chama alcança a filha desta máquina: as recusas do `child_answer` antes de ler a pergunta.
    /// A rota do `hangar-send --responder` passa pelas mesmas.
    pub(super) async fn answerable_child(&self, me: &str, voice: bool, alvo: &str) -> Result<(), String> {
        let sid = self.st.current_server_id();
        if let Some(refusal) = child_caller_refusal(me, voice, alvo, &sid) { return Err(refusal); }
        self.linked_child(me, alvo, "erro_nao_ligada").await
    }

    /// Manda `answers` à pergunta `interaction_id` da filha `alvo`, já conferida por `answerable_child`: o `(status,
    /// corpo)` da `/answer`, ou a recusa de antes de qualquer envio.
    pub(super) async fn answer_child(&self, me: &str, alvo: &str, interaction_id: &str, answers: Vec<Value>) -> Result<(u16, Value), String> {
        if let Some(refusal) = self.kind_refusal(alvo, interaction_id).await { return Err(refusal); }
        // Marcada antes da rota: a pergunta pode fechar já na resposta, e a que fecha sem a marca foi respondida na filha.
        let Some(attempt) = link_return::parent_answering(&self.st, alvo, interaction_id).await else {
            return Err(format!("link_returns_write_failed: não gravei que a resposta é sua; nada foi enviado a '{alvo}'. Tente de novo."));
        };
        crate::groups::notice_hold::wrote_to(alvo);
        let body = json!({"answers": answers, "interaction_id": interaction_id});
        let (api, token, st, me, guest) = (self.api.clone(), self.st.cfg.auth_token.clone(), self.st.clone(), me.to_owned(), acting_guest());
        let (path, target) = (format!("/api/sessions/{}/answer", segment(alvo)), alvo.to_owned());
        // Rota e conclusão numa tarefa própria: quem corta a chamada (cliente MCP, `hangar-send`) não deixa a marca à espera.
        let answered = tokio::spawn(MessageContext::current().scope(async move {
            let (status, value) = call_route(api, &token, guest.map(|guest| (&st, guest)), Some(&me), Method::POST, &path, Some(body)).await;
            link_return::parent_answer_settled(&st, &target, &attempt, link_return::answer_maybe_sent(status, &value)).await;
            (status, value)
        }));
        let (status, value) = answered.await.map_err(|e| format!("child_answer_failed: a resposta não terminou ({e})"))?;
        // A rota rodou noutra tarefa, fora do marcador desta chamada: a causa entra aqui.
        let _ = FAILURE.try_with(|marked| marked.set(route_failure(status, None, &value)));
        Ok((status, value))
    }

    /// Menu e permissão são do dono: recusados antes de montar ou mandar qualquer resposta.
    pub(super) async fn kind_refusal(&self, alvo: &str, interaction_id: &str) -> Option<String> {
        answer_refusal(self.interaction_kind(alvo, interaction_id).await.as_ref(), alvo)
    }

    /// A linha da filha na lista, com a pergunta aberta e o formulário dela.
    pub(super) async fn child_row(&self, alvo: &str) -> Result<Option<SessionRow>, String> {
        let produced = self.st.list.snapshot().await.map_err(|_| "child_answer_list_failed: a lista de sessões não respondeu")?;
        Ok(produced.rows.iter().find(|r| r.name == alvo).cloned())
    }

    /// O tipo da interação pelo mesmo vínculo que a rota confere; vínculo ilegível ou ID fora da loja é `None`.
    async fn interaction_kind(&self, alvo: &str, id: &str) -> Option<InteractionKind> {
        interaction_kind_for(&self.st, alvo, id).await
    }

    /// O estado de uma sessão desta máquina e a resposta final dela, sem exigir ligação: para quem age como o dono.
    pub(super) async fn final_answer(&self, alvo: &str, offset: usize, answer_key: Option<&str>) -> Result<Value, String> {
        let name = alvo.to_owned();
        local_child_status(&self.st, alvo, offset, answer_key, |listed| async move {
            collect_child_events(&name, listed, |limit| {
                let path = format!("/api/sessions/{}/history?limit={limit}&no_reopen=1", segment(&name));
                async move { Ok(self.route(Method::GET, &path, None).await) }
            }).await
        }).await
    }

    /// O fim do histórico até o último pedido, pulando o continue sozinho como o retorno. Rota com erro ou corpo torto é erro, nunca página vazia.
    /// `listed`: a filha está na lista; sem transcript ainda, ela acabou de nascer e não tem resposta.
    async fn child_events(&self, me: &str, alvo: &str, listed: bool) -> Result<Vec<ChatEvent>, String> {
        collect_child_events(alvo, listed, |limit| async move {
            let path = format!("/api/sessions/{}/history?limit={limit}&no_reopen=1", segment(alvo));
            Ok(self.route_from(Some(me), Method::GET, &path, None).await)
        })
        .await
    }

    /// O navegador fica no app que mostrou a sessão por último: o de outra máquina quando ele a mostrou depois do app
    /// desta (ou este não existe). Se o de lá desligou, a `browser-cmd` recusa em vez de cair num navegador daqui.
    fn remote_browser(&self, name: &str, home: &std::path::Path) -> Result<bool, String> {
        let (seen, attached) = self.st.browser_host.route(name);
        nav::browser_is_remote(seen, attached, || nav::local_focus(home, name), || nav::local_app(home),
            || nav::local_app_dead(home)).map_err(unavailable)
    }

    /// A troca de navegador que o agente ainda não soube, numa linha `aviso:` a juntar à resposta.
    fn moved_notice(&self, name: &str) -> Option<String> {
        self.st.browser_host.take_moved(name).map(|moved| format!("aviso: {}", moved.message()))
    }

    /// O verbo vai pela `browser-cmd` ao app de quem usa a sessão em outra máquina.
    async fn host_verb(&self, name: &str, verb: &str, args: &[String], tab: Option<i64>, deadline: Duration) -> Result<String, nav::Unavailable> {
        let body = nav::host_body(verb, args, tab, deadline);
        let (status, value) = self.route(Method::POST, &format!("/api/sessions/{}/browser-cmd", segment(name)), Some(body)).await;
        nav::host_answer(status, &value, nav::local_app(&self.home()).unwrap_or(false)).map(answered)
    }

    /// Abre ou navega o navegador da sessão em `url` (endereço ou arquivo `.html`) e devolve onde parou, com a página montada.
    async fn open_browser(&self, me: &str, home: &std::path::Path, url: &str, remote: bool, since: u64) -> Result<nav::Opened, String> {
        if remote {
            // O app de lá só responde com o navegador pronto: a resposta é a URL, como a do `url`.
            let text = self.host_verb(me, "open", &[url.to_owned()], None, Duration::from_secs(20)).await.map_err(unavailable)?;
            return nav::Opened::of(&text).ok_or(text);
        }
        let before = nav::url_before(home, me);
        self.ok(Method::POST, &format!("/api/sessions/{}/nav", segment(me)), Some(json!({"url": url}))).await?;
        nav::wait_ready(&self.http, home, me, since, before.as_deref(), url).await.map_err(unavailable)
    }

    async fn browser_open(&self, headers: &HeaderMap, a: BrowserOpen) -> Outcome {
        note_browser_verb("open");
        let me = self.me(headers, &a.sessao).await?;
        let (since, home) = (now_ms(), self.home());
        let remote = self.remote_browser(&me, &home);
        let notice = self.moved_notice(&me);
        let remote = remote.map_err(|e| noted(e, notice.as_deref()))?;
        let opened = self.open_browser(&me, &home, &a.url, remote, since).await.map_err(|e| noted(e, notice.as_deref()))?;
        let mut out = json!({"ok": true, "url": opened.url});
        let phone = crate::session_write::input::owner_on_phone(&self.st, &me).await.then(|| PHONE_BROWSER.to_owned());
        let avisos: Vec<String> = notice.into_iter().chain(opened.note).chain(phone).collect();
        if !avisos.is_empty() { out["avisos"] = json!(avisos); }
        Ok(dict(out))
    }

    /// Sem nada a informar, lê; com etapa, nota ou evidências, relata. As duas pelas rotas de Tickets.
    async fn mission(&self, headers: &HeaderMap, a: Mission) -> Outcome {
        let me = self.me(headers, &a.sessao).await?;
        let rows=self.st.list.snapshot().await.map_err(|_|"ticket_session_unavailable: não foi possível conferir a vida da sessão")?;
        let key=hangar_mission::http::Notify::identity(&*self.st.mission_notify,me.clone()).await.map_err(|error|error.to_string())?;
        let life=rows.rows.iter().find(|row|row.name==me).and_then(|row|row.lifecycle_id.clone()).or_else(||key.as_ref().map(|key|format!("k:{key}")));
        let group=match &self.st.groups {Some(groups)=>groups.link(&me).await.map_err(|_|"ticket_groups_unavailable: grupo ilegível")?,None=>None};
        let query=|session:&str| {
            let mut fields=vec![("session",session.to_owned())];
            if let Some(key)=&key {fields.push(("key",key.clone()));}
            if let Some(group)=&group {fields.push(("group_id",group.gid.clone()));}
            format!("/api/mission/session?{}",form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish())
        };
        let (status,local)=self.route(Method::GET,&query(&me),None).await;
        let mut owner=None;
        let mut value=local;
        let mut session=me.clone();
        if !(200..300).contains(&status) && status!=404 {return Err(coded(status,&value));}
        {
            let mut servers=std::collections::BTreeSet::new();
            if let Some(life)=&life {
                let (store,name,life)=(self.st.mission.clone(),me.clone(),life.clone());
                if let Some(owner)=tokio::task::spawn_blocking(move||store.remote_owner(&name,&life)).await.map_err(|_|"ticket_remote_unavailable: leitura do vínculo interrompida")?.map_err(|_|"ticket_remote_unavailable: vínculo ilegível")? {servers.insert(owner);}
            }
            if let Some(group)=&group {
                let (store,gid)=(self.st.mission.clone(),group.gid.clone());
                if let Some(owner)=tokio::task::spawn_blocking(move||store.remote_group(&gid)).await.map_err(|_|"ticket_remote_unavailable: leitura do grupo interrompida")?.map_err(|_|"ticket_remote_unavailable: vínculo do grupo ilegível")? {servers.insert(owner);}
                servers.extend(group.peers.iter().filter_map(|name|name.split_once("::").map(|(server,_)|server.to_owned())));
                if let Some(fed)=&group.fed {servers.insert(fed.owner.clone());}
            }
            servers.remove(&self.st.server_id);
            let known=self.st.peers.ids();
            let remote_session=format!("{}::{me}",self.st.server_id);
            for server in servers.into_iter().filter(|server|known.contains(server)) {
                let reply=self.st.peers.send_secret(false,&server,reqwest::Method::GET,&query(&remote_session),None,1024*1024).await;
                match reply {
                    Ok((_,raw))=> {
                        let found:Value=serde_json::from_slice(&raw).map_err(|_|"ticket_remote_invalid: resposta de ticket ilegível")?;
                        let _:hangar_mission::model::Item=serde_json::from_value(found["item"].clone()).map_err(|_|"ticket_remote_invalid: resposta de ticket incompleta")?;
                        let selected=owner.is_some() || (200..300).contains(&status);
                        if selected {
                            let current_active=value["item"]["delivered_at"].is_null();
                            let next_active=found["item"]["delivered_at"].is_null();
                            if current_active && next_active {return Err("ticket_group_conflict: o grupo está associado a tickets em máquinas diferentes".into());}
                            if current_active || !next_active && value["item"]["delivered_at"].as_str()>=found["item"]["delivered_at"].as_str() {continue;}
                        }
                        owner=Some(server);value=found;session=remote_session.clone();
                    }
                    Err(crate::groups::peers::PeerError::Refused {status:404,detail}) if detail["code"]=="mission_session_not_linked"=>{},
                    Err(_)=>return Err("ticket_remote_unavailable: não foi possível conferir o ticket na outra máquina".into()),
                }
            }
            if owner.is_none() && status==404 {
                // Sem vínculo, a revisão ainda pode vir pela branch.
                crate::work_review_watch::refresh_session(&self.st,&me);
                return Err(coded(status,&value));
            }
        }
        if let Some((owner,life))=owner.as_ref().zip(life.as_ref()) {
            let (store,name,life,owner,gid)=(self.st.mission.clone(),me.clone(),life.clone(),owner.clone(),group.as_ref().map(|group|group.gid.clone()));
            tokio::task::spawn_blocking(move|| {
                store.remember_remote(&name,&life,&owner)?;
                if let Some(gid)=gid {store.remember_remote_group(&gid,&owner)?;}
                Ok::<_,hangar_mission::store::Error>(())
            }).await.map_err(|_|"ticket_remote_unavailable: gravação do vínculo interrompida")?.map_err(|_|"ticket_remote_unavailable: não foi possível guardar o vínculo")?;
        }
        if a.etapa.is_none() && a.nota.is_none() && a.evidencias.is_empty() {
            // A skill chama a leitura no meio do turno para a revisão andar; ticket de outra máquina fica fora.
            if owner.is_none() {crate::work_review_watch::refresh_session(&self.st,&me);}
            return Ok(dict(value));
        }
        let evidence:Vec<Value>=a.evidencias.into_iter().map(|e|json!({"path":e.caminho,"caption":e.legenda})).collect();
        let mut body=json!({"session":session,"key":key,"group_id":group.map(|group|group.gid),"connector":value["item"]["connector"],"ticket_id":value["item"]["ticket_id"],"history_revision":value["item"]["history"].as_array().map(Vec::len),"stage":a.etapa,"note":a.nota,"evidence":evidence});
        if let Some(owner)=owner {
            body["source_server"]=json!(self.st.server_id);
            let (_,raw)=match self.st.peers.send_secret(true,&owner,reqwest::Method::POST,"/api/mission/report",Some((body.to_string().into_bytes(),"application/json")),1024*1024).await {
                Ok(reply)=>reply,
                Err(crate::groups::peers::PeerError::Refused {status,detail}) if status<500=>return Err(coded(status,&json!({"detail":detail}))),
                Err(_)=>return Err("ticket_remote_report_uncertain: confira o ticket antes de repetir; a outra máquina não confirmou o relato".into()),
            };
            let value:Value=serde_json::from_slice(&raw).map_err(|_|"ticket_remote_report_uncertain: a resposta do relato ficou ilegível; confira antes de repetir")?;
            return Ok(dict(value));
        }
        let (status,value)=self.route_from(Some(&me),Method::POST,"/api/mission/report",Some(body)).await;
        crate::work_review_watch::refresh_session(&self.st,&me);
        if (200..300).contains(&status) {Ok(dict(value))} else {Err(coded(status,&value))}
    }

    async fn org_members(&self, headers: &HeaderMap, a: OrgMembersArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::ORGS).await?;
        }
        let from = (!voice).then_some(me.as_str());
        let (p_status, profile) = self.route_from(from, Method::GET, "/api/orgs/profile", None).await;
        if !(200..300).contains(&p_status) {
            return Err(coded(p_status, &profile));
        }
        let (status, value) = self.route_from(from, Method::GET, "/api/orgs", None).await;
        if !(200..300).contains(&status) {
            return Err(coded(status, &value));
        }
        let mut orgs = value["orgs"].as_array().cloned().unwrap_or_default();
        if let Some(org_filter) = a.org.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let target = org_filter.to_ascii_lowercase();
            orgs.retain(|o| o["slug"].as_str() == Some(target.as_str()));
            if orgs.is_empty() {
                return Err(format!("erro_org_nao_encontrado: você não participa da empresa '{target}'"));
            }
        }
        let mut enriched = Vec::with_capacity(orgs.len());
        for mut org in orgs {
            if let Some(slug) = org["slug"].as_str() {
                let mpath = format!("/api/orgs/{}/members", segment(slug));
                let (m_status, m_val) = self.route_from(from, Method::GET, &mpath, None).await;
                if !(200..300).contains(&m_status) {
                    return Err(coded(m_status, &m_val));
                }
                let members = m_val.get("members").cloned().unwrap_or_else(|| json!([]));
                org["members"] = members;
            }
            enriched.push(org);
        }
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::ORGS).await?;
        }
        Ok(dict(json!({
            "account": profile["account"],
            "display_name": profile["display_name"],
            "orgs": enriched,
        })))
    }

    async fn org_pair_request(&self, headers: &HeaderMap, a: OrgPairRequestArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if voice {
            return Err("a assistente de voz não é uma sessão: o pedido de par da empresa sai de uma sessão ativa".into());
        }
        super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::ORGS).await?;
        let org_slug = match a.org.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(slug) => slug.to_ascii_lowercase(),
            None => {
                let (status, value) = self.route_from(Some(&me), Method::GET, "/api/orgs", None).await;
                if !(200..300).contains(&status) {
                    return Err(coded(status, &value));
                }
                let slugs: Vec<String> = value["orgs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| o["slug"].as_str().map(str::to_owned))
                    .collect();
                hangar_org::select_org_slug(None, &slugs)
                    .map_err(|e| format!("{}: {}", e.code(), e))?
            }
        };
        let path = format!("/api/sessions/{}/org-pair-request", segment(&me));
        let mut body = json!({
            "org": org_slug,
            "to_account": a.member.trim().trim_start_matches('@').to_ascii_lowercase(),
        });
        if let Some(note) = a.note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            body["note"] = json!(note);
        }
        let (status, value) = self.route_from(Some(&me), Method::POST, &path, Some(body)).await;
        if (200..300).contains(&status) {
            Ok(dict(value))
        } else {
            Err(coded(status, &value))
        }
    }

    async fn webhooks(&self, headers: &HeaderMap, a: WebhooksArgs) -> Outcome {
        let (me, voice) = self.caller(headers).await?;
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::WEBHOOKS).await?;
        }
        let from = (!voice).then_some(me.as_str());
        let action = a.action.as_str();
        let req_id_seg = |val: Option<&str>, field: &str| -> Result<String, String> {
            val.map(str::trim)
                .filter(|s| !s.is_empty())
                .map(segment)
                .ok_or_else(|| format!("webhooks {action}: informe `{field}`"))
        };
        let (method, path, body) = match action {
            "list" => (Method::GET, "/api/webhooks".to_owned(), None),
            "create" => {
                let name = a.name.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    .ok_or_else(|| "webhooks create: informe `name`".to_owned())?;
                let port = a.port.ok_or_else(|| "webhooks create: informe `port`".to_owned())?;
                let scope = a.scope.as_deref().unwrap_or(if voice { "machine" } else { "session" });
                let mut payload = json!({
                    "name": name,
                    "port": port,
                    "target_path": a.target_path.unwrap_or_default(),
                    "scope": scope,
                });
                if scope == "session" {
                    if voice {
                        return Err("webhooks create: use scope='machine' fora de uma sessão ativa".into());
                    }
                    payload["session_name"] = json!(me);
                }
                if let Some(methods) = a.allowed_methods {
                    payload["allowed_methods"] = json!(methods);
                }
                if let Some(limit) = a.rate_limit_per_min {
                    payload["rate_limit_per_min"] = json!(limit);
                }
                if let Some(max_body) = a.max_body_bytes {
                    payload["max_body_bytes"] = json!(max_body);
                }
                if let Some(ips) = a.allowed_ips {
                    payload["allowed_ips"] = json!(ips);
                }
                (Method::POST, "/api/webhooks".to_owned(), Some(payload))
            }
            "update" => {
                let id = req_id_seg(a.id.as_deref(), "id")?;
                let mut payload = serde_json::Map::new();
                if let Some(name) = a.name { payload.insert("name".into(), json!(name)); }
                if let Some(port) = a.port { payload.insert("port".into(), json!(port)); }
                if let Some(target_path) = a.target_path { payload.insert("target_path".into(), json!(target_path)); }
                if let Some(methods) = a.allowed_methods { payload.insert("allowed_methods".into(), json!(methods)); }
                if let Some(limit) = a.rate_limit_per_min { payload.insert("rate_limit_per_min".into(), json!(limit)); }
                if let Some(max_body) = a.max_body_bytes { payload.insert("max_body_bytes".into(), json!(max_body)); }
                if let Some(ips) = a.allowed_ips { payload.insert("allowed_ips".into(), json!(ips)); }
                (Method::PATCH, format!("/api/webhooks/{id}"), Some(Value::Object(payload)))
            }
            "pause" => (Method::POST, format!("/api/webhooks/{}/pause", req_id_seg(a.id.as_deref(), "id")?), Some(json!({}))),
            "resume" => (Method::POST, format!("/api/webhooks/{}/resume", req_id_seg(a.id.as_deref(), "id")?), Some(json!({}))),
            "rotate" => (Method::POST, format!("/api/webhooks/{}/rotate", req_id_seg(a.id.as_deref(), "id")?), Some(json!({}))),
            "delete" => (Method::DELETE, format!("/api/webhooks/{}", req_id_seg(a.id.as_deref(), "id")?), None),
            "requests" => {
                let id = req_id_seg(a.id.as_deref(), "id")?;
                let path = match a.limit {
                    Some(limit) => format!("/api/webhooks/{id}/requests?limit={limit}"),
                    None => format!("/api/webhooks/{id}/requests"),
                };
                (Method::GET, path, None)
            }
            "clear" => (Method::DELETE, format!("/api/webhooks/{}/requests", req_id_seg(a.id.as_deref(), "id")?), None),
            "replay" => {
                let id = req_id_seg(a.id.as_deref(), "id")?;
                let req_id = req_id_seg(a.request_id.as_deref(), "request_id")?;
                (Method::POST, format!("/api/webhooks/{id}/requests/{req_id}/replay"), Some(json!({})))
            }
            other => return Err(format!("webhooks: ação '{other}' desconhecida; use list, create, update, pause, resume, rotate, delete, requests, clear ou replay")),
        };
        let (status, value) = self.route_from(from, method, &path, body).await;
        if !voice {
            super::shared_guard::ensure_unshared(&self.st, &self.api, &me, super::shared_guard::WEBHOOKS).await?;
        }
        if (200..300).contains(&status) {
            Ok(dict(value))
        } else {
            Err(coded(status, &value))
        }
    }

    async fn html_render(&self, headers: &HeaderMap, a: HtmlRender) -> Outcome {
        if [a.html.is_some(), a.path.is_some(), a.url.is_some(), a.before_after.is_some(), a.presentation.is_some()].into_iter().filter(|given| *given).count() != 1 {
            fail("erro_pagina_html_ou_url");
            return Err("erro_pagina_html_ou_url: passe só um: presentation, before_after, html, path ou url".into());
        }
        if a.presentation.is_some() && acting_guest().is_some() {
            fail("erro_pagina_invalida");
            return Err("erro_pagina_invalida: na sessão de convidado passe html, não presentation".into());
        }
        let me = self.me(headers, &a.sessao).await?;
        // A página de antes e depois usa as cores do tema do Hangar.
        let own_theme = a.own_theme && a.before_after.is_none();
        let mut _copies = None;
        let html = match (a.path, a.before_after) {
            (Some(path), _) => Some(page_file(path).await.inspect_err(|_| fail("erro_pagina_invalida"))?),
            (None, Some(screens)) => {
                let (html, copies) = before_after_page(screens).await.inspect_err(|_| fail("erro_pagina_invalida"))?;
                _copies = Some(copies);
                Some(html)
            }
            (None, None) => a.html,
        };
        let mut payload = json!({"session": me, "title": a.title, "draft": a.draft});
        match (a.url, html) {
            _ if a.presentation.is_some() => payload["presentation"] = a.presentation.map(presentation_spec).unwrap_or_default(),
            (Some(url), _) => payload["url"] = json!(url),
            (None, html) => payload["html"] = json!(html),
        }
        if own_theme { payload["own_theme"] = json!(true); }
        for (key, value) in [("height", a.height.map(Value::from)), ("width", a.width.map(Value::from)), ("theme", a.theme.map(Value::from))] {
            if let Some(value) = value { payload[key] = value; }
        }
        let answer = crate::pages::routes::publish_value(&self.st, payload).await;
        if answer["ok"] != true {
            let (code, detail) = (answer["error"]["code"].as_str().unwrap_or("erro_paginas_indisponivel"), answer["error"]["detail"].as_str().unwrap_or(""));
            fail(hangar_telemetry::events::Code::known(code, hangar_telemetry::events::MCP_CAUSES).as_str());
            return Err(if detail.is_empty() { code.to_owned() } else { format!("{code}: {detail}") });
        }
        let result = answer["result"].clone();
        // O print do rascunho volta na resposta, como o `shot` do navegador; o estruturado fica igual.
        let shot = result["draft"]["shot"].as_str().map(PathBuf::from).filter(|p| p.is_file());
        let Some(shot) = shot else { return Ok(dict(result)) };
        let shots = tokio::task::spawn_blocking(move || tall_image(&shot)).await.unwrap_or_default();
        let mut out = CallToolResult::success(std::iter::once(ContentBlock::text(dumps_unicode(&result, false))).chain(shots).collect());
        out.structured_content = Some(result);
        Ok(out)
    }

    fn nav_lock(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        crate::visual::nav_lock(&self.st, name)
    }

    async fn nav_verb(&self, name: &str, verb: &str, mut args: Vec<String>, tab: Option<i64>) -> Result<String, String> {
        note_browser_verb(verb);
        if let Some(refusal) = verb_refusal(verb) { return Err(refusal); }
        if verb == "eval" && args.is_empty() { fail("invalid_verb_args"); return Err("eval precisa de um trecho JS".into()); }
        let home = self.home();
        if verb == "shot" {
            // Caminho nosso e estável, que o app do celular consegue servir.
            let safe = regex::Regex::new(r"\W+").map_err(|e| e.to_string())?.replace_all(name, "-").into_owned();
            let dir = nav::nav_dir(&home).join("shots").join(safe);
            std::fs::create_dir_all(&dir).map_err(|e| { fail("shot_dir_failed"); format!("pasta dos prints: {e}") })?;
            args = vec![dir.join(format!("{}.png", now_ms())).to_string_lossy().into_owned()];
        }
        let timeout = if verb == "login" { LOGIN_TIMEOUT } else { nav::VERB_TIMEOUT };
        let remote = self.remote_browser(name, &home);
        let notice = self.moved_notice(name);
        let remote = remote.map_err(|e| noted(e, notice.as_deref()))?;
        // `goto` sem navegador aberto, ou num arquivo, abre: recusar só custava ao agente outra chamada.
        if let ("goto", None, Some(url)) = (verb, tab, args.first().filter(|url| !url.trim().is_empty()))
            && (!matches!(crate::pages::routes::html_file(url), Ok(None)) || (!remote && nav::goto_opens(&home, name))) {
            let opened = self.open_browser(name, &home, url, remote, now_ms()).await.map(|at| format!("ok: goto {at}"));
            return with_notice(opened, notice.as_deref());
        }
        // Numa aba, o arquivo vai pelo endereço da página dele: o app não lê caminho do disco.
        if !remote && matches!(verb, "goto" | "tab-new") && let Some(file) = args.first().map_or(Ok(None), |url| crate::pages::routes::html_file(url))? {
            let page = crate::pages::routes::save_html_file(&self.st, name, file).await.map_err(|(_, msg)| msg)?;
            args[0] = crate::nav_requests::resolve_url(name, &page, self.st.cfg.listen, &self.st.list.nav.tickets, crate::nav_requests::now() as u64)
                .map_err(|(_, msg)| msg.to_owned())?;
        }
        let answer = if remote { self.host_verb(name, verb, &args, tab, timeout).await }
            else { nav::verb(&self.http, &home, name, verb, &args, tab, timeout).await.map(answered) };
        let answer = answer.map(|a| crate::nav_requests::without_ticket(&a).into_owned());
        let answer = match answer.map_err(unavailable) { Ok(a) if !a.starts_with("erro:") => Ok(a), Ok(a) | Err(a) => Err(a) };
        with_notice(answer, notice.as_deref())
    }

    async fn browser(&self, headers: &HeaderMap, a: Browser) -> Outcome {
        note_browser_verb(&a.verbo);
        let me = self.me(headers, &a.sessao).await?;
        let args = step_args(a.args.as_ref())?;
        let answer = {
            let lock = self.nav_lock(&me);
            let _held = lock.lock().await;
            self.nav_verb(&me, &a.verbo, args, a.aba).await?
        };
        // O print volta na resposta: o agente vê sem outra ida ao disco.
        let first = answer.lines().next().unwrap_or_default();
        let shot = (a.verbo == "shot").then(|| PathBuf::from(first.strip_prefix("ok: shot ").unwrap_or(first).trim()))
            .filter(|p| p.is_file()).and_then(|p| image(&p));
        Ok(match shot {
            Some(shot) => CallToolResult::success(vec![ContentBlock::text(answer), shot]),
            None => text(answer),
        })
    }

    async fn browser_batch(&self, headers: &HeaderMap, a: Batch) -> Outcome {
        let me = self.me(headers, &a.sessao).await?;
        let lock = self.nav_lock(&me);
        let _held = lock.lock().await;
        let mut done: Vec<Value> = Vec::new();
        for (i, step) in a.passos.iter().enumerate() {
            let verb = step.get("verbo").and_then(Value::as_str).unwrap_or_default();
            note_browser_verb(verb);
            let ran = match step_args(step.get("args")) {
                Ok(args) => self.nav_verb(&me, verb, args, step.get("aba").and_then(Value::as_i64)).await,
                Err(e) => Err(e),
            };
            match ran {
                Ok(answer) => done.push(Value::String(answer)),
                Err(e) => return Err(format!("parou no passo {i} ({verb}): {e}\nfeitos antes: {}", dumps_unicode(&Value::Array(done), false))),
            }
        }
        Ok(dict(json!({"feitos": done})))
    }

    /// `hangar-preview objetivo|confere` em nome da sessão, com a chave do servidor. Só para sessão que
    /// nasceu com o Jev (o `headersHelper` repassa o `HANGAR_JEV` dela); a voz usa a do servidor.
    async fn jev_cli(&self, headers: &HeaderMap, sessao: &str, args: Vec<String>, limit: Duration) -> Result<(i32, String), String> {
        let (_, voice) = self.caller(headers).await?;
        if !voice && header(headers, "x-hangar-jev").as_deref() != Some("on") { fail("jev_off"); return Err(JEV_OFF.into()); }
        let target = self.me(headers, sessao).await?;
        // `runtime-config.json` da conta do servidor (`settings.projects_dir.parent`, a pasta `claude` da lista).
        let base = self.st.list.env().dirs.as_ref().map(|d| d.claude.clone())
            .unwrap_or_else(|| crate::accounts::environment::AccountEnvironment::capture().claude_base);
        let runtime = std::fs::read(base.join("runtime-config.json")).ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let mut env: Vec<(String, String)> = std::env::vars()
            .filter(|(k, _)| k != "TYPESAFE_API_KEY" && !k.starts_with("JEV_")
                && !matches!(k.as_str(), "CP_AUTH_TOKEN" | "HANGAR_INTERNAL_SECRET" | "HANGAR_RUNTIME_INSTANCE" | "HANGAR_AUTH_CONTEXT"))
            .collect();
        let proxy = hangar_jev_aux_usage::ProxyAccess::new(self.st.cfg.listen.port(), &self.st.cfg.auth_token);
        env.extend(crate::session_open::claude::jev_pairs(true, &runtime, proxy.as_ref()));
        if !env.iter().any(|(k, v)| k == "TYPESAFE_API_KEY" && !v.is_empty()) { fail("jev_unconfigured"); return Err(JEV_UNCONFIGURED.into()); }
        let node = crate::runtime::process::resolve_program("node", env.iter().map(|(k, v)| (k, v)))
            .ok_or("node não encontrado no PATH do backend: o objetivo roda pelo hangar-preview")?;
        // A raiz da instalação; sem ela, a da cópia onde o servidor roda.
        let home = crate::accounts::environment::AccountEnvironment::capture().home;
        let scripts = crate::install_root::root(&home).or_else(crate::session_open::cli::server_root).unwrap_or_default().join("scripts");
        let mut script = scripts.join("hangar-preview-jev.cjs");
        // Volta de versão: a raiz anterior ainda tem o script Node inteiro no lugar do atalho.
        let old = scripts.join("hangar-preview");
        if !script.is_file() && std::fs::read(&old).is_ok_and(|raw| raw.starts_with(b"#!/usr/bin/env node")) { script = old; }
        // Mesma trava dos verbos: um `browser` no meio refaria o snapshot e trocaria as refs do Jev.
        let lock = self.nav_lock(&target);
        let _held = lock.lock().await;
        let mut command = tokio::process::Command::new(node);
        command.arg(script).args(&args).args(["--sessao", &target]).env_clear().envs(env)
            .stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = match tokio::time::timeout(limit, command.output()).await {
            Err(_) => return Err(format!("o Jev não terminou em {}s; a página ficou onde parou (veja com browser snapshot)", limit.as_secs())),
            Ok(Err(e)) => return Err(format!("hangar-preview não rodou: {e}")),
            Ok(Ok(out)) => out,
        };
        // ponytail: a saída e o erro vêm um depois do outro, não intercalados como no cano único do Python.
        let mut joined = String::from_utf8_lossy(&out.stdout).into_owned();
        joined.push_str(&String::from_utf8_lossy(&out.stderr));
        Ok((out.status.code().unwrap_or(-1), joined.replace("hangar-preview: ", "").trim().to_owned()))
    }

    async fn browser_goal(&self, headers: &HeaderMap, a: Goal) -> Outcome {
        let mut args = a.cli_args();
        // O script roda no cwd do servidor: a pasta do roteiro sai do git onde a sessão trabalha.
        let target = self.me(headers, &a.sessao).await?;
        // Sem a lista, segue sem o cwd: a recusa dela não é a causa do que vier depois.
        let rows = self.ok(Method::GET, "/api/sessions", None).await.unwrap_or_else(|_| { clear_failure(); Value::Null });
        let row = rows.as_array().into_iter().flatten().find(|r| r["name"] == target.as_str());
        let cwd = row.and_then(|r| r["git_cwd"].as_str().filter(|c| !c.is_empty()).or_else(|| r["cwd"].as_str().filter(|c| !c.is_empty())));
        let note = match cwd {
            Some(cwd) => { args.extend(["--cwd".into(), cwd.to_owned()]); String::new() }
            None => "\naviso: cwd da sessão desconhecido (sessao nao encontrada); roteiro relativo ao backend ou no cache do usuário".into(),
        };
        let (code, output) = self.jev_cli(headers, &a.sessao, args, Duration::from_secs(300)).await?;
        let output = output + &note;
        if code != 0 { fail("goal_failed"); return Err(output); }
        let mut result = text(output.clone());
        result.structured_content = Some(json!({"result": output}));
        Ok(result)
    }

    /// `before`: print da tela (abre `url` se o navegador ainda não existe); `after`: print, diferença e a imagem dela.
    async fn visual_check(&self, headers: &HeaderMap, a: VisualCheck) -> Outcome {
        let me = self.me(headers, &a.sessao).await?;
        let url = a.url.as_deref().map(str::trim).filter(|u| !u.is_empty());
        let wait_for = a.wait_for.as_deref().map(str::trim).filter(|s| !s.is_empty());
        match a.state.as_str() {
            "before" => {
                // Sem navegador nesta sessão, abre na `url` pelo mesmo caminho do `browser_open`.
                let home = self.home();
                let open = url.is_some() && !self.remote_browser(&me, &home).unwrap_or(false) && nav::url_before(&home, &me).is_none();
                if open && let Some(url) = url {
                    self.browser_open(headers, BrowserOpen { url: url.to_owned(), sessao: a.sessao.clone() }).await?;
                }
                let lock = self.nav_lock(&me);
                let _held = lock.lock().await;
                let page = self.st.visual.before_with_wait(&crate::visual::ServerBrowser(&self.st), &me, crate::visual::Origin::Tool, if open { None } else { url }, wait_for).await?;
                let mut result = text(format!("ok: print de antes de {page}. Faça a mudança e chame visual_check com state after."));
                result.structured_content = Some(json!({"page": page}));
                Ok(result)
            }
            "after" => {
                let pairs = {
                    let lock = self.nav_lock(&me);
                    let _held = lock.lock().await;
                    self.st.visual.after_with_wait(&crate::visual::ServerBrowser(&self.st), &me, crate::visual::Origin::Tool, url, wait_for).await
                };
                if pairs.is_empty() {
                    return Err("não há print de antes desta tela: chame visual_check com state before (com url) antes de editar; depois de um after, o after pode ser chamado de novo no mesmo turno".into());
                }
                if pairs.iter().all(Result::is_err) {
                    let errors: Vec<&str> = pairs.iter().filter_map(|r| r.as_ref().err().map(String::as_str)).collect();
                    return Err(errors.join("; "));
                }
                let report = self.st.visual.report(&me, &pairs)
                    .ok_or("não há print de antes desta tela: chame visual_check com state before, antes da mudança")?;
                let mut blocks = vec![ContentBlock::text(report.clone())];
                for pair in pairs.iter().flatten() {
                    if let Ok(path) = self.st.visual.store.file(&me, &pair.id, "diff") && let Some(shot) = image(&path) { blocks.push(shot); }
                }
                let ids: Vec<&str> = pairs.iter().flatten().map(|pair| pair.id.as_str()).collect();
                // A comparação em HTML só abre no navegador desta máquina: o `nav` remoto não resolve o caminho relativo.
                // Na dúvida, não manda abrir um endereço que talvez não exista no app de lá.
                let remote = self.remote_browser(&me, &self.home()).unwrap_or(true);
                let compare: Vec<String> = pairs.iter().flatten().filter(|pair| pair.html)
                    .map(|pair| format!("/api/sessions/{}/visual/{}/compare", percent_encoding::utf8_percent_encode(&me, percent_encoding::NON_ALPHANUMERIC), pair.id)).collect();
                if !compare.is_empty() {
                    let how = if remote {
                        "o dono abre pelo cartão do fim do turno (o navegador desta sessão é de outra máquina, browser_open não abre este caminho)".to_owned()
                    } else {
                        format!("o dono abre pelo cartão do fim do turno; para abrir no navegador da sessão: browser_open com {}", compare.join(" ou "))
                    };
                    blocks[0] = ContentBlock::text(format!("{report}\nComparação em HTML (página inteira, o que mudou marcado): {how}."));
                }
                let mut result = CallToolResult::success(blocks);
                result.structured_content = Some(json!({"report": report, "pairs": ids, "compare": compare}));
                Ok(result)
            }
            _ => { fail("invalid_verb_args"); Err("state precisa ser before ou after".into()) }
        }
    }

    async fn browser_check(&self, headers: &HeaderMap, a: Check) -> Outcome {
        let (code, output) = self.jev_cli(headers, &a.sessao, vec!["confere".into(), a.estado], Duration::from_secs(60)).await?;
        let confidence = regex::Regex::new(r"confere: ([0-9.]+)").ok()
            .and_then(|r| r.captures(&output)).and_then(|c| c[1].parse::<f64>().ok());
        // Saída 1 também vem de app fechado ou navegador sumido: sem a linha do Jev é erro, não "ainda não".
        match confidence {
            Some(confidence) if code == 0 || code == 1 => Ok(dict(json!({"sim": code == 0, "confianca": confidence}))),
            _ => Err(output),
        }
    }
}

/// A espera do `whatsapp_draft` pelas rotas do dono, com o relógio de verdade.
struct DraftRoute<'a> {
    tools: &'a Tools,
    me: String,
    /// A lista dos pendentes: a resposta do dono a muda e acorda a pausa.
    feed: Option<tokio::sync::watch::Receiver<Option<Arc<outbox::Feed>>>>,
}

/// A criação do rascunho pela rota do dono, com a guarda que o recusa se ninguém ler o resultado, e o prazo da chamada
/// guardado para o cartão.
async fn create_draft(api: Router, token: String, me: String, body: Value, wa: Option<Arc<hangar_whatsapp::WhatsApp>>,
    deadline: chrono::DateTime<chrono::Utc>, progress: Arc<outbox::Progress>) -> Result<(Value, String, whatsapp::DeclineOnDrop), String> {
    let (status, created) = call_route(api.clone(), &token, None, Some(&me), Method::POST, "/api/whatsapp/outbox", Some(body)).await;
    if !(200..300).contains(&status) {
        let error = coded(status, &created);
        return Err(if whatsapp::reply_lost(&error) { format!("{error}; {}", outbox::DRAFT_MAYBE_CREATED) } else { error });
    }
    let id = created["id"].as_str().filter(|id| outbox::id_ok(id)).map(str::to_owned)
        .ok_or_else(|| format!("whatsapp_bad_reply: o serviço criou o rascunho sem id; {}", outbox::DRAFT_MAYBE_CREATED))?;
    let decline = whatsapp::DeclineOnDrop::new(api, token, me, id.clone(), progress);
    if let Some(wa) = wa { wa.outbox().track(&id, deadline); }
    Ok((created, id, decline))
}

/// O que falta até `by`; já passado, nada.
fn left(by: chrono::DateTime<chrono::Utc>) -> Duration {
    (by - chrono::Utc::now()).to_std().unwrap_or_default()
}

impl outbox::DraftPort for DraftRoute<'_> {
    fn now(&self) -> chrono::DateTime<chrono::Utc> { chrono::Utc::now() }

    async fn read(&mut self, id: &str, by: chrono::DateTime<chrono::Utc>) -> Option<outbox::Read> {
        tokio::time::timeout(left(by), self.tools.draft_read(&self.me, id)).await.ok()
    }

    async fn decline(&mut self, id: &str, by: chrono::DateTime<chrono::Utc>) -> Option<Result<outbox::Declined, String>> {
        let path = whatsapp::draft_path(id, "/decline");
        let (status, value) = tokio::time::timeout(left(by), self.tools.route_from(Some(&self.me), Method::POST, &path, None)).await.ok()?;
        Some(match outbox::Declined::of(status, &value, None) {
            outbox::Declined::Unconfirmed => Err(coded(status, &value)),
            declined => Ok(declined),
        })
    }

    async fn pause(&mut self, until: chrono::DateTime<chrono::Utc>) {
        let wait = (until - chrono::Utc::now()).to_std().unwrap_or_default();
        let changed = async {
            if let Some(feed) = self.feed.as_mut() && feed.changed().await.is_ok() { return; }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = changed => {}
        }
    }
}

/// Ligar o assistente próprio: a sessão pede, o dono responde no cartão do app.
impl Tools {
    async fn connect_assistant(&self, headers: &HeaderMap, a: ConnectAssistant) -> Outcome {
        let deadline = tokio::time::Instant::now() + exec::BUDGET;
        let (name, origin) = self.resolve(headers).await?;
        if !origin.is_session() { return Err("own_assistant_not_a_session: só uma sessão do Hangar pede para ligar um assistente".into()); }
        self.vault_agent(&name).await?;
        // A identidade pode mudar depois da partida, e o app só acha a sessão pela atual.
        let machine = Some(self.st.current_server_id()).filter(|id| !id.is_empty()).unwrap_or_else(|| "local".into());
        let waiting = self.st.own_assistant_requests.open(&machine, &name, &a.name, &a.url).map_err(|refused| refused.to_string())?;
        // Só o desfecho: a credencial da página vai na resposta do dono, para o app.
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        Ok(dict(json!({"status": waiting.settle(left).await})))
    }
}

/// O cofre (`vault/exec.rs`): o valor nunca entra no resultado nem no erro.
impl Tools {
    /// A sessão pela chave dela, nunca pelo pane nem pelo nome: é a chave que a dona prende à
    /// entrada temporária e à liberação.
    async fn vault_caller(&self, headers: &HeaderMap) -> Result<(String, String), String> {
        let (name, origin) = self.resolve(headers).await?;
        match (origin, header(headers, "x-hangar-key").filter(|k| !k.is_empty())) {
            (Origin::Key, Some(key)) => Ok((name, key)),
            _ => Err(VAULT_NO_KEY.into()),
        }
    }

    /// Para a tool que espera o dono: sessão sem o prazo longo cairia antes da resposta.
    async fn vault_agent(&self, name: &str) -> Result<exec::Agent, String> {
        let agent = exec::agent(&self.st.vault_service(), name).await?;
        if agent.lacks_deadline { return Err(exec::NO_DEADLINE.into()); }
        Ok(agent)
    }

    /// A origem do cartão; sem `CP_SERVER_ID` a máquina é a única e o nome não decide nada.
    fn vault_origin(&self) -> String { if self.server_id.is_empty() { "local".into() } else { self.server_id.clone() } }

    async fn request_secret(&self, headers: &HeaderMap, a: RequestSecret) -> Outcome {
        let deadline = tokio::time::Instant::now() + exec::BUDGET;
        let (name, key) = self.vault_caller(headers).await?;
        self.vault_agent(&name).await?;
        let owner = exec::Owner::of(self.st.vault_service())?;
        let req = AskReq { origin_server: self.vault_origin(), session_key: key, session: name, label: a.label, reason: a.reason,
            placeholder: a.placeholder };
        let id = owner.start_ask(req).await?;
        let status = match exec::Pending::new(owner, id).settle(deadline).await? {
            WaitStatus::Saved { entry, temporary } => return Ok(dict(json!({"status": "saved", "entry": entry, "temporary": temporary}))),
            WaitStatus::Declined => "declined",
            WaitStatus::TimedOut => "timed_out",
            _ => return Err(exec::off_contract()),
        };
        Ok(dict(json!({"status": status})))
    }

    async fn vault_list(&self, headers: &HeaderMap) -> Outcome {
        self.caller(headers).await?;
        let entries = exec::Owner::of(self.st.vault_service())?.entries().await?;
        let rows: Vec<Value> = entries.iter().map(|e| {
            let mut row = json!({"name": e.name, "policy": e.policy});
            if let Some(username) = &e.username { row["username"] = json!(username); }
            if let Some(url) = &e.url { row["url"] = json!(url); }
            row
        }).collect();
        let mut result = text(serde_json::to_string_pretty(&rows).unwrap_or_default());
        result.structured_content = Some(json!({"result": rows}));
        Ok(result)
    }

    async fn vault_exec(&self, headers: &HeaderMap, a: VaultExec) -> Outcome {
        let deadline = tokio::time::Instant::now() + exec::BUDGET;
        if !exec::env_name_ok(&a.env) {
            return Err("erro_cofre_argumento_invalido: `env` é o nome da variável (letras, números e _, sem começar por número)".into());
        }
        if a.command.trim().is_empty() { return Err("erro_cofre_argumento_invalido: `command` vazio".into()); }
        // O dono aprova o comando que vê no cartão: o que não cabe nele não roda.
        if a.command.chars().count() > TARGET_CHARS {
            return Err(format!("erro_cofre_argumento_invalido: `command` com mais de {TARGET_CHARS} caracteres; ponha o resto num script"));
        }
        let (name, key) = self.vault_caller(headers).await?;
        let agent = self.vault_agent(&name).await?;
        let cwd = agent.cwd.clone().ok_or("erro_cofre_sem_pasta: a pasta de trabalho da sessão é desconhecida")?;
        let env = agent.env.ok_or(exec::NO_ENV)?;
        let owner = exec::Owner::of(self.st.vault_service())?;
        let turn = crate::vault_host::turn(&self.st, &name).await;
        let req = UseReq { origin_server: self.vault_origin(), session_key: key, session: name, entry: a.entry, kind: UseKind::Exec,
            reason: a.reason, target: a.command.clone(), turn };
        let released = exec::secret(&owner, req, deadline).await?;
        let site = exec::proxied(&released);
        let value = released.value;
        let given = exec::Given::new(site, &value, &env).await?;
        let asked = a.timeout_s.map_or(exec::DEFAULT_TIMEOUT, |s| Duration::from_secs(s.max(1)));
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() { return Err(exec::NO_ANSWER.into()); }
        let (exit, output) = exec::run(&a.command, &cwd, env, &a.env, &value, &given, asked.min(left)).await;
        let mut reply = json!({"exit": exit, "output": output});
        if let Some(note) = given.note() { reply["note"] = json!(note); }
        Ok(dict(reply))
    }

    async fn vault_file(&self, headers: &HeaderMap, a: VaultFile) -> Outcome {
        let deadline = tokio::time::Instant::now() + exec::BUDGET;
        let (name, key) = self.vault_caller(headers).await?;
        self.vault_agent(&name).await?;
        let dir = files::base().ok_or("erro_cofre_sem_pasta_privada: o servidor não tem XDG_RUNTIME_DIR (Linux) nem LOCALAPPDATA (Windows)")?;
        let owner = exec::Owner::of(self.st.vault_service())?;
        let turn = crate::vault_host::turn(&self.st, &name).await;
        let req = UseReq { origin_server: self.vault_origin(), session_key: key.clone(), session: name.clone(), entry: a.entry,
            kind: UseKind::File, reason: a.reason, target: "arquivo".into(), turn };
        let value = exec::secret(&owner, req, deadline).await?.value;
        files::sweep_live(&self.st.vault_service()).await;
        // Tarefa própria: quem desiste da chamada não tira o prazo de um arquivo já gravado.
        let written = tokio::spawn(async move {
            let (path, value) = tokio::task::spawn_blocking(move || files::write(&dir, &key, &name, value.as_bytes()).map(|p| (p, value))).await
                .map_err(|_| "erro_cofre_arquivo: a gravação foi interrompida".to_owned())?
                .map_err(|e| format!("erro_cofre_arquivo: o arquivo não foi gravado: {e}"))?;
            files::expire_later(path.clone());
            Ok::<_, String>(files::reply(&path, &value))
        });
        let reply = written.await.map_err(|_| "erro_cofre_arquivo: a gravação foi interrompida".to_owned())??;
        Ok(dict(reply))
    }

    /// O host da página do navegador da sessão, e se ela está no app de outra máquina; só http(s) tem domínio para
    /// comparar com a entrada. A página que conta é a do app que a pessoa usa, o mesmo que recebe o valor.
    async fn fill_host(&self, home: &Path, name: &str) -> Result<(String, bool), String> {
        let remote = self.remote_browser(name, home)?;
        // A ref veio do navegador de antes da troca: digitar no novo seria às cegas.
        if let Some(notice) = self.moved_notice(name) { return Err(format!("erro_cofre_sem_navegador: {notice}")); }
        let url = if remote {
            let text = self.host_verb(name, "url", &[], None, nav::VERB_TIMEOUT).await.map_err(|e| format!("erro_cofre_sem_navegador: {}", unavailable(e)))?;
            nav::ok_value(&text).ok_or_else(|| format!("erro_cofre_sem_navegador: {text}"))?
        } else {
            nav::page_url(&self.http, home, name).await.map_err(|e| format!("erro_cofre_sem_navegador: {}", unavailable(e)))?
        };
        let host = exec::host_of(&url).filter(|_| url.starts_with("https://") || url.starts_with("http://"))
            .ok_or_else(|| format!("erro_cofre_dominio_diferente: a página ({url}) não tem domínio"))?;
        Ok((host, remote))
    }

    /// O usuário sai do resumo da entrada (o `vault_list` já o mostra); a senha, pelo pedido de uso
    /// `fill` com o domínio da página como alvo.
    async fn vault_fill(&self, headers: &HeaderMap, a: VaultFill) -> Outcome {
        let deadline = tokio::time::Instant::now() + exec::BUDGET;
        let password = match a.field.as_str() {
            "password" => true,
            "username" => false,
            _ => return Err("erro_cofre_argumento_invalido: `field` é \"username\" ou \"password\"".into()),
        };
        if !exec::ref_ok(&a.target) { return Err("erro_cofre_argumento_invalido: `ref` é a ref @eN de um snapshot".into()); }
        let (name, key) = self.vault_caller(headers).await?;
        let owner = exec::Owner::of(self.st.vault_service())?;
        let home = self.home();
        let long_enough = async { if password { self.vault_agent(&name).await.map(drop) } else { Ok(()) } };
        let ((), (host, remote), entries) = tokio::try_join!(long_enough, self.fill_host(&home, &name), owner.entries())?;
        let entry = entries.iter().find(|e| crate::vault::same_name(&e.name, &a.entry)).ok_or_else(|| exec::vault_text(VaultError::UnknownEntry))?;
        if let Some(refusal) = exec::fill_refusal(entry.url.as_deref(), &host) { return Err(refusal); }
        let turn = if password { crate::vault_host::turn(&self.st, &name).await } else { None };
        let req = password.then(|| UseReq { origin_server: self.vault_origin(), session_key: key, session: name.clone(), entry: a.entry,
            kind: UseKind::Fill, reason: a.reason, target: host.clone(), turn });
        let ready = if remote { self.st.browser_host.can_fill_secret(&name) } else { Ok(()) };
        let owner = &owner;
        let value = fill_value(ready, move || async move {
            match req {
                Some(req) => exec::secret(owner, req, deadline).await.map(|released| released.value),
                None => entry.username.clone().map(Zeroizing::new).ok_or_else(|| "erro_cofre_sem_usuario: esta senha não tem usuário cadastrado".to_owned()),
            }
        }).await?;
        let lock = self.nav_lock(&name);
        let _held = lock.lock().await;
        // A página pode ter navegado durante a aprovação: o valor só entra no domínio aprovado.
        let (now, remote) = self.fill_host(&home, &name).await?;
        if now != host { return Err(format!("erro_cofre_dominio_diferente: a página saiu de {host} para {now} durante a aprovação")); }
        let args = [a.target, a.field];
        let answer = if remote {
            // Dentro do processo: a rota `browser-cmd` recusa o valor. O app confere o domínio de novo antes de digitar.
            match self.st.browser_host.fill_secret(&name, &args, &host, value.clone()).await {
                Ok(reply) => host_fill_answer(reply),
                Err(refusal) => return Err(host_fill_refusal(refusal)),
            }
        } else {
            nav::fill_secret(&self.http, &home, &name, &args, &value).await.map(answered).map_err(|e| format!("erro_cofre_sem_navegador: {}", unavailable(e)))?
        };
        let answer = exec::mask(&answer, &value);
        if answer.starts_with("ok:") { return Ok(text("preenchido")); }
        Err(fill_failure(&answer))
    }
}

/// O valor do `vault_fill`, lido do cofre só depois de o app que vai recebê-lo aceitar o `fill-secret`: o app antigo
/// recusaria depois de a pessoa aprovar o cartão.
async fn fill_value<F>(ready: Result<(), hangar_browser_host::Refusal>, read: impl FnOnce() -> F) -> Result<Zeroizing<String>, String>
where F: std::future::Future<Output = Result<Zeroizing<String>, String>> {
    ready.map_err(host_fill_refusal)?;
    read().await
}

/// O erro do `vault_fill` para a resposta que não é `ok:`: código do cofre vindo do navegador segue como veio.
fn fill_failure(answer: &str) -> String {
    let detail = answer.strip_prefix("erro:").map_or(answer, str::trim);
    if detail.starts_with("erro_cofre_") { detail.to_owned() } else { format!("erro_cofre_preenchimento: {detail}") }
}

/// A troca de navegador depois da resposta: a primeira linha segue sendo a do verbo (o `shot` lê o caminho dela).
fn noted(text: String, notice: Option<&str>) -> String {
    match notice { Some(notice) => format!("{text}\n{notice}"), None => text }
}

fn with_notice(answer: Result<String, String>, notice: Option<&str>) -> Result<String, String> {
    answer.map(|a| noted(a, notice)).map_err(|e| noted(e, notice))
}

/// Resposta do app ao `fill-secret`. Só texto diz o que houve: outra coisa chegou depois de o quadro com o valor sair,
/// e ele pode já estar na página.
fn host_fill_answer(reply: hangar_browser_host::Reply) -> String {
    match reply {
        hangar_browser_host::Reply::Text(text) | hangar_browser_host::Reply::Error(_, text) => text,
        hangar_browser_host::Reply::Png(_) => "erro: erro_cofre_incerto: o app desktop respondeu o fill-secret com uma imagem; o valor pode ter sido digitado".into(),
    }
}

/// Recusa do canal anfitrião ao `fill-secret`. Sem resposta depois de o quadro sair, o valor pode já estar na página:
/// nunca "sem navegador".
fn host_fill_refusal(refusal: hangar_browser_host::Refusal) -> String {
    use hangar_browser_host::Refusal;
    let message = refusal.message("fill-secret");
    match refusal {
        Refusal::Gone => format!("erro_cofre_incerto: {message}"),
        Refusal::Timeout => format!("erro_cofre_incerto: {message}; o valor pode ter sido digitado"),
        _ => format!("erro_cofre_sem_navegador: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_api::chat::ChatKind;

    /// O futuro de `Tools::call` em debug passa da pilha padrão do teste.
    fn on_big_stack(body: impl std::future::Future<Output = ()> + std::marker::Send + 'static) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        std::thread::Builder::new().stack_size(256 << 20).spawn(move || rt.block_on(body)).unwrap().join().unwrap();
    }

    #[test]
    fn mcp_failure_marks_where_the_tool_stopped() { on_big_stack(failed_tool_body()) }

    async fn failed_tool_body() {
        use axum::http::{StatusCode, header::CONTENT_TYPE};
        use axum::response::IntoResponse;
        use axum::routing::{get, post};
        let refused = |status: StatusCode, code: &'static str| move || async move {
            let mut response = (status, [(CONTENT_TYPE, "application/json")], json!({"detail": {"code": code, "msg": "x"}}).to_string()).into_response();
            if code == "erro_sessao_inexistente" { response.extensions_mut().insert(crate::diag::FailureCode(code)); }
            response
        };
        let api = Router::new()
            .route("/api/sessions/{name}/group-message", post(refused(StatusCode::NOT_FOUND, "erro_sessao_inexistente")))
            .route("/api/sessions/{name}/pair", post(refused(StatusCode::CONFLICT, "erro_par_encerrado")))
            .route("/api/external-pairs/send", post(refused(StatusCode::NOT_FOUND, "erro_par_inexistente")))
            .route("/api/sessions/{name}/pair/contract", get(|| async { StatusCode::BAD_GATEWAY }));
        let home = tempfile::tempdir().unwrap();
        let st = crate::telemetry_hooks::test_state(home.path(), false);
        let spoken = st.voice.spoken_turn().clone();
        let tools = Tools::new(st, api);
        let mut voice = HeaderMap::new();
        voice.insert("x-hangar-voice", crate::voice::machines::voice_signature("s").unwrap().parse().unwrap());
        let cases = [
            ("send", json!({"alvo": "a", "texto": "oi"}), HeaderMap::new(), "caller_unknown"),
            ("send", json!({"alvo": "lab::a", "texto": "oi"}), voice.clone(), "server_id_missing"),
            ("browser", json!({"verbo": "click"}), voice.clone(), "voice_needs_session"),
            ("browser", json!({"verbo": "voar", "sessao": "x"}), voice.clone(), "unknown_verb"),
            ("browser", json!({"verbo": "click", "sessao": "x", "args": [true]}), voice.clone(), "invalid_verb_args"),
            ("browser_batch", json!({"passos": [{"verbo": "eval"}], "sessao": "x"}), voice.clone(), "invalid_verb_args"),
            ("child_answer", json!({"alvo": "filha", "interaction_id": "i", "answers": []}), voice.clone(), "voice_has_no_child"),
            ("new_session", json!({"nome": "a::b::c"}), voice.clone(), "invalid_target_name"),
            ("new_session", json!({"nome": "n", "headless": true, "provider": "pi"}), voice.clone(), "headless_provider_unsupported"),
            ("new_session", json!({"nome": "n", "bench_env": "user_no_memory"}), voice.clone(), "bench_open_owner_only"),
            ("new_session", json!({"nome": "lab::n", "bench_env": "clean"}), HeaderMap::new(), "bench_open_owner_only"),
            ("new_session", json!({"nome": "n", "resume": "abc", "bench_env": "user"}), HeaderMap::new(), "bench_open_owner_only"),
            ("group", json!({"texto": "oi", "sessao": "x"}), voice.clone(), "erro_sessao_inexistente"),
            ("pair", json!({"alvo": "y", "sessao": "x"}), voice.clone(), "erro_par_encerrado"),
            ("contract", json!({"sessao": "x"}), voice.clone(), "http_502"),
            ("html_render", json!({"title": "t", "sessao": "x"}), voice.clone(), "erro_pagina_html_ou_url"),
            ("html_render", json!({"title": "t", "html": "", "sessao": "x"}), voice.clone(), "erro_pagina_invalida"),
            ("html_render", json!({"title": "t", "path": "p.html", "sessao": "x"}), voice.clone(), "erro_pagina_invalida"),
        ];
        let unasked = [("memory_save", json!({"title": "t", "body": "b"})), ("memory_forget", json!({"id": "pessoal:notes/a", "expected_revision": 1})),
            ("scheduled_tasks", json!({"action": "create"})), ("send", json!({"alvo": "a", "texto": "oi"}))]
            .map(|(name, args)| (name, args, voice.clone(), "voice_not_asked"));
        for (asked, cases) in [(false, unasked.to_vec()), (true, cases.to_vec())] {
            spoken.store(asked, std::sync::atomic::Ordering::Release);
            for (name, args, headers, cause) in cases {
                let call = tools.call(name, args.as_object().unwrap().clone(), &headers, None, None);
                let (result, _, failure, _) = observed(Box::pin(call)).await;
                assert_eq!(result.is_error, Some(true), "{name} {args}");
                assert_eq!(failure, Some(cause), "{name} {args}");
            }
        }
    }

    #[test]
    fn only_an_owner_session_counts_a_tool() {
        let raw = json!({"sessions": {"dela": {"guest": "g1", "life": "k:1"}}});
        let guests = || Ok::<_, ()>(Some(raw.clone()));
        assert!(!counts_as_owner(guests(), "dela", Some("k:1")), "sessão de convidado não conta");
        assert!(counts_as_owner(guests(), "dela", Some("k:2")), "o mesmo nome em outra vida é do dono");
        assert!(counts_as_owner(guests(), "minha", None), "sessão do dono conta");
        assert!(counts_as_owner(Ok::<_, ()>(None), "minha", None), "sem convidados, tudo é do dono");
        assert!(!counts_as_owner(Err(()), "minha", None), "convidados ilegíveis não contam");
    }

    /// O `sessions` de um convidado com login só lista o que ele alcança, sem a pergunta nem o nome das outras.
    #[test]
    fn a_login_guest_lists_only_the_sessions_it_reaches() {
        let rows = vec![
            json!({"name": "dela", "lifecycle_id": "k:1", "question": "Qual base?", "pair_peers": ["dona", "irma"], "linked_by": "dona"}),
            json!({"name": "irma", "lifecycle_id": "k:2", "orphaned_from": "dona"}),
            json!({"name": "dona", "lifecycle_id": "k:3", "question": "segredo do dono"}),
        ];
        let visible = |name: &str, life: Option<&str>| matches!((name, life), ("dela", Some("k:1")) | ("irma", Some("k:2")));
        let seen = guest_view(rows, visible);
        assert_eq!(seen.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), ["dela", "irma"]);
        assert_eq!(seen[0]["question"], "Qual base?", "a pergunta da sessão dele aparece");
        assert_eq!((&seen[0]["pair_peers"], &seen[0]["linked_by"], &seen[1]["orphaned_from"]), (&json!(["irma"]), &Value::Null, &Value::Null));
        assert!(!seen.iter().any(|r| r.to_string().contains("segredo")), "{seen:?}");
    }

    #[test]
    fn an_account_is_found_by_any_of_its_names_and_an_ambiguous_one_is_refused() {
        let first = json!({"id": "claude:/h/.claude", "nome": "Pessoal", "nome_natural": "padrão", "apelido": "Pessoal", "ativa": true,
            "path": "/h/.claude", "login": {"email": "a@example.com"}});
        let second = json!({"id": "claude:/h/.claude-b", "nome": "b", "nome_natural": "b", "apelido": null, "ativa": false,
            "path": "/h/.claude-b", "login": {"email": "a@example.com"}});
        let rows = [&first, &second];
        for name in ["pessoal", "padrão", "default", "/h/.claude", "claude:/h/.claude"] {
            assert_eq!(find_account(&rows, name).unwrap()["id"], first["id"], "{name}");
        }
        assert_eq!(find_account(&rows, " B ").unwrap()["id"], second["id"]);
        assert!(find_account(&rows, "a@example.com").is_err(), "o e-mail serve às duas");
        let (upper, lower) = (json!({"id": "claude:/h/Work", "path": "/h/Work"}), json!({"id": "claude:/h/work", "path": "/h/work"}));
        assert_eq!(find_account(&[&upper, &lower], "/h/work").unwrap()["id"], lower["id"], "a pasta escrita decide entre as que só diferem na caixa");
        assert!(find_account(&rows, "outra").is_err());
    }

    /// Tool nova no catálogo precisa ser classificada: liberada ao convidado (`guest_tool`) ou só do dono aqui.
    #[test]
    fn every_catalog_tool_is_classified_for_the_login_guest() {
        const OWNER_ONLY: [&str; 43] = ["connect_assistant", "memory_search", "memory_read", "memory_save", "memory_forget", "theme", "browser_open", "browser", "browser_batch", "browser_goal", "browser_check", "visual_check", "request_secret",
            "vault_list", "vault_exec", "vault_file", "vault_fill", "mission", "scheduled_tasks", "notify_owner", "session_description", "session_rename", "whatsapp_chats", "whatsapp_read",
            "whatsapp_search", "whatsapp_request_media", "whatsapp_draft", "integrations_list", "integration_tools", "integration_call",
            "org_members", "org_pair_request", "webhooks", "continue_on_machine", "machines", "accounts", "account_order", "fleet_search", "session_read",
            "remote_read", "remote_list", "remote_status", "music"];
        for name in super::super::tool_names() {
            assert!(guest_tool(name) != OWNER_ONLY.contains(name), "{name}: classifique para o convidado com login");
        }
    }

    #[test]
    fn created_reports_account_name_for_antigravity_codex_and_claude() {
        let agy_default = json!({"name": "s1", "cwd": "/w", "provider": "antigravity", "headless": true, "config_dir": null, "account_source": "default"});
        let out = created(&agy_default, None, false).unwrap().structured_content.unwrap();
        assert_eq!(out["account"], json!("default"));

        let agy_extra = json!({"name": "s2", "cwd": "/w", "provider": "antigravity", "headless": true, "config_dir": "/home/u/.antigravity-sec", "account_source": "explicit"});
        let out = created(&agy_extra, None, false).unwrap().structured_content.unwrap();
        assert_eq!(out["account"], json!("sec"));

        let codex = json!({"name": "s3", "cwd": "/w", "provider": "codex", "headless": true, "config_dir": null, "codex_account": "work", "account_source": "default"});
        let out = created(&codex, None, false).unwrap().structured_content.unwrap();
        assert_eq!(out["account"], json!("work"));

        let claude = json!({"name": "s4", "cwd": "/w", "provider": "claude", "headless": true, "config_dir": "/home/u/.claude-trabalho", "account_source": "explicit"});
        let out = created(&claude, None, false).unwrap().structured_content.unwrap();
        assert_eq!(out["account"], json!("trabalho"));

        let pi = json!({"name": "s5", "cwd": "/w", "provider": "pi", "headless": false, "config_dir": "/home/u/.claude-b", "account_source": "explicit"});
        let out = created(&pi, None, false).unwrap().structured_content.unwrap();
        assert_eq!(out["account"], json!("b"));

        let kimi = json!({"name": "s6", "cwd": "/w", "provider": "kimi", "headless": false, "config_dir": null, "account_source": "default"});
        let out = created(&kimi, None, false).unwrap().structured_content.unwrap();
        assert_eq!(out["account"], json!("default"));
    }

    #[tokio::test]
    async fn a_route_body_past_the_limit_is_an_error_not_an_empty_answer() {
        let api = Router::new().route("/big", axum::routing::get(|| async { vec![b'x'; ROUTE_BODY_LIMIT + 1] }));
        let (status, value) = call_route(api, "t", None, None, Method::GET, "/big", None).await;
        assert_eq!(status, 502, "{value}");
        assert!(value["detail"].as_str().is_some_and(|d| !d.is_empty()), "{value}");
    }

    /// Trava da abertura única: todo campo da tabela de abertura existe no `new_session` (catálogo e
    /// argumentos) e chega ao corpo do `POST /api/sessions` com a chave do pedido.
    #[test]
    fn new_session_says_every_open_field() {
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "new_session").unwrap();
        let properties = tool["inputSchema"]["properties"].as_object().unwrap();
        for (body, _) in hangar_session_open_fields::SERVER_ONLY {
            assert!(!properties.contains_key(*body), "`{body}` é só do servidor e está no catálogo do new_session");
        }
        for field in hangar_session_open_fields::FIELDS {
            assert!(properties.contains_key(field.mcp), "o catálogo do new_session não tem `{}` ({})", field.mcp, field.body);
            if matches!(field.body, "name" | "cwd") { continue; }
            let parsed = [json!(true), json!("x")].into_iter().find_map(|sample| {
                let raw = json!({"nome": "s", "cwd": "/p", field.mcp: sample}).as_object().unwrap().clone();
                args::<NewSession>("new_session", raw).ok()
            });
            let a = parsed.unwrap_or_else(|| panic!("new_session não aceita `{}`", field.mcp));
            let body = a.create_body("/p".into());
            assert!(body.get(field.body).is_some_and(|v| !v.is_null()), "`{}` do new_session não chega ao corpo como `{}`: {body}", field.mcp, field.body);
        }
    }

    #[test]
    fn session_description_takes_the_text_and_an_optional_target() {
        let parse = |raw: Value| args::<SessionDescription>("session_description", raw.as_object().unwrap().clone());
        let own = parse(json!({"texto": "Tela de login"})).unwrap();
        assert_eq!((own.texto.as_str(), own.alvo), ("Tela de login", None));
        assert_eq!(parse(json!({"texto": "", "alvo": "s1"})).unwrap().alvo.as_deref(), Some("s1"));
        assert!(parse(json!({"alvo": "s1"})).is_err(), "sem texto");
        assert!(parse(json!({"texto": "x", "sessao": "s1"})).is_err(), "campo desconhecido");
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "session_description").unwrap();
        assert_eq!(tool["inputSchema"]["required"], json!(["texto"]));
    }

    #[test]
    fn session_rename_takes_the_new_name_and_an_optional_target() {
        let parse = |raw: Value| args::<SessionRename>("session_rename", raw.as_object().unwrap().clone());
        let own = parse(json!({"new_name": "login"})).unwrap();
        assert_eq!((own.new_name.as_str(), own.alvo), ("login", None));
        assert_eq!(parse(json!({"new_name": "x", "alvo": "s1"})).unwrap().alvo.as_deref(), Some("s1"));
        assert!(parse(json!({"alvo": "s1"})).is_err(), "sem nome novo");
        assert!(parse(json!({"new_name": "x", "novo": "y"})).is_err(), "campo desconhecido");
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "session_rename").unwrap();
        assert_eq!(tool["inputSchema"]["required"], json!(["new_name"]));
    }

    /// `link` é tri-estado: omitido vai ausente (o servidor liga pelo padrão), `false` e `true` vão como vieram.
    #[test]
    fn new_session_sends_the_link_as_asked() {
        let body = |extra: Value| {
            let mut raw = json!({"nome": "s", "cwd": "/p"});
            for (key, value) in extra.as_object().unwrap() { raw[key] = value.clone(); }
            args::<NewSession>("new_session", raw.as_object().unwrap().clone()).unwrap().create_body("/p".into())
        };
        assert!(body(json!({})).get("link").is_none(), "omitido fica com o padrão do servidor");
        assert_eq!(body(json!({"link": false}))["link"], json!(false));
        assert_eq!(body(json!({"link": true}))["link"], json!(true));
        assert!(body(json!({"link": null})).get("link").is_none());
        // A retomada não liga nem solta: `link` dito, `true` ou `false`, é recusado.
        let resumed = |link: Value| args::<NewSession>("new_session", json!({"nome": "s", "cwd": "", "resume": "abc", "link": link})
            .as_object().unwrap().clone()).unwrap().clone_for_resume();
        for link in [json!(true), json!(false)] {
            assert_eq!(resumed(link.clone()).unwrap_err(), "link não combina com resume", "{link}");
        }
        assert!(resumed(Value::Null).is_ok());
    }

    /// Só a ligação pedida que falhou é erro.
    #[test]
    fn only_the_asked_link_fails_the_creation() {
        let info = json!({"name": "f", "provider": "claude", "link_error": {"code": "erro_link_grupo", "detail": "erro_link_orq"}});
        assert!(created(&info, None, true).is_err_and(|e| e.contains("abriu SEM a ligação")));
        assert!(created(&info, None, false).is_ok());
        // Ligada sem o registro do retorno: o erro não diz que ficou sem a ligação.
        let unsure = json!({"name": "f", "provider": "claude",
            "link_error": {"code": "erro_link_grupo", "detail": "erro_link_registro", "uncertain": true}});
        assert!(created(&unsure, None, true).is_err_and(|e| e.contains("não se confirmou") && !e.contains("SEM a ligação")));
    }

    #[test]
    fn pair_takes_the_link_and_the_first_task_of_the_child() {
        let a = args::<Pair>("pair", json!({"alvo": "s1", "link": true, "initial_prompt": "revisa"}).as_object().unwrap().clone()).unwrap();
        assert!(a.link && a.initial_prompt == "revisa");
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "pair").unwrap();
        let properties = tool["inputSchema"]["properties"].as_object().unwrap();
        assert!(properties.contains_key("link") && properties.contains_key("initial_prompt"), "{properties:?}");
    }

    #[test]
    fn theme_maps_each_action_to_its_owner_route() {
        let call = |raw: Value| theme_request(args::<ThemeArgs>("theme", raw.as_object().unwrap().clone()).unwrap())
            .map(|(method, path, body)| (method.to_string(), path, body));
        assert_eq!(call(json!({"action": "schema"})).unwrap(), ("GET".into(), "/api/themes/schema".into(), None));
        assert_eq!(call(json!({"action": "list"})).unwrap().1, "/api/themes");
        let (method, path, body) = call(json!({"action": "install", "theme": {"id": "meu"}})).unwrap();
        assert_eq!((method.as_str(), path.as_str(), body.unwrap()), ("POST", "/api/themes", json!({"theme": {"id": "meu"}, "apply": true})),
            "instalar aplica por padrão");
        assert_eq!(call(json!({"action": "install", "path": "/tmp/t.hangar-theme", "apply": false})).unwrap().2.unwrap(),
            json!({"path": "/tmp/t.hangar-theme", "apply": false}));
        assert!(call(json!({"action": "install"})).is_err(), "sem tema nem arquivo");
        assert!(call(json!({"action": "install", "theme": {}, "path": "/x"})).is_err(), "os dois");
        assert_eq!(call(json!({"action": "apply", "id": "fiorde"})).unwrap().1, "/api/themes/fiorde/apply");
        assert_eq!(call(json!({"action": "export", "id": "meu"})).unwrap().0, "GET");
        assert_eq!(call(json!({"action": "export", "id": "meu", "path": "/tmp"})).unwrap().2, Some(json!({"path": "/tmp"})));
        assert_eq!(call(json!({"action": "remove", "id": "meu"})).unwrap().0, "DELETE");
        assert!(call(json!({"action": "apply"})).unwrap_err().contains("`id`"));
        assert!(call(json!({"action": "pintar"})).is_err());
        assert!(args::<ThemeArgs>("theme", json!({"action": "list", "tema": 1}).as_object().unwrap().clone()).is_err(), "campo desconhecido");
    }

    #[test]
    fn music_maps_each_action_to_the_owner_route() {
        let parse = |raw: Value| args::<MusicArgs>("music", raw.as_object().unwrap().clone());
        let call = |raw: Value| music_request(parse(raw).unwrap()).map(|(method, path, body)| (method.to_string(), path, body));
        assert_eq!(call(json!({"action": "state"})), Ok(("GET".into(), "/api/music/state".into(), None)));
        for action in ["play", "pause", "toggle", "next", "previous"] {
            assert_eq!(call(json!({"action": action})), Ok(("POST".into(), "/api/music/command".into(), Some(json!({"action": action})))));
        }
        assert_eq!(call(json!({"action": "pause", "player": "chromium.instance42"})).map(|c| c.2),
            Ok(Some(json!({"action": "pause", "player": "chromium.instance42"}))), "o player escolhido vai no corpo");
        assert_eq!(call(json!({"action": "seek", "position_ms": 61000})).map(|c| c.2), Ok(Some(json!({"action": "seek", "position_ms": 61000}))));
        assert!(call(json!({"action": "seek"})).unwrap_err().contains("`position_ms`"), "seek sem posição");
        assert_eq!(call(json!({"action": "volume", "percent": 40})).map(|c| c.2), Ok(Some(json!({"action": "volume", "percent": 40}))));
        assert!(call(json!({"action": "volume"})).unwrap_err().contains("`percent`"), "volume sem valor");
        assert_eq!(call(json!({"action": "volume", "percent": 140})).map(|c| c.2), Ok(Some(json!({"action": "volume", "percent": 140}))),
            "o volume acima de 100 vai ao serviço, que o recusa");
        assert!(parse(json!({"action": "stop"})).is_err(), "ação desconhecida");
        assert!(parse(json!({"action": "state", "player": 3})).is_err(), "player é o id em texto");
        assert!(parse(json!({"action": "state", "server": "lab"})).is_err(), "a música é sempre a deste PC");
    }

    #[test]
    fn music_is_an_owner_tool_of_the_catalog_with_every_action() {
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "music").expect("music no catálogo");
        let schema = &tool["inputSchema"];
        assert_eq!(schema["required"], json!(["action"]));
        let actions = json!(["state", "play", "pause", "toggle", "next", "previous", "seek", "volume"]);
        assert_eq!(schema["properties"]["action"]["enum"], actions);
        for action in actions.as_array().unwrap() {
            assert!(args::<MusicArgs>("music", json!({"action": action}).as_object().unwrap().clone()).is_ok(), "{action}");
        }
        for field in ["player", "position_ms", "percent"] {
            assert!(schema["properties"][field].is_object(), "falta {field}");
        }
        assert!(!guest_tool("music"), "o que toca no PC é só do dono");
    }

    #[test]
    fn music_refuses_a_shared_session() { on_big_stack(music_shared_body(MusicCaller::Shared)) }

    #[test]
    fn music_withholds_the_answer_when_the_session_turns_shared_during_the_call() { on_big_stack(music_shared_body(MusicCaller::SharedDuring)) }

    #[test]
    fn music_from_the_voice_skips_the_shared_guard() { on_big_stack(music_shared_body(MusicCaller::Voice)) }

    #[derive(Clone, Copy, PartialEq)]
    enum MusicCaller { Shared, SharedDuring, Voice }

    /// A sessão `s1` compartilhada antes ou durante a rota, ou a voz com um convite no nome dela, que a guarda recusaria.
    async fn music_shared_body(who: MusicCaller) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let mut st = Arc::try_unwrap(crate::telemetry_hooks::test_state(home, false)).ok().unwrap();
        st.accounts = crate::accounts::AccountService::new(crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home.to_string_lossy().into_owned()), ("USERPROFILE", home.to_string_lossy().into_owned()),
        ]));
        st.login_guests = Arc::new(crate::login_guests::Service::uninitialized(home, &st.accounts.env.claude_base));
        st.groups = None;
        st.peers = Arc::new(crate::groups::peers::PeerClient::new(crate::groups::peers::PeerBook::new(None)));
        let mut env = crate::list::bridge::ListEnv::from_env();
        env.dirs = Some(crate::list::discover_other::Dirs::resolve(&st.accounts.env, None).unwrap());
        st.share = crate::share::from_env(Some(home.join("shares.json")), env.dirs.as_ref(), "missing-test-mux".into(), None);
        st.list = Arc::new(crate::list::bridge::ListBridge::new(env, crate::list::facts::FactsClient::new()));
        let sidecar = crate::state::parked::sidecar_path("s1", home);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(sidecar, json!({"key": "k1", "name": "s1", "session_id": "c1"}).to_string()).unwrap();
        let st = Arc::new(st);
        let share = |st: &AppState, session: &str| { st.share.as_ref().unwrap().store.create(session, None, crate::share::store::Kind::Share, false).unwrap(); };
        match who {
            MusicCaller::Shared => share(&st, "s1"),
            MusicCaller::Voice => share(&st, super::super::identity::VOICE),
            MusicCaller::SharedDuring => {}
        }
        let reached = Arc::new(AtomicBool::new(false));
        let (hit, owner) = (reached.clone(), st.clone());
        let api = Router::new().route("/api/music/command", axum::routing::post(move || {
            hit.store(true, Ordering::SeqCst);
            if who == MusicCaller::SharedDuring { share(&owner, "s1"); }
            async { ([(axum::http::header::CONTENT_TYPE, "application/json")],
                json!({"active": "vlc", "players": [{"id": "vlc", "track": {"title": "faixa-do-dono"}}], "at_ms": 0}).to_string()) }
        }));
        let mut headers = HeaderMap::new();
        match who {
            MusicCaller::Voice => {
                let signature = hangar_voice::machines::voice_signature(&st.cfg.internal_secret).unwrap();
                headers.insert("x-hangar-voice", signature.parse().unwrap());
                st.voice.spoken_turn().store(true, Ordering::Release);
            }
            _ => { headers.insert("x-hangar-key", "k1".parse().unwrap()); }
        }
        let tools = Tools::new(st, api);
        let result = tools.call("music", json!({"action": "pause"}).as_object().unwrap().clone(), &headers, None, None).await;
        let text = serde_json::to_string(&result.content).unwrap();
        if who == MusicCaller::Voice {
            assert_ne!(result.is_error, Some(true), "{text}");
            assert!(text.contains("faixa-do-dono"), "a voz é o dono: {text}");
            assert!(reached.load(Ordering::SeqCst), "a voz chega ao player");
            return;
        }
        assert_eq!(result.is_error, Some(true), "{result:?}");
        assert!(text.contains("music_shared_session"), "{text}");
        assert!(!text.contains("faixa-do-dono"), "a resposta do player não volta: {text}");
        assert_eq!(reached.load(Ordering::SeqCst), who == MusicCaller::SharedDuring, "compartilhada antes da chamada não chega ao player");
    }

    #[test]
    fn continue_on_machine_takes_one_machine_and_says_it_runs_after_the_turn() {
        let parse = |raw: Value| args::<ContinueOnMachine>("continue_on_machine", raw.as_object().unwrap().clone());
        assert_eq!(parse(json!({"machine": "lab"})).unwrap().machine, "lab");
        assert!(parse(json!({})).is_err(), "sem máquina");
        assert!(parse(json!({"machine": "lab", "alvo": "s1"})).is_err(), "só a sessão que chama muda");
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "continue_on_machine").unwrap();
        assert_eq!(tool["inputSchema"]["required"], json!(["machine"]));
        assert_eq!(move_machine(" lab "), Ok("lab"));
        for bad in ["", "  ", "lab::eu"] { assert!(move_machine(bad).is_err(), "{bad:?}"); }
        let out = move_started(&json!({"id": "m1"}), "lab", "eu");
        assert_eq!((&out["id"], &out["target"]), (&json!("m1"), &json!("lab::eu")));
        let text = out["text"].as_str().unwrap();
        assert!(text.contains("quando o turno atual terminar") && text.contains("lab::eu"), "{text}");
    }

    #[test]
    fn notify_owner_sends_only_what_was_asked() {
        let body = |raw: Value| notify_owner_body(serde_json::from_value(raw).unwrap());
        assert_eq!(body(json!({"kind": "done", "reason": "Pronto", "keep_hidden": true})), json!({"kind": "done", "reason": "Pronto", "keep_hidden": true}));
        assert_eq!(body(json!({"kind": "done", "reason": "Pronto"})), json!({"kind": "done", "reason": "Pronto"}));
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "notify_owner").unwrap();
        assert!(tool["inputSchema"]["properties"]["keep_hidden"].is_object());
    }

    #[test]
    fn scheduled_tasks_maps_each_action_to_its_route() {
        let call = |raw: Value, voice: bool| scheduled_request(serde_json::from_value(raw).unwrap(), "pai", voice)
            .map(|(method, path, body)| (method.to_string(), path, body));
        assert_eq!(call(json!({"action": "list"}), false).unwrap(), ("GET".into(), "/api/scheduled-tasks?webhooks=1".into(), None));
        let (_, _, body) = call(json!({"action": "create", "task": {"name": "n", "prompt": "p", "schedule": {"kind": "interval", "minutes": 5}},
            "request_id": "r1"}), false).unwrap();
        let body = body.unwrap();
        assert_eq!((&body["target"], &body["enabled"], &body["request_id"]), (&json!({"kind": "session", "name": "pai"}), &json!(true), &json!("r1")),
            "sem destino a tarefa vem para quem chamou");
        assert_eq!(body["creator"], "pai", "o servidor herda o agente de quem chama");
        assert!(call(json!({"action": "create", "task": {"name": "n"}}), true).is_err(), "a voz não é sessão");
        assert_eq!(call(json!({"action": "update", "id": "a/b", "revision": 4, "task": {"prompt": "q"}}), false).unwrap(),
            ("PUT".into(), "/api/scheduled-tasks/a%2Fb".into(), Some(json!({"prompt": "q", "revision": 4, "creator": "pai"}))));
        assert_eq!(call(json!({"action": "disable", "id": "t", "revision": 2}), false).unwrap(),
            ("PATCH".into(), "/api/scheduled-tasks/t/enabled".into(), Some(json!({"enabled": false, "revision": 2}))));
        assert_eq!(call(json!({"action": "enable", "id": "t", "revision": 2, "task": {"confirm_paid": true}}), false).unwrap().2,
            Some(json!({"enabled": true, "revision": 2, "creator": "pai", "confirm_paid": true})), "religar uma tarefa paga também pede o sim do dono");
        assert_eq!(call(json!({"action": "delete", "id": "t", "revision": 9}), false).unwrap().1, "/api/scheduled-tasks/t?revision=9");
        assert_eq!(call(json!({"action": "run", "id": "t"}), false).unwrap().1, "/api/scheduled-tasks/t/run");
        assert_eq!(call(json!({"action": "deliveries", "id": "t"}), false).unwrap(), ("GET".into(), "/api/scheduled-tasks/t/webhook/deliveries".into(), None));
        assert_eq!(call(json!({"action": "connect_github", "id": "t", "repo": "dono/repo"}), false).unwrap(),
            ("POST".into(), "/api/scheduled-tasks/t/webhook/github".into(), Some(json!({"repo": "dono/repo"}))));
        assert_eq!(call(json!({"action": "connect_panel", "id": "t", "code": "codigo-1"}), false).unwrap(),
            ("POST".into(), "/api/scheduled-tasks/t/webhook/panel".into(), Some(json!({"code": "codigo-1"}))));
        for missing in [json!({"action": "delete", "id": "t"}), json!({"action": "run"}), json!({"action": "update", "id": "t", "revision": 1}),
            json!({"action": "connect_github", "id": "t"}), json!({"action": "connect_panel", "id": "t"}), json!({"action": "apagar"})] {
            assert!(call(missing.clone(), false).is_err(), "{missing}");
        }
    }

    #[test]
    fn accounts_with_a_model_keeps_only_who_has_it() {
        let accounts = || json!({"machine": "m", "claude": [{"name": "Casa", "path": "/h/.claude"}, {"name": "b", "path": "/h/.claude-b"}], "codex": [{"name": "default"}]});
        let found = || serde_json::from_value::<AgentModels>(json!({
            "agents": [
                {"provider": "claude", "account": "/h/.claude", "label": "Casa", "models": [{"id": "opus", "name": "Opus"}, {"id": "haiku", "name": "Haiku"}]},
                {"provider": "claude", "account": "/h/.claude-b", "label": "b", "models": [{"id": "haiku", "name": "Haiku"}]},
                {"provider": "pi", "label": "rota", "models": [{"id": "rota/opus", "name": "opus"}]}],
            "loading": [{"provider": "codex", "label": "default"}]})).unwrap();
        let mut out = accounts();
        add_models(&mut out, found(), "OPUS", None);
        assert_eq!(out["claude"].as_array().unwrap().len(), 1);
        assert_eq!((&out["claude"][0]["path"], &out["claude"][0]["models"][0]["id"]), (&json!("/h/.claude"), &json!("opus")));
        assert_eq!(out["pi"][0]["models"][0]["id"], "rota/opus");
        assert_eq!(out["models_loading"][0]["provider"], "codex");

        let mut every = accounts();
        add_models(&mut every, found(), "*", Some("claude"));
        assert_eq!(every["claude"].as_array().unwrap().len(), 2);
        assert!(every.get("pi").is_none(), "o filtro de agente também vale para quem não tem conta");
    }

    #[test]
    fn a_wrong_argument_lists_every_field_of_the_tool() {
        let raw = json!({"to": "s", "message": "oi"}).as_object().unwrap().clone();
        assert_eq!(args::<Send>("send", raw).err().as_deref(),
            Some("argumentos inválidos para send: missing field `alvo`. Campos: alvo (string), texto (string), tmux (boolean, opcional), notice (boolean, opcional)"));
    }

    fn child(linked_by: Option<&str>, peers: &[&str]) -> Sidecar {
        Sidecar { peers: peers.iter().map(|p| (*p).to_owned()).collect(), linked_by: linked_by.map(str::to_owned), ..Sidecar::default() }
    }

    #[test]
    fn only_the_linked_parent_still_in_the_group_interrupts() {
        const CODE: &str = "erro_interromper_nao_ligada";
        assert_eq!(link_refusal("pai", "filha", Some(&child(Some("pai"), &["pai", "outra"])), CODE), None);
        let refused = |s: Option<&Sidecar>| link_refusal("pai", "filha", s, CODE).is_some_and(|e| e.starts_with("erro_interromper_nao_ligada:"));
        assert!(refused(Some(&child(Some("outra"), &["pai", "outra"]))), "filha de outra sessão");
        assert!(refused(Some(&child(None, &["pai"]))), "par comum, sem vínculo");
        assert!(refused(Some(&child(Some("pai"), &["outra"]))), "pai saiu do grupo");
        assert!(refused(None), "sem arquivo de grupo");
        // As tools novas recusam com o código delas; o do `interrupt` não muda.
        assert!(link_refusal("pai", "filha", None, "erro_nao_ligada").is_some_and(|e| e.starts_with("erro_nao_ligada: 'filha'")));
    }

    /// O `child_status` lê o mesmo turno que o retorno: sem a fila do Hangar e sem as notas da CLI.
    #[test]
    fn the_status_reads_the_transcript_without_queue_or_cli_notes() {
        let ev = |kind: ChatKind, id: &str| ChatEvent { kind, id: id.into(), text: Some("x".into()), ..Default::default() };
        let mut events = vec![
            ev(ChatKind::UserMsg, "u1"), ev(ChatKind::AssistantMsg, "a1"), ev(ChatKind::AssistantMsg, "retry-ok:a1"),
            ev(ChatKind::AssistantMsg, "local-9"), ev(ChatKind::UserMsg, "queued-q1"), ev(ChatKind::UserMsg, "queued-agent:h1"),
        ];
        events.retain(transcript_only);
        let ids: Vec<&str> = events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["u1", "a1", "queued-agent:h1"]);
    }

    /// Filha que recebeu o continue sozinho: o `child_status` segue no pedido do pai, e a linha de erro de antes do
    /// continue não vira resposta enquanto a filha não termina.
    #[test]
    fn the_status_skips_the_automatic_continue_like_the_return() {
        let ev = |kind: ChatKind, id: &str, text: &str| ChatEvent { kind, id: id.into(), text: Some(text.into()), ..Default::default() };
        let again = ev(ChatKind::UserMsg, "c1", hangar_auto_continue::text::TRANSIENT);
        // Janela só com o continue não para a leitura: ela cresce até o pedido do pai.
        assert!(!link_return::user_request(&again));
        let mut events = vec![
            ev(ChatKind::UserMsg, "u1", "[de: pai] x"), ev(ChatKind::AssistantMsg, "e1", "API Error: Connection lost mid-response."), again,
        ];
        events.retain(transcript_only);
        assert!(link_return::final_answer(&events).is_none(), "o erro antes do continue não é a resposta");
        assert_eq!(link_return::reply_key(&events), "sem-resposta:u1");
        events.push(ev(ChatKind::AssistantMsg, "a1", "feito"));
        let (answer, asked) = link_return::final_answer(&events).unwrap();
        assert_eq!((answer.text.as_deref(), asked.map(|e| e.id.as_str())), (Some("feito"), Some("u1")));
        assert_eq!(link_return::reply_key(&events), "a1");
    }

    /// Só o 404 de sessão sem transcript é a filha recém-aberta; outro erro da rota segue erro.
    #[test]
    fn only_the_missing_transcript_is_a_child_not_born_yet() {
        let missing = json!({"detail": {"code": "erro_sessao_inexistente", "msg": "session or transcript not found"}});
        assert!(not_born_yet(404, &missing));
        assert!(!not_born_yet(500, &missing));
        assert!(!not_born_yet(404, &json!({"detail": "Not Found"})));
        assert!(!not_born_yet(502, &json!({"detail": "resposta da rota ilegível"})));
    }

    #[test]
    fn the_answer_is_paged_in_chars() {
        let text = format!("{}{}{}", "á".repeat(8000), "b".repeat(8000), "ç".repeat(4000));
        let first = answer_page(&text, 0, "k1");
        assert_eq!((first["text"].as_str().unwrap(), &first["next_offset"]), ("á".repeat(8000).as_str(), &json!(8000)));
        assert_eq!((&first["total_chars"], &first["answer_key"]), (&json!(20000), &json!("k1")));
        assert_eq!(answer_page(&text, 8000, "k1")["text"], "b".repeat(8000));
        let last = answer_page(&text, 16000, "k1");
        assert_eq!((last["text"].as_str().unwrap(), &last["next_offset"]), ("ç".repeat(4000).as_str(), &Value::Null));
        let past = answer_page(&text, 30000, "k1");
        assert_eq!((past["text"].as_str().unwrap(), &past["next_offset"], &past["offset"]), ("", &Value::Null, &json!(30000)));
    }

    /// O aviso de que a resposta não voltou grava a chave dela para não se repetir, mas não conta como texto devolvido.
    #[test]
    fn a_notice_in_place_of_the_answer_is_not_returned() {
        let link = |notice| link_state::LinkReturn { returned_key: Some("k1".into()), returned_notice: notice, ..Default::default() };
        assert!(returned_text(Some(&link(false)), "k1"));
        assert!(!returned_text(Some(&link(true)), "k1"));
        assert!(!returned_text(Some(&link(false)), "k2"));
        assert!(!returned_text(None, "k1"));
        assert!(notified_instead(Some(&link(true)), "k1", None));
        assert!(!notified_instead(Some(&link(false)), "k1", None), "a resposta voltou inteira");
        let unchecked = link_state::LinkReturn { returned_key: Some("sem-conferir:a9".into()), returned_notice: true, ..Default::default() };
        assert!(notified_instead(Some(&unchecked), "a9", Some("sem-conferir:a9")), "o aviso de turno não conferido é visto");
        assert!(!returned_text(Some(&unchecked), "a9"));
        assert!(!notified_instead(Some(&unchecked), "a9", Some("sem-conferir:b1")), "aviso de outro turno");
    }

    /// O erro da rota do WhatsApp chega à tool com o código na frente e a frase dela.
    #[test]
    fn a_whatsapp_route_error_keeps_its_code_and_message() {
        let off = json!({"detail": {"code": "whatsapp_off", "params": {}, "msg": "O WhatsApp está desligado. Ligue em Configurações > WhatsApp."}});
        assert_eq!(coded(409, &off), "whatsapp_off: O WhatsApp está desligado. Ligue em Configurações > WhatsApp.");
        let untrusted = json!({"detail": {"code": "whatsapp_untrusted", "params": {}, "msg": "sem assinatura"}});
        assert_eq!(coded(502, &untrusted), "whatsapp_untrusted: sem assinatura");
    }

    /// Modelos mandam `args` de um item só como texto e `passos` como texto JSON: os dois valem.
    #[test]
    fn browser_args_and_batch_steps_accept_text() {
        assert_eq!(step_args(Some(&json!("@e1"))), Ok(vec!["@e1".to_owned()]), "args em texto num passo");
        assert_eq!(step_args(Some(&json!(["a", 2]))), Ok(vec!["a".to_owned(), "2".to_owned()]));
        assert_eq!(step_args(None), Ok(Vec::new()));
        let raw = |v: Value| v.as_object().unwrap().clone();
        let browser = args::<Browser>("browser", raw(json!({"verbo": "click", "args": "@e1"}))).expect("args em texto no browser");
        assert_eq!(step_args(browser.args.as_ref()), Ok(vec!["@e1".to_owned()]));
        let batch = args::<Batch>("browser_batch", raw(json!({"passos": "[{\"verbo\": \"click\", \"args\": \"@e1\"}]"})))
            .expect("passos em texto JSON");
        assert_eq!(batch.passos.len(), 1);
        assert_eq!(step_args(batch.passos[0].get("args")), Ok(vec!["@e1".to_owned()]));
        assert!(args::<Batch>("browser_batch", raw(json!({"passos": "nada"}))).is_err(), "texto que não é lista continua recusado");
    }

    #[test]
    fn browser_goal_passes_the_risk_release_only_when_asked() {
        let catalog: Value = serde_json::from_str(include_str!("catalog.json")).unwrap();
        let tool = catalog.as_array().unwrap().iter().find(|t| t["name"] == "browser_goal").unwrap();
        assert!(tool["inputSchema"]["properties"].get("permitir_risco").is_some(), "o catálogo do browser_goal não tem permitir_risco");
        let goal = |raw: Value| args::<Goal>("browser_goal", raw.as_object().unwrap().clone()).unwrap().cli_args();
        assert!(goal(json!({"objetivo": "exclua o modelo Teste", "permitir_risco": true})).contains(&"--permitir-risco".to_owned()));
        assert!(!goal(json!({"objetivo": "exclua o modelo Teste"})).contains(&"--permitir-risco".to_owned()));
    }

    #[test]
    fn whatsapp_arguments_follow_the_catalog() {
        let read: WhatsAppRead = args("whatsapp_read", json!({"chat": "c", "before_id": "m9", "limit": 20}).as_object().unwrap().clone()).unwrap();
        assert_eq!(read.path(), "/api/whatsapp/messages?chat=c&before_id=m9&limit=20");
        let err = args::<WhatsAppRead>("whatsapp_read", json!({"since": "x"}).as_object().unwrap().clone()).err().unwrap();
        assert!(err.contains("missing field `chat`") && err.contains("chat (string)"), "{err}");
    }

    #[test]
    fn a_fill_without_an_answer_from_the_app_is_uncertain_never_a_clean_failure() {
        use hangar_browser_host::Refusal;
        assert!(host_fill_refusal(Refusal::Timeout).starts_with("erro_cofre_incerto:") && host_fill_refusal(Refusal::Timeout).contains("pode ter sido digitado"));
        assert!(host_fill_refusal(Refusal::Gone).starts_with("erro_cofre_incerto:"));
        let outdated = host_fill_refusal(Refusal::Outdated);
        assert!(outdated.starts_with("erro_cofre_sem_navegador:") && outdated.contains("atualize o app desktop"), "{outdated}");
        assert!(host_fill_refusal(Refusal::NoHost).starts_with("erro_cofre_sem_navegador:"));
        // Resposta que não é texto também chegou depois de o valor sair: incerta, nunca falha genérica.
        let png = fill_failure(&host_fill_answer(hangar_browser_host::Reply::Png(vec![1, 2, 3])));
        assert!(png.starts_with("erro_cofre_incerto:") && png.contains("pode ter sido digitado"), "{png}");
        assert_eq!(fill_failure(&host_fill_answer(hangar_browser_host::Reply::Text("erro: caiu".into()))), "erro_cofre_preenchimento: caiu");
    }

    /// A causa que o cliente do app devolve vira a marca da tool; resposta que não é recusa não marca.
    #[tokio::test]
    async fn the_app_refusal_code_marks_the_tool() {
        let refused = nav::Answer { text: "erro: a página fechou".into(), refusal: Some("page_gone") };
        let (text, _, failure, _) = observed(async { answered(refused) }).await;
        assert_eq!((text.as_str(), failure), ("erro: a página fechou", Some("page_gone")));
        let (_, _, failure, _) = observed(async { answered(nav::Answer { text: "ok: x".into(), refusal: None }) }).await;
        assert_eq!(failure, None);
        let (text, _, failure, _) = observed(async { unavailable(nav::Unavailable("sem navegador".into(), Some("browser_not_open"))) }).await;
        assert_eq!((text.as_str(), failure), ("sem navegador", Some("browser_not_open")));
    }

    #[tokio::test]
    async fn observed_records_closed_browser_verb_and_maps_unknown_or_urls_to_other() {
        let (_, _, cause, verb) = observed(async {
            note_browser_verb("click");
            fail("browser_verb_refused");
        }).await;
        assert_eq!(cause, Some("browser_verb_refused"));
        assert_eq!(verb, Some("click"));

        let (_, _, cause, verb) = observed(async {
            note_browser_verb("eval https://interno.empresa.local/?token=segredo");
            fail("browser_verb_refused");
        }).await;
        assert_eq!(cause, Some("browser_verb_refused"));
        assert_eq!(verb, Some("other"));

        let (_, _, cause, verb) = observed(async {
            fail("desktop_app_closed");
        }).await;
        assert_eq!(cause, Some("desktop_app_closed"));
        assert_eq!(verb, None);
    }

    #[tokio::test]
    async fn an_outdated_app_is_refused_before_the_vault_is_read() {
        let registry = std::sync::Arc::new(hangar_browser_host::Registry::default());
        let (mut app, _rx) = registry.attach();
        app.text(r#"{"type":"focus","session":"s"}"#);
        let count = std::cell::Cell::new(0);
        let reads = &count;
        let read = move || async move { reads.set(reads.get() + 1); Ok(Zeroizing::new("S3nh@".to_owned())) };
        let refused = fill_value(registry.can_fill_secret("s"), read).await.unwrap_err();
        assert!(refused.starts_with("erro_cofre_sem_navegador:") && refused.contains("atualize o app desktop"), "{refused}");
        assert_eq!(count.get(), 0, "nem cartão de aprovação nem leitura do cofre");
        app.text(r#"{"type":"focus","session":"s","caps":["fill_secret"]}"#);
        assert_eq!(fill_value(registry.can_fill_secret("s"), read).await.map(|v| (*v).clone()), Ok("S3nh@".to_owned()));
        assert_eq!(count.get(), 1);
    }

    #[test]
    fn the_browser_tool_cannot_send_fill_secret() {
        assert!(verb_refusal("fill-secret").is_some_and(|e| e.starts_with("erro_cofre_so_vault_fill:")));
        assert!(verb_refusal("fill").is_none());
        assert!(verb_refusal("inventado").is_some_and(|e| e.starts_with("verbo desconhecido")));
        assert_eq!(verb_refusal("upload"), None, "o arquivo vai à página pelo app, não por eval");
    }

    #[test]
    fn voice_self_and_remote_are_refused_before_the_link() {
        assert!(interrupt_caller_refusal("voz", true, "filha", "casa").is_some());
        assert!(interrupt_caller_refusal("pai", false, "pai", "casa").is_some());
        assert!(interrupt_caller_refusal("pai", false, "casa::pai", "casa").is_some(), "o próprio com o id daqui");
        // A filha de outra máquina segue para lá, que confere o vínculo (em interrupt, child_status e child_answer).
        assert_eq!(interrupt_caller_refusal("pai", false, "lab::filha", "casa"), None);
        assert_eq!(interrupt_caller_refusal("pai", false, "filha", "casa"), None);
        assert_eq!(child_caller_refusal("pai", false, "lab::filha", "casa"), None);
        assert!(child_caller_refusal("pai", false, "casa::pai", "casa").is_some(), "o próprio com o id daqui");
        assert!(child_caller_refusal("voz", true, "lab::filha", "casa").is_some());
    }

    fn new_args(v: Value) -> NewSession { serde_json::from_value(v).unwrap() }

    fn peers_with_lab(dir: &Path, base_url: &str) -> PeerClient {
        let file = dir.join("peers.json");
        std::fs::write(&file, json!({"lab": {"base_url": base_url, "token": "tok-lab"}}).to_string()).unwrap();
        PeerClient::new(crate::groups::peers::PeerBook::new(Some(file)))
    }

    #[test]
    fn server_prefix_is_split_once() {
        assert_eq!(remote_target("lab::filha").unwrap(), Some(("lab".into(), "filha".into())));
        assert_eq!(remote_target("filha").unwrap(), None);
        for bad in ["::filha", "lab::", "a::b::c"] { assert!(remote_target(bad).is_err(), "{bad}"); }
    }

    /// Lá recebe só o explícito: nada de `creator`, `inherit` ou conta daqui; a conta e a pasta são resolvidas lá.
    #[tokio::test]
    async fn remote_session_posts_to_the_peer_only_what_was_passed() {
        use axum::routing::{get, post};
        // O axum do projeto não tem a feature `json`.
        let reply = |v: Value| ([(axum::http::header::CONTENT_TYPE, "application/json")], v.to_string());
        let seen: Arc<Mutex<Option<(String, Value)>>> = Arc::default();
        let sink = seen.clone();
        let app = Router::new()
            .route("/api/claude-configs", get(move || async move { reply(json!([
                {"path": "/home/r/.claude", "label": "default", "active": true},
                {"path": "/home/r/.claude-work", "label": "trabalho", "active": false}])) }))
            .route("/api/sessions", post(move |h: HeaderMap, b: String| {
                let sink = sink.clone();
                async move {
                    let auth = h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
                    *sink.lock().unwrap() = Some((auth, serde_json::from_str(&b).unwrap()));
                    reply(json!({"name": "filha", "cwd": "/home/r", "provider": "claude", "headless": true,
                        "config_dir": "/home/r/.claude-work", "account_source": "explicit"}))
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let peers = peers_with_lab(dir.path(), &format!("http://{addr}"));
        let a = new_args(json!({"nome": "filha", "conta": "work", "model": "opus", "headless": true, "inherit": false,
            "initial_prompt": "oi"}));
        let result = remote_session(&peers, "lab", a).await.unwrap();
        let (auth, body) = seen.lock().unwrap().take().expect("POST /api/sessions lá");
        assert_eq!(auth, "Bearer tok-lab");
        assert_eq!(body, json!({"name": "filha", "cwd": "~", "model": "opus", "headless": true,
            "config_dir": "/home/r/.claude-work", "initial_prompt": "oi"}));
        let out = result.structured_content.unwrap();
        assert_eq!((out["server"].clone(), out["name"].clone(), out["config_dir"].clone()),
            (json!("lab"), json!("filha"), json!("/home/r/.claude-work")));
    }

    #[test]
    fn close_target_keeps_this_machine_id_here() {
        assert_eq!(close_target("eu", "aqui").unwrap(), (None, "eu".into()));
        assert_eq!(close_target("aqui::eu", "aqui").unwrap(), (None, "eu".into()));
        assert_eq!(close_target("lab::eu", "aqui").unwrap(), (Some("lab".into()), "eu".into()));
        assert_eq!(close_target("lab::eu", "").unwrap(), (Some("lab".into()), "eu".into()));
        assert!(close_target("a::b::c", "aqui").is_err());
    }

    /// Fecha pela rota de lá, com o token de lá; nome que lá não existe não chega ao DELETE, e a recusa de lá volta.
    #[tokio::test]
    async fn remote_close_deletes_on_the_peer_only_a_live_session() {
        use axum::http::StatusCode;
        use axum::routing::{delete, get};
        let reply = |v: Value| ([(axum::http::header::CONTENT_TYPE, "application/json")], v.to_string());
        let seen: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
        let sink = seen.clone();
        let app = Router::new()
            .route("/api/sessions", get(move || async move { reply(json!([{"name": "filha"}, {"name": "dono so"}, {"name": "travada"}, {"name": "muda"}])) }))
            .route("/api/sessions/{name}", delete(move |h: HeaderMap, uri: axum::http::Uri| {
                let sink = sink.clone();
                async move {
                    let header = |name| h.get(name).and_then(|v: &axum::http::HeaderValue| v.to_str().ok()).unwrap_or_default().to_owned();
                    sink.lock().unwrap().push((header("authorization"), header("user-agent"), uri.path().to_owned()));
                    if uri.path().ends_with("/travada") {
                        return (StatusCode::CONFLICT, [(axum::http::header::CONTENT_TYPE, "application/json")], json!({"detail": "recusada lá"}).to_string());
                    }
                    if uri.path().ends_with("/muda") {
                        return (StatusCode::OK, [(axum::http::header::CONTENT_TYPE, "application/json")], "<html>".to_owned());
                    }
                    (StatusCode::OK, [(axum::http::header::CONTENT_TYPE, "application/json")], json!({"ok": true, "warning": {"msg": "par não avisado"}}).to_string())
                }
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let peers = peers_with_lab(dir.path(), &format!("http://{addr}"));

        let out = remote_close(&peers, "lab", "filha", "aqui::eu").await.unwrap().structured_content.unwrap();
        assert_eq!((out["server"].clone(), out["ok"].clone(), out["warning"]["msg"].clone()),
            (json!("lab"), json!(true), json!("par não avisado")));
        assert_eq!(seen.lock().unwrap().pop().unwrap(),
            ("Bearer tok-lab".to_owned(), "hangar-mcp (de aqui::eu)".to_owned(), "/api/sessions/filha".to_owned()));

        remote_close(&peers, "lab", "dono so", "aqui::eu").await.unwrap();
        assert_eq!(seen.lock().unwrap().pop().unwrap().2, "/api/sessions/dono%20so");

        let err = remote_close(&peers, "lab", "sumiu", "aqui::eu").await.unwrap_err();
        assert!(err.contains("'sumiu'") && err.contains("'lab'"), "{err}");
        assert!(seen.lock().unwrap().is_empty(), "nome que lá não existe não chega ao DELETE");

        let err = remote_close(&peers, "lab", "travada", "aqui::eu").await.unwrap_err();
        assert!(err.contains("recusada lá") && !err.contains("pode ter fechado"), "{err}");

        let err = remote_close(&peers, "lab", "muda", "aqui::eu").await.unwrap_err();
        assert!(err.contains("pode ter fechado"), "resposta ilegível não diz que falhou: {err}");
    }

    #[tokio::test]
    async fn unknown_server_is_an_error_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let peers = peers_with_lab(dir.path(), "http://127.0.0.1:9");
        let err = remote_session(&peers, "vps", new_args(json!({"nome": "filha", "cwd": "/tmp"}))).await.unwrap_err();
        assert!(err.contains("'vps'") && err.contains("peers.json"), "{err}");
    }

    #[tokio::test]
    async fn inherit_is_refused_on_another_machine() {
        let peers = PeerClient::new(crate::groups::peers::PeerBook::new(None));
        let err = remote_session(&peers, "lab", new_args(json!({"nome": "filha", "cwd": "/tmp", "inherit": true}))).await.unwrap_err();
        assert!(err.contains("inherit"), "{err}");
    }

    /// A retomada desta máquina leva os avisos (troca de conta por cota) como a de outra.
    #[test]
    fn a_resume_carries_the_warnings_here_and_there() {
        let info = json!({"name": "s", "cwd": "/w", "provider": "codex", "headless": true, "avisos": ["conta Codex com 99% de uso; a sessão nasceu em b"]});
        for server in [None, Some("lab")] {
            let out = resumed(&info, server).structured_content.unwrap();
            assert_eq!(out["avisos"], info["avisos"], "{server:?}");
            assert_eq!(out.get("server").and_then(Value::as_str), server);
        }
        assert!(resumed(&json!({"name": "s", "avisos": []}), None).structured_content.unwrap().get("avisos").is_none());
    }
}

/// O mesmo dono da abertura (`session_guest`): o nome em outra vida é do dono; convidados ilegíveis não contam.
fn counts_as_owner<E>(guests: Result<Option<Value>, E>, name: &str, life: Option<&str>) -> bool {
    matches!(guests, Ok(raw) if raw.as_ref().is_none_or(|raw| crate::session_open::server::session_guest(raw, name, life).is_none()))
}

/// A lista vista por um convidado com login: só as sessões que `visible` (nome, vida) deixa, e nelas nenhum nome de
/// sessão que ele não alcança (companheiros, quem abriu a filha).
fn guest_view(rows: Vec<Value>, visible: impl Fn(&str, Option<&str>) -> bool) -> Vec<Value> {
    let seen: std::collections::HashSet<String> = rows.iter()
        .filter_map(|r| r["name"].as_str().filter(|name| visible(name, r["lifecycle_id"].as_str())).map(str::to_owned)).collect();
    rows.into_iter().filter(|r| r["name"].as_str().is_some_and(|name| seen.contains(name))).map(|mut r| {
        if let Some(peers) = r["pair_peers"].as_array_mut() { peers.retain(|p| p.as_str().is_some_and(|p| seen.contains(p))); }
        for field in ["linked_by", "orphaned_from"] {
            if r[field].as_str().is_some_and(|p| !seen.contains(p)) { r[field] = Value::Null; }
        }
        r
    }).collect()
}

/// A rota pública como o dono, fora de uma tool: a recusa do rascunho na chamada largada também passa por aqui.
/// `guest`: o pedido vai pelo porteiro do convidado, sem o token do dono.
pub(super) async fn call_route(api: Router, token: &str, guest: Option<(&Arc<AppState>, crate::login_guests::store::Guest)>,
    caller: Option<&str>, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
    call_route_marked(api, token, guest, caller, method, path, body, false).await
}

#[allow(clippy::too_many_arguments)]
async fn call_route_marked(mut api: Router, token: &str, guest: Option<(&Arc<AppState>, crate::login_guests::store::Guest)>,
    caller: Option<&str>, method: Method, path: &str, body: Option<Value>, notice: bool) -> (u16, Value) {
    let agent = caller.map_or_else(|| "hangar-mcp".to_owned(), mcp_agent);
    let mut request = Request::builder().method(method).uri(path).header("user-agent", agent);
    if let Some(session_name) = caller { request = request.header("x-hangar-session", session_name); }
    if guest.is_none() { request = request.header("authorization", format!("Bearer {token}")); }
    if body.is_some() { request = request.header("content-type", "application/json"); }
    if notice { request = request.header("x-hangar-notice", "1"); }
    let Ok(mut request) = request.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))) else {
        return (500, json!({"detail": "caminho inválido"}));
    };
    request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 0))));
    request.extensions_mut().insert(crate::telemetry_hooks::NoTelemetry);
    let admitted = match guest {
        Some((st, guest)) => crate::login_guests::gate::admit(st, guest, String::new(), request).await,
        None => Ok(request),
    };
    let response = match admitted {
        Ok(request) => { let Ok(response) = crate::telemetry_hooks::NO_TELEMETRY.scope((), api.call(request)).await; response }
        Err(refused) => refused,
    };
    let status = response.status().as_u16();
    let failure = response.extensions().get::<crate::diag::FailureCode>().map(|code| code.0);
    let browser_code = response.headers().get(crate::browser_host::BROWSER_CODE).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let raw = match axum::body::to_bytes(response.into_body(), ROUTE_BODY_LIMIT).await {
        Ok(raw) => raw,
        Err(error) => {
            fail("http_502");
            return (502, json!({"detail": format!("resposta da rota {path} ilegível ({status}): {error}")}));
        }
    };
    let mut value = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({"detail": String::from_utf8_lossy(&raw)}));
    // A `browser-cmd` responde texto: a causa da recusa do app vem no cabeçalho, e o `host_answer` a lê aqui.
    if let (Some(code), Some(map)) = (browser_code, value.as_object_mut()) { map.insert("code".into(), json!(code)); }
    let _ = FAILURE.try_with(|marked| marked.set(route_failure(status, failure, &value)));
    (status, value)
}

/// O código da recusa da rota: o do servidor (`FailureCode` ou `detail.code`) quando é dos conhecidos, senão o
/// status. Resposta boa apaga a marca de uma tentativa anterior.
fn route_failure(status: u16, failure: Option<&'static str>, value: &Value) -> Option<&'static str> {
    use hangar_telemetry::events::{Code, MCP_CAUSES};
    if (200..300).contains(&status) { return None; }
    let known = |code: &str| Some(Code::known(code, MCP_CAUSES)).filter(|code| *code != Code::OTHER);
    let code = failure.and_then(known).or_else(|| value["detail"]["code"].as_str().and_then(known))
        .unwrap_or_else(|| Code::known(&format!("http_{status}"), MCP_CAUSES));
    Some(code.as_str())
}

/// A frase do erro da outra máquina, com o tipo dele marcado na chamada.
pub(super) fn peer_failed(error: &crate::groups::peers::PeerError, server: &str) -> String {
    fail(error.code());
    error.text(server)
}

/// Erro de `linked-child-status` / `linked-child-answer`: preserva o código estruturado da máquina destino
/// (`erro_nao_ligada`, `erro_permissao_do_dono`, `child_status_cursor_expired`, `erro_interacao_desatualizada`).
pub(super) fn remote_child_error(error: &crate::groups::peers::PeerError, server: &str) -> String {
    if let crate::groups::peers::PeerError::Refused { detail, .. } = error
        && let Some(code) = detail["code"].as_str().filter(|c| !c.is_empty())
    {
        fail(hangar_telemetry::events::Code::known(code, hangar_telemetry::events::MCP_CAUSES).as_str());
        let msg = detail["msg"].as_str().filter(|m| !m.is_empty()).unwrap_or(code);
        return if msg.starts_with(code) { msg.to_owned() } else { format!("{code}: {msg}") };
    }
    if error.missing_route() {
        fail("peer_refused");
        return format!("{server} está numa versão do Hangar sem suporte remoto para filha ligada; atualize o Hangar lá");
    }
    peer_failed(error, server)
}

/// O que virou a resposta mandada a uma pergunta de outra máquina. `check`: a tool que mostra se ela chegou.
pub(super) fn remote_answer_outcome(sent: Result<Option<Value>, (crate::groups::peers::PeerError, bool)>, server: &str, check: &str) -> Outcome {
    use crate::groups::peers::PeerError;
    let unsure = |error: String| format!("{error} — a resposta pode ter chegado em '{server}'; confira com `{check}` antes de tentar de novo");
    match sent {
        Ok(answer) => Ok(dict(answer.unwrap_or_else(|| json!({})))),
        Err((PeerError::Refused { status, detail }, _)) => {
            let wrapped = json!({"detail": detail});
            if unconfirmed(status, &wrapped) { return Ok(dict(answer_unconfirmed())); }
            let sent = detail["params"]["maybe_sent"].as_bool().unwrap_or_else(|| link_return::answer_maybe_sent(status, &wrapped));
            let error = remote_child_error(&PeerError::Refused { status, detail }, server);
            Err(if sent { unsure(error) } else { error })
        }
        Err((error, true)) => Err(remote_child_error(&error, server)),
        Err((error, false)) => Err(unsure(format!("child_answer_failed: {}", peer_failed(&error, server)))),
    }
}

/// O tipo da interação aberta na sessão `alvo`, reutilizado tanto pelo MCP local quanto por `linked-child-answer`.
pub(crate) async fn interaction_kind_for(st: &AppState, alvo: &str, id: &str) -> Option<InteractionKind> {
    let runtime = st.state.runtime.get()?;
    let binding = runtime.interaction_binding(alvo).await.ok()?;
    st.interactions.expected(&binding, Some(id)).ok().map(|expected| expected.target.kind)
}

/// Calcula o estado e a resposta final paginada de uma filha local (reutilizado pelo MCP `child_status`
/// e pela rota `POST /api/sessions/{name}/linked-child-status` para pais de outra máquina).
pub(crate) async fn local_child_status<F, Fut>(
    st: &Arc<AppState>,
    alvo: &str,
    offset: usize,
    answer_key: Option<&str>,
    fallback_events: F,
) -> Result<Value, String>
where
    F: FnOnce(bool) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<ChatEvent>, String>>,
{
    let produced = st.list.snapshot().await.map_err(|_| "child_status_list_failed: a lista de sessões não respondeu")?;
    let row = produced.rows.iter().find(|r| r.name == alvo);
    // A mesma leitura do retorno (cauda e varredura): `returned` e `notified` batem com a chave gravada por ele.
    let local = row.and_then(|r| {
        Some((
            crate::transcript::Provider::parse(&r.provider).filter(|p| crate::transcript::history::scans(*p))?,
            PathBuf::from(r.jsonl.as_deref().filter(|j| !j.is_empty())?),
            r.last_reply_at,
        ))
    });
    let read = match local {
        Some((provider, jsonl, reply_at)) => {
            let child = alvo.to_owned();
            link_state::blocking(move || link_return::child_turn(&child, provider, &jsonl, reply_at))
                .await
                .map_err(|e| format!("child_status_history_failed: histórico de '{alvo}' ilegível ({:?})", e.kind()))?
        }
        None => None,
    };
    let (events, checked) = match read {
        Some((mut events, checked)) => {
            events.retain(transcript_only);
            (events, checked)
        }
        None => (fallback_events(row.is_some()).await?, true),
    };
    let dir = st.hangar_dir.clone();
    let links = link_state::blocking(move || link_state::read(&dir))
        .await
        .map_err(|e| format!("child_status_returns_unreadable: link-returns.json ilegível ({:?})", e.kind()))?;
    // A mesma escolha do retorno: a resposta que ele devolveu é a que se lê aqui.
    let mut answered = link_return::answered(links.get(alvo), &events);
    // A página seguinte da que voltou de baixo de um turno interno: a última fala já é outra.
    if let Some(asked) = answer_key.filter(|k| !k.is_empty() && *k != link_return::reply_key(answered))
        && crate::coordination_beta::enabled(st)
        && let Some(before) = link_return::covered(links.get(alvo), answered).filter(|before| link_return::reply_key(before) == asked)
    {
        answered = before;
    }
    let busy = row.is_some_and(|r| matches!(r.state.as_str(), "working" | "awaiting_input"));
    let answer = if busy {
        None
    } else {
        link_return::final_answer(answered).map(|(e, _)| e.text.clone().unwrap_or_default())
    };
    let key = link_return::reply_key(answered);
    if let Some(asked) = answer_key.filter(|k| !k.is_empty())
        && (answer.is_none() || asked != key)
    {
        return Err(format!("child_status_cursor_expired: a resposta de '{alvo}' mudou desde a página lida; recomece sem offset"));
    }
    let returned = returned_text(links.get(alvo), &key);
    let unchecked = (!checked).then(|| link_return::unchecked_key(&events));
    let notified = notified_instead(links.get(alvo), &key, unchecked.as_deref());
    Ok(json!({
        "state": row.map(|r| r.state.clone()),
        "question": row.and_then(|r| r.question.clone()),
        "options": row.and_then(|r| r.options.clone()),
        "interaction_id": row.and_then(|r| link_return::open_interaction(r).or_else(|| r.interaction_id.clone())),
        "last_reply_at": row.and_then(|r| r.last_reply_at),
        "returned": returned,
        "notified": notified,
        "answer": answer.map(|text| answer_page(&text, offset, &key)),
    }))
}

/// Laço comum de seleção de janela de histórico para `child_status` (local e remoto).
async fn collect_child_events<F, Fut>(alvo: &str, listed: bool, mut fetch: F) -> Result<Vec<ChatEvent>, String>
where
    F: FnMut(usize) -> Fut,
    Fut: std::future::Future<Output = Result<(u16, Value), String>>,
{
    let mut events = Vec::new();
    for limit in CHILD_WINDOWS {
        let (status, value) = fetch(limit).await?;
        if listed && not_born_yet(status, &value) {
            return Ok(Vec::new());
        }
        if !(200..300).contains(&status) {
            return Err(format!("child_status_history_failed: {}", coded(status, &value)));
        }
        events = serde_json::from_value::<Vec<ChatEvent>>(value)
            .map_err(|e| format!("child_status_history_failed: histórico de '{alvo}' ilegível ({e})"))?;
        let exhausted = events.len() < limit;
        events.retain(transcript_only);
        if exhausted || events.iter().any(link_return::user_request) {
            break;
        }
    }
    Ok(events)
}

/// Fallback de leitura do histórico direto pelo handler `routes::history` (para `linked-child-status` fora do MCP).
pub(crate) async fn direct_child_events(st: &Arc<AppState>, alvo: &str, listed: bool, peer: SocketAddr) -> Result<Vec<ChatEvent>, String> {
    collect_child_events(alvo, listed, |limit| async move {
        let path = format!("/api/sessions/{}/history?limit={limit}&no_reopen=1", segment(alvo));
        let Ok(req) = Request::builder()
            .method(Method::GET)
            .uri(&path)
            .header("authorization", format!("Bearer {}", st.cfg.auth_token))
            .header("user-agent", "hangar-linked-child-status")
            .body(Body::empty())
        else {
            return Err("child_status_history_failed: caminho de histórico inválido".into());
        };
        let response = crate::routes::history(
            axum::extract::State(st.clone()),
            ConnectInfo(peer),
            Ok(axum::extract::Path(alvo.to_owned())),
            req,
        )
        .await;
        let status = response.status().as_u16();
        let raw = axum::body::to_bytes(response.into_body(), ROUTE_BODY_LIMIT)
            .await
            .map_err(|e| format!("child_status_history_failed: resposta ilegível ({e})"))?;
        let value = serde_json::from_slice::<Value>(&raw)
            .unwrap_or_else(|_| json!({"detail": String::from_utf8_lossy(&raw)}));
        Ok((status, value))
    })
    .await
}

/// O código na frente, quando a rota deu um: o agente decide por ele (`erro_contrato_mudou`, `mission_gate_pending`).
pub(super) fn coded(status: u16, value: &Value) -> String {
    match value["detail"]["code"].as_str() {
        Some(code) => format!("{code}: {}", detail(status, value)),
        None => detail(status, value),
    }
}
