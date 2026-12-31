//! Outras máquinas do mesmo dono: leitura do livro e transporte autenticado.
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::time::Instant;
use zeroize::Zeroizing;

use hangar_transcript::py::py_str;

mod tunnel;

pub use tunnel::SshLogin;

/// Cada leitura do `call`: quem espera mais que isso por uma resposta recebe o erro do transporte, e o
/// `call_unsent` diz se a conexão chegou a abrir.
pub const READ_TIMEOUT: Duration = Duration::from_secs(8);
/// Menor que `READ_TIMEOUT`: o reqwest conta a leitura desde o começo do pedido, e com prazos iguais o endereço que não responde
/// parece pedido já entregue, e o outro caminho não é tentado.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(16);
/// Quanto o caminho que atendeu no lugar do preferido fica à frente antes de o preferido ser tentado de novo.
const CONNECT_RETRY: Duration = Duration::from_secs(300);
/// Pedido largado antes disto não diz nada sobre o caminho.
const CUT_AFTER: Duration = Duration::from_secs(1);
/// Leitura e prazo total do pedido à dona que espera outras máquinas antes de responder (`op: join`
/// espera até `federation::JOIN_WAIT`, `op: message` até `fed_notice::DELIVER_WAIT`): maior que as
/// duas, senão quem pede desiste antes do resultado e relata o contrário do que a dona fez.
pub const OWNER_WAIT_TIMEOUT: Duration = Duration::from_secs(20);
/// Leitura e prazo total da escrita do `relay`: acima do que a sessão de lá espera na porta mais a confirmação na tela, senão
/// a recusa exata vira incerta; com o prazo de conexão do outro caminho, ainda cabe nos 60 s que a página espera.
pub const RELAY_WRITE_TIMEOUT: Duration = Duration::from_secs(50);
/// Leitura e prazo total da consulta longa do cofre (`/api/vault/requests/{id}/wait`): acima do que
/// a dona segura (`vault::wire::WAIT_HOLD`), senão quem espera desiste antes do `pending`.
pub const LONG_POLL_TIMEOUT: Duration = Duration::from_secs(30);
/// Leitura e prazo total de quem espera a outra máquina abrir uma sessão: preparar conta, buscar no
/// remoto e criar a worktree passa dos 30 s, e a criação não manda nada antes de terminar.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(150);
/// Leitura e prazo total de quem espera a outra máquina clonar um repositório: acima dos 10 min que ela
/// dá ao `git clone`, senão quem pede desiste com o clone ainda correndo lá.
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(660);
/// Cada leitura do `open`: cobre a miniatura que o outro PC ainda vai gerar e a pausa de uma rede lenta.
const STREAM_READ_TIMEOUT: Duration = Duration::from_secs(20);
/// Corpo com senha sem `Content-Length`: cobre a maior senha do cofre (16 KiB) com todo byte
/// escapado no JSON, para o vetor não crescer.
const SECRET_RESERVE: usize = 128 * 1024;
pub const MAX_BODY: usize = 1 << 20;
/// Texto do erro de sucesso acima de `MAX_BODY`; quem lê pode pedir menos.
pub const TOO_LARGE: &str = "resposta maior que 1 MiB";
const UNREADABLE: &str = "respondeu corpo ilegível";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerCfg { pub base_url: String, pub token: String, pub connect: Option<ConnectRoute> }

/// O Connect como caminho a mais, com a credencial de aparelho que a outra máquina emitiu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectRoute { pub url: String, pub token: String }

/// Por onde a última chamada a uma máquina foi atendida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route { Saved, Connect }

impl Route {
    pub fn name(self) -> &'static str {
        match self { Route::Saved => "saved", Route::Connect => "connect" }
    }
}

type Version = (i128, u64);

/// `peers.json` lido uma vez por versão do arquivo (mtime, tamanho).
pub struct PeerBook { path: Option<PathBuf>, cache: Mutex<Option<(Version, Arc<Map<String, Value>>)>> }

impl PeerBook {
    /// Sem caminho, nenhuma máquina conhecida.
    pub fn new(path: Option<PathBuf>) -> Self { Self { path, cache: Mutex::default() } }

    /// `peer_cfg`: só entrada com `base_url` e `token` (a que só tem `app` é máquina da lista do app,
    /// não peer). `enabled: false` só tira da varredura; continua endereçável.
    pub fn get(&self, server: &str) -> Option<PeerCfg> { cfg(self.load().get(server)?) }

    /// Todos os tokens do `peers.json`, para tirá-los do que volta ao modelo.
    pub fn tokens(&self) -> Vec<String> {
        self.load().values().flat_map(|v| [v["token"].as_str(), v["connect_token"].as_str()]).flatten()
            .filter(|t| !t.is_empty()).map(str::to_owned).collect()
    }

    /// Peers da varredura: com endereço e token, sem `enabled: false`.
    pub fn enabled_ids(&self) -> Vec<String> {
        let all = self.load();
        let mut ids: Vec<String> = all.iter()
            .filter(|(_, v)| v["enabled"] != Value::Bool(false)
                && v["base_url"].as_str().is_some_and(|s| !s.is_empty())
                && v["token"].as_str().is_some_and(|s| !s.is_empty()))
            .map(|(k, _)| k.clone())
            .collect();
        ids.sort();
        ids
    }

    fn load(&self) -> Arc<Map<String, Value>> {
        let Some(path) = &self.path else { return Arc::default() };
        let Some(version) = version(path) else { return Arc::default() };
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((v, map)) = &*cache && *v == version { return map.clone(); }
        let map = match std::fs::read(path).ok().map(|raw| serde_json::from_slice::<Value>(&raw)) {
            Some(Ok(Value::Object(map))) => Arc::new(map),
            // Arquivo que existe e não lê é erro de configuração, não "sem máquinas": vai ao log.
            _ => {
                if hangar_core::warn_limit::allow(None, "groups_peers_unreadable") {
                    tracing::warn!(code = "groups_peers_unreadable", "groups: peers.json ilegível ou torto, nenhuma máquina conhecida");
                }
                Arc::default()
            }
        };
        *cache = Some((version, map.clone()));
        map
    }
}

fn cfg(value: &Value) -> Option<PeerCfg> {
    let entry = value.as_object()?;
    let field = |k: &str| entry.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    let connect = match (field("connect_url"), field("connect_token")) {
        (Some(url), Some(token)) =>
            Some(ConnectRoute { url: url.trim_end_matches('/').to_owned(), token: token.to_owned() }),
        _ => None,
    };
    Some(PeerCfg { base_url: field("base_url")?.trim_end_matches('/').to_owned(), token: field("token")?.to_owned(), connect })
}

fn version(path: &std::path::Path) -> Option<Version> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i128).unwrap_or(0);
    Some((mtime, meta.len()))
}

#[derive(Debug)]
pub enum PeerError {
    /// A máquina não está no `peers.json` (ou sem `base_url`/`token`): recusa limpa.
    Unknown,
    /// Respondeu fora de 2xx: não gravou nada.
    Refused { status: u16, detail: Value },
    /// Rede, prazo ou corpo ilegível: o outro lado pode ter gravado. O texto já vem completo.
    Transport(String),
    /// A máquina não tem grupo entre máquinas (rota `/api/groups/*` inexistente ou sem `protocol`).
    OldVersion,
    /// Quem atendeu pela chave `key` do `peers.json` se diz `reported` (vazio = não disse).
    IdentityMismatch { key: String, reported: String },
}

impl PeerError {
    pub fn is_transport(&self) -> bool { matches!(self, PeerError::Transport(_)) }
    /// A máquina respondeu, mas com corpo que não serve (grande demais ou que não é JSON): não é falha de rede.
    pub fn is_unreadable_answer(&self) -> bool {
        matches!(self, PeerError::Transport(text) if text == TOO_LARGE || text.contains(UNREADABLE))
    }

    /// O tipo da falha num código fechado, para a telemetria.
    pub fn code(&self) -> &'static str {
        match self {
            PeerError::Unknown => "peer_unknown",
            PeerError::Refused { .. } => "peer_refused",
            PeerError::Transport(_) => "peer_transport",
            PeerError::OldVersion => "peer_old_version",
            PeerError::IdentityMismatch { .. } => "peer_identity_mismatch",
        }
    }
    /// 404 sem `code`: a rota não existe lá (versão antiga); 404 com código é recusa comum.
    pub fn missing_route(&self) -> bool { matches!(self, PeerError::Refused { status: 404, detail } if detail.get("code").is_none()) }

    /// `str(PeerError)` do Python para a máquina `server`.
    pub fn text(&self, server: &str) -> String {
        match self {
            PeerError::Unknown => format!("servidor '{server}' não está em peers.json (ou sem base_url/token)"),
            PeerError::Refused { status, detail } => format!("{server} respondeu HTTP {status}: {}", py_str(detail)),
            PeerError::Transport(text) => text.clone(),
            PeerError::OldVersion => format!("{server} está numa versão do Hangar sem grupo entre máquinas"),
            PeerError::IdentityMismatch { key, reported } =>
                format!("a máquina '{key}' do peers.json responde como '{reported}': confira o CP_SERVER_ID dela"),
        }
    }
}

/// Contexto da chamada, separado da credencial e do conteúdo enviado.
#[derive(Clone)]
struct DiagnosticContext { directory: PathBuf, request: String }
struct Operation {
    context: DiagnosticContext,
    id: String,
    started: std::time::Instant,
    /// Mutex: a operação vai por referência compartilhada a cada tentativa de caminho.
    cause: Mutex<Option<&'static str>>,
}
impl Operation {
    fn new(context: &DiagnosticContext) -> Self {
        let value=Self {context:context.clone(),id:hangar_core::ids::random_hex(8),started:std::time::Instant::now(),cause:Mutex::new(None)};
        value.emit(serde_json::json!({"evento":"peer.chamar.inicio","nivel":"ok"}));
        value
    }
    fn emit(&self, mut event: Value) {
        event["req"]=Value::String(self.context.request.clone());
        event["operacao"]=Value::String(self.id.clone());
        hangar_core::diag::record_blocking(Some(&self.context.directory), &[event], "chamada de peer");
    }
    fn result(&self, method: &reqwest::Method, status: Option<u16>, failure: Option<(&'static str,&'static str)>) {
        let method=match method.as_str(){"GET"|"POST"|"PUT"|"PATCH"|"DELETE"=>method.as_str(),_=>"outro"};
        let mut event=serde_json::json!({"evento":if failure.is_some(){"peer.falhou"}else{"peer.respondeu"},"nivel":if failure.is_some(){"erro"}else{"ok"},"etapa":method,"ms":self.started.elapsed().as_millis() as u64});
        if let Some(status)=status {event["codigo"]=Value::String(status.to_string());}
        if let Some((detail,kind))=failure {event["detalhe"]=Value::String(detail.into());event["erro_tipo"]=Value::String(kind.into());*self.cause.lock().unwrap_or_else(|e| e.into_inner())=Some(kind);}
        self.emit(event);
    }
    fn finish(&self, failed: bool) {
        let mut event=serde_json::json!({"evento":"peer.chamar.fim","nivel":if failed{"erro"}else{"ok"},"codigo":if failed{"excecao"}else{"retornou"},"ms":self.started.elapsed().as_millis() as u64});
        if failed {event["erro_tipo"]=Value::String("PeerError".into());if let Some(cause)=*self.cause.lock().unwrap_or_else(|e| e.into_inner()) {event["causa_tipo"]=Value::String(cause.into());}}
        self.emit(event);
    }
}
fn transport_kind(error:&reqwest::Error)->&'static str {
    if error.is_timeout(){return "TimeoutError";}
    let mut cause:Option<&dyn std::error::Error>=Some(error);
    while let Some(error)=cause {if let Some(io)=error.downcast_ref::<std::io::Error>() {if io.kind()==std::io::ErrorKind::ConnectionRefused{return "ConnectionRefusedError";}}cause=error.source();}
    "OSError"
}

/// Quanto um pedido espera a resposta: o comum, a dona que espera outras máquinas, a abertura de sessão.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait { Read, Owner, Relay, Open, Clone }

#[derive(Clone)]
pub struct PeerClient {
    diagnostics: Option<DiagnosticContext>,
    book: Arc<PeerBook>,
    /// Quem leva a senha do dono no corpo (o anúncio) ou pede o que só a senha faz fica sem o Connect.
    connect_route: bool,
    secret_timeouts: Option<(Duration, Duration)>,
    message_source: Option<&'static str>,
    child_return: Option<bool>,
    notice: bool,
    connections: Arc<Connections>,
    /// `with_ssh`: o SSH deste envio.
    ssh: Option<Arc<tunnel::SshRoute>>,
}

/// Mudar a origem de um pedido preserva a rota aprendida e as conexões abertas.
#[derive(Default)]
struct Connections {
    /// O caminho que vem à frente, por máquina, e desde quando.
    routes: Mutex<HashMap<String, (Route, Instant)>>,
    /// O caminho a tentar primeiro depois de um pedido largado no meio; ainda não atendeu nada, e `route` não o mostra.
    untried: Mutex<HashMap<String, (Route, Instant)>>,
    /// Desde quando o salvo não conecta: o pedido com senha não paga o prazo dele de novo.
    saved_down: Mutex<HashMap<String, Instant>>,
    http: OnceLock<reqwest::Client>,
    /// Pedidos que mudam algo lá (`writes`, e `waiting`, que só leva POST): sem redirect. Uma conexão que falha
    /// depois do 3xx parece não enviada, e o Connect repetiria o que lá já foi feito.
    writes: OnceLock<reqwest::Client>,
    waiting: OnceLock<reqwest::Client>,
    /// A escrita do `relay`: sem redirect, com `RELAY_WRITE_TIMEOUT`.
    relaying: OnceLock<reqwest::Client>,
    /// `call_opening`: sem redirect, com `OPEN_TIMEOUT`.
    opening: OnceLock<reqwest::Client>,
    /// `call_cloning`: sem redirect, com `CLONE_TIMEOUT`.
    cloning: OnceLock<reqwest::Client>,
    /// `send_secret` (curto e longo): sem redirect.
    secret: OnceLock<reqwest::Client>,
    /// `open`: sem redirect e sem prazo total.
    reading: OnceLock<reqwest::Client>,
    long: OnceLock<reqwest::Client>,
    ssh: Mutex<HashMap<String, tunnel::Slot>>,
}

/// Quem chama com prazo menor que o de conexão larga o pedido antes de o caminho seguinte ser tentado: a chamada de depois começa por ele.
struct Cut<'a> { client: &'a PeerClient, server: &'a str, next: Option<Route>, since: Instant }

impl Drop for Cut<'_> {
    fn drop(&mut self) {
        let Some(route) = self.next.filter(|_| self.since.elapsed() >= CUT_AFTER) else { return };
        self.client.connections.untried.lock().unwrap_or_else(|e| e.into_inner()).insert(self.server.to_owned(), (route, Instant::now()));
    }
}

impl PeerClient {
    pub fn new(book: PeerBook) -> Self {
        Self { diagnostics: None, book: Arc::new(book), connect_route: false, secret_timeouts: None,
            message_source: None, child_return: None, notice: false, connections: Arc::default(), ssh: None }
    }

    pub fn with_secret_timeouts(mut self, short: Duration, long: Duration) -> Self {
        self.secret_timeouts = Some((short, long));
        self
    }

    pub fn with_connect_route(mut self) -> Self { self.connect_route = true; self }

    /// Marca as escritas de mensagem desta cópia. `excluded` só bloqueia a coleta no destino.
    pub fn with_message_source(&self, source: &'static str) -> Self {
        let source = match source {
            "agent" | "hangar" | "person" | "unknown" => source,
            _ => "excluded",
        };
        Self { message_source: Some(source), ..self.clone() }
    }

    /// Sinaliza ao servidor remoto que esta entrega é um retorno automático de filha ligada,
    /// permitindo preservar a origem mesmo quando o Beta está desligado na máquina da filha.
    /// `automatic`: retorno automático da filha, e não recado que ela mandou.
    pub fn with_child_return(&self, automatic: bool) -> Self {
        Self { child_return: Some(automatic), ..self.clone() }
    }

    /// `notice`: a mensagem é só aviso e não acorda a sessão de lá.
    pub fn with_notice(&self, notice: bool) -> Self { Self { notice, ..self.clone() } }

    /// `None`: nenhuma chamada boa desde a subida ou desde que a conexão falhou.
    pub fn route(&self, server: &str) -> Option<Route> { self.connections.routes.lock().unwrap_or_else(|e| e.into_inner()).get(server).map(|(route, _)| *route) }

    /// Um pedido largado no meio deixou outro caminho por tentar: repetir já começa por ele.
    pub fn has_untried_path(&self, server: &str) -> bool { self.connections.untried.lock().unwrap_or_else(|e| e.into_inner()).contains_key(server) }

    fn remember(&self, server: &str, route: Option<Route>) {
        // Entrou no lugar do preferido, que acabou de falhar: o prazo dele recomeça.
        let stood_in = self.connections.untried.lock().unwrap_or_else(|e| e.into_inner()).remove(server).is_some();
        let mut routes = self.connections.routes.lock().unwrap_or_else(|e| e.into_inner());
        match route {
            Some(route) if !stood_in && routes.get(server).is_some_and(|(known, _)| *known == route) => {}
            Some(route) => { routes.insert(server.to_owned(), (route, Instant::now())); }
            None => { routes.remove(server); }
        }
    }

    /// Rede local, Connect, salvo de fora; o que atendeu no lugar do preferido segue à frente por `CONNECT_RETRY`, para
    /// não pagar o prazo do que falhou a cada chamada. Senha só vai pelo Connect quando o salvo não conecta, e pelo mesmo prazo depois disso.
    fn attempts<'a>(&self, server: &str, cfg: &'a PeerCfg, secret: bool) -> Vec<(Route, &'a str, &'a str)> {
        let saved = (Route::Saved, cfg.base_url.as_str(), cfg.token.as_str());
        let Some(connect) = cfg.connect.as_ref().filter(|_| self.connect_route) else { return vec![saved] };
        let connect = (Route::Connect, connect.url.as_str(), connect.token.as_str());
        let untried = self.connections.untried.lock().unwrap_or_else(|e| e.into_inner()).get(server).copied();
        let last = untried.or_else(|| self.connections.routes.lock().unwrap_or_else(|e| e.into_inner()).get(server).copied());
        let connect_first = if secret {
            self.connections.saved_down.lock().unwrap_or_else(|e| e.into_inner()).get(server).is_some_and(|since| since.elapsed() < CONNECT_RETRY)
        } else {
            match last {
                Some((route, since)) if since.elapsed() < CONNECT_RETRY => route == Route::Connect,
                _ => crate::classify(&cfg.base_url) != Some(hangar_telemetry::events::PeerKind::Lan),
            }
        };
        if connect_first { vec![connect, saved] } else { vec![saved, connect] }
    }

    /// Uma tentativa por caminho, em ordem, até um decidir; sem decisão, volta o erro do último. O `bool` do
    /// erro: nada chegou ao Hangar de lá.
    async fn over_routes<'a, T, Fut>(&self, server: &str, cfg: &'a PeerCfg, secret: bool, mut once: impl FnMut(usize, Route, &'a str, &'a str) -> Fut)
        -> Result<T, (PeerError, bool)>
    where Fut: Future<Output = Result<T, Failed>> {
        let attempts = self.attempts(server, cfg, secret);
        let last = attempts.len() - 1;
        let mut failure = (PeerError::Unknown, true);
        for (at, &(route, base, token)) in attempts.iter().enumerate() {
            let next = attempts.get(at + 1).filter(|_| !secret).map(|(route, ..)| *route);
            let mut cut = Cut { client: self, server, next, since: Instant::now() };
            let outcome = once(at, route, base, token).await;
            cut.next = None;
            match self.after(server, route, token, at == last, secret, outcome).await {
                ControlFlow::Break(result) => return result.map_err(|e| (e, false)),
                ControlFlow::Continue(error) => failure = error,
            }
        }
        Err(failure)
    }

    /// `Continue`: tentar o próximo caminho. Só quando o pedido não chegou ao Hangar de lá (falha de conexão, ou o
    /// proxy do Connect sem alcançá-lo) ou o Connect recusou a credencial; prazo de leitura ou outra resposta
    /// faria recado e cofre chegarem em dobro.
    async fn after<T>(&self, server: &str, route: Route, token: &str, last: bool, secret: bool, outcome: Result<T, Failed>) -> ControlFlow<Result<T, PeerError>, (PeerError, bool)> {
        let outcome = match outcome {
            Err(failed @ Failed { bare_502: true, .. }) if route == Route::Connect => Err(Failed { unsent: true, ..failed }),
            other => other,
        };
        if route == Route::Saved {
            let mut down = self.connections.saved_down.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(outcome, Err(Failed { unsent: true, .. })) { down.insert(server.to_owned(), Instant::now()); } else { down.remove(server); }
        }
        match outcome {
            Ok(value) => {
                // O cofre começa sempre pelo salvo: o sucesso dele não diz que o Connect falhou.
                if !(secret && route == Route::Saved) {
                    // O outro caminho acabou de falhar: o prazo dele recomeça.
                    if last { self.remember(server, None); }
                    self.remember(server, Some(route));
                }
                ControlFlow::Break(Ok(value))
            }
            Err(Failed { unsent: true, error, .. }) => {
                // Só a falha de conexão tira o Connect da frente.
                if route == Route::Connect || last { self.remember(server, None); }
                ControlFlow::Continue((error, true))
            }
            Err(Failed { error: PeerError::Refused { status: 401, detail }, .. }) if route == Route::Connect => {
                // Suspensa lá até a conta confirmar: o caminho volta a valer sozinho.
                if detail["params"]["suspended"] == true { self.remember(server, None); } else { self.refuse_connect(server, token).await; }
                let error = PeerError::Refused { status: 401, detail };
                ControlFlow::Continue((error, true))
            }
            // Conectou e caiu ou passou do prazo: o pedido não se repete, mas o próximo começa pelo salvo.
            Err(Failed { lost: true, error, .. }) if route == Route::Connect && !last => {
                self.connections.saved_down.lock().unwrap_or_else(|e| e.into_inner()).remove(server);
                self.remember(server, None);
                self.remember(server, Some(Route::Saved));
                ControlFlow::Break(Err(error))
            }
            // Resposta HTTP (o 5xx do proxy incluído) prova que o caminho conecta: ele segue à frente, e a
            // próxima chamada não paga de novo o prazo de conexão do endereço salvo.
            Err(Failed { error, .. }) => ControlFlow::Break(Err(error)),
        }
    }

    /// O dono de lá tirou o aparelho: a marca impede que o caminho volte sozinho. Só a credencial que levou o
    /// 401 sai: um caminho gravado depois desta tentativa fica.
    async fn refuse_connect(&self, server: &str, token: &str) {
        self.remember(server, None);
        let Some(path) = self.book.path.clone() else { return };
        let (id, token) = (server.to_owned(), Zeroizing::new(token.to_owned()));
        let cleared = tokio::task::spawn_blocking(move || crate::Store::new(path).refuse_connect_route(&id, &token)).await;
        let outcome = match &cleared {
            Ok(Ok(true)) => "caminho tirado".to_owned(),
            Ok(Ok(false)) => "o caminho já era outro e ficou".to_owned(),
            Ok(Err(e)) => format!("o caminho não foi tirado: {}", e.msg),
            Err(_) => "a remoção do caminho foi interrompida".to_owned(),
        };
        tracing::warn!(code = "connect.peer_route_refused", peer = server, "o Connect de '{server}' recusou a credencial de aparelho: {outcome}");
    }

    pub fn with_diagnostics(mut self, directory: PathBuf, request: String) -> Self { self.diagnostics=Some(DiagnosticContext{directory,request});self }

    pub fn enabled_ids(&self) -> Vec<String> { self.book.enabled_ids() }

    /// Todo nome do `peers.json`, com ou sem endereço: apelido de par externo não pode repetir nenhum.
    pub fn ids(&self) -> std::collections::HashSet<String> { self.book.load().keys().cloned().collect() }

    /// Os tokens de peer conhecidos (leitura de arquivo, fora do executor).
    pub async fn tokens(&self) -> Vec<String> {
        let book = self.book.clone();
        tokio::task::spawn_blocking(move || book.tokens()).await.unwrap_or_default()
    }

    /// Endereço do peer no `peers.json` (o aparelho abre a sessão de lá por ele); nunca o token.
    pub fn base_url(&self, server: &str) -> Option<String> { self.book.get(server).map(|c| c.base_url) }

    /// Os ids com `base_url` e `token` (os que `base_url` acha), lidos uma vez e fora do executor.
    pub async fn addressable(&self) -> std::collections::HashSet<String> {
        let book = self.book.clone();
        tokio::task::spawn_blocking(move || book.load().iter().filter(|(_, v)| cfg(v).is_some()).map(|(k, _)| k.clone()).collect())
            .await.unwrap_or_default()
    }

    /// `peers.call` (peers.py:401-411): prazo de 8 s por leitura e 16 s no total, corpo até 1 MiB,
    /// `GET`/`HEAD` seguem redirect como o Python; o resto devolve o 3xx como recusa. O `reqwest` tira o
    /// `Authorization` quando o redirect troca de host, porta ou esquema (`redirect::remove_sensitive_headers`).
    pub async fn call(&self, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Option<Value>, PeerError> {
        self.call_status(server, method, path, body).await.map(|(_, v)| v)
    }

    /// Como `call`, com o status 2xx exato.
    pub async fn call_status(&self, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>)
        -> Result<(u16, Option<Value>), PeerError> {
        self.send(None, Wait::Read, server, method, path, body).await
    }

    /// Como `call`, para o que espera a outra máquina abrir uma sessão (`OPEN_TIMEOUT`, sem redirect).
    pub async fn call_opening(&self, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Option<Value>, PeerError> {
        self.send(None, Wait::Open, server, method, path, body).await.map(|(_, v)| v)
    }

    /// Como `call`, para o que espera a outra máquina clonar um repositório (`CLONE_TIMEOUT`, sem redirect).
    pub async fn call_cloning(&self, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Option<Value>, PeerError> {
        self.send(None, Wait::Clone, server, method, path, body).await.map(|(_, v)| v)
    }

    /// Como `call`; o `bool` da falha diz se nada chegou ao Hangar de lá (a conexão nem abriu): só então repetir
    /// não entrega em dobro.
    pub async fn call_unsent(&self, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>)
        -> Result<Option<Value>, (PeerError, bool)> {
        self.send_flagged(None, Wait::Read, server, method, path, body).await.map(|(_, v)| v)
    }

    /// Como `call`, dizendo quem pede: o `user-agent` é o `cliente` que o diário de lá grava.
    pub async fn call_as(&self, agent: &str, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>)
        -> Result<Option<Value>, PeerError> {
        self.send(Some(agent), Wait::Read, server, method, path, body).await.map(|(_, v)| v)
    }

    async fn send(&self, agent: Option<&str>, wait: Wait, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>)
        -> Result<(u16, Option<Value>), PeerError> {
        self.send_flagged(agent, wait, server, method, path, body).await.map_err(|(e, _)| e)
    }

    async fn send_flagged(&self, agent: Option<&str>, wait: Wait, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>)
        -> Result<(u16, Option<Value>), (PeerError, bool)> {
        let operation=self.diagnostics.as_ref().map(Operation::new);
        let result=self.send_inner(agent,wait,server,method,path,body,operation.as_ref()).await;
        if let Some(operation)=operation {operation.finish(result.is_err());}
        result
    }

    /// O cliente HTTP de cada espera, criado no primeiro uso.
    fn http(&self, wait: Wait, reads: bool) -> reqwest::Result<&reqwest::Client> {
        let (slot, read, total) = match wait {
            Wait::Owner => (&self.connections.waiting, OWNER_WAIT_TIMEOUT, OWNER_WAIT_TIMEOUT),
            Wait::Relay => (&self.connections.relaying, RELAY_WRITE_TIMEOUT, RELAY_WRITE_TIMEOUT),
            Wait::Open => (&self.connections.opening, OPEN_TIMEOUT, OPEN_TIMEOUT),
            Wait::Clone => (&self.connections.cloning, CLONE_TIMEOUT, CLONE_TIMEOUT),
            Wait::Read if reads => (&self.connections.http, READ_TIMEOUT, TOTAL_TIMEOUT),
            Wait::Read => (&self.connections.writes, READ_TIMEOUT, TOTAL_TIMEOUT),
        };
        if let Some(http) = slot.get() { return Ok(http); }
        let mut builder = hangar_core::net::http_client().connect_timeout(CONNECT_TIMEOUT).read_timeout(read).timeout(total);
        if wait != Wait::Read || !reads { builder = builder.redirect(reqwest::redirect::Policy::none()); }
        let built = builder.build()?;
        Ok(slot.get_or_init(|| built))
    }

    async fn send_inner(&self, agent: Option<&str>, wait: Wait, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>, operation:Option<&Operation>)
        -> Result<(u16, Option<Value>), (PeerError, bool)> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten();
        let Some(cfg)=cfg else {
            if let Some(operation)=operation{operation.emit(serde_json::json!({"evento":"peer.recusado","nivel":"erro","etapa":method.as_str(),"detalhe":"configuracao_ausente_ou_incompleta"}));}
            return Err((PeerError::Unknown, true));
        };
        let reads = method == reqwest::Method::GET || method == reqwest::Method::HEAD;
        let http = self.http(wait, reads).map_err(|e| (transport(server, &e), true))?;
        self.over_routes(server, &cfg, false, |at, route, base, token| {
            if at > 0 && let Some(operation) = operation {
                operation.emit(serde_json::json!({"evento":"peer.outro_caminho","nivel":"aviso","etapa":route.name()}));
            }
            let (url, method) = (format!("{base}{path}"), method.clone());
            async move { request_observed(agent, self.message_source, self.child_return, self.notice, http, server, &url, Some(token), method, body, operation).await }
        }).await
    }

    /// Repassa um pedido a uma sessão de lá: corpo cru nos dois sentidos (a resposta até `limit`), status 2xx exato e sem
    /// redirect. A escrita espera `RELAY_WRITE_TIMEOUT`; o `GET`, o prazo do `call` (a leitura grande vai pelo `open`). O `bool` da falha é o do `call_unsent`.
    pub async fn relay(&self, server: &str, method: reqwest::Method, path: &str, headers: &[(&'static str, String)], body: Option<bytes::Bytes>, limit: usize)
        -> Result<(u16, Zeroizing<Vec<u8>>), (PeerError, bool)> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten().ok_or((PeerError::Unknown, true))?;
        let read = method == reqwest::Method::GET;
        let http = self.http(if read { Wait::Read } else { Wait::Relay }, false).map_err(|e| (transport(server, &e), true))?;
        self.over_routes(server, &cfg, false, |_, _, base, token| {
            let (url, method, body) = (format!("{base}{path}"), method.clone(), body.clone());
            async move {
                // O Caddy também dá 502 vazio quando o Hangar cai depois de receber: a escrita não se repete.
                raw_once(http, server, &url, token, method, "application/json", headers, body, limit).await
                    .map_err(|failed| Failed { bare_502: read && failed.bare_502, ..failed })
            }
        }).await
    }

    /// Uma leitura de lá com o corpo ainda por ler: arquivo em fluxo ou histórico grande. Só há prazo por leitura, porque um vídeo
    /// ou uma rede lenta levam o tempo que levarem. O 304 e o 416 são resposta: quem pediu a revalidação ou o trecho precisa deles.
    /// Desistir no meio ou esperar demais por um arquivo não diz nada sobre o caminho, e por isso não troca a rota da máquina.
    pub async fn open(&self, server: &str, path: String, headers: Vec<(&'static str, String)>) -> Result<reqwest::Response, (PeerError, bool)> {
        let (client, server) = (self.clone(), server.to_owned());
        // Em tarefa própria, o pedido largado termina sozinho em vez de cair no `Cut`.
        tokio::spawn(async move { client.open_now(&server, &path, &headers).await }).await
            .unwrap_or_else(|_| Err((PeerError::Transport("a leitura foi interrompida".into()), false)))
    }

    async fn open_now(&self, server: &str, path: &str, headers: &[(&'static str, String)]) -> Result<reqwest::Response, (PeerError, bool)> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten().ok_or((PeerError::Unknown, true))?;
        let http = match self.connections.reading.get() {
            Some(http) => http,
            None => {
                let built = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(CONNECT_TIMEOUT).read_timeout(STREAM_READ_TIMEOUT).build()
                    .map_err(|e| (transport(server, &e), true))?;
                self.connections.reading.get_or_init(|| built)
            }
        };
        self.over_routes(server, &cfg, false, |_, _, base, token| {
            let url = format!("{base}{path}");
            async move {
                let mut req = http.get(url).bearer_auth(token);
                for (name, value) in headers { req = req.header(*name, value); }
                let resp = req.send().await.map_err(|e| Failed { lost: !e.is_connect() && !e.is_timeout(), ..Failed::from_send(server, &e) })?;
                if resp.status().is_success() || matches!(resp.status().as_u16(), 304 | 416) { return Ok(resp); }
                Err(refusal(resp).await)
            }
        }).await
    }

    /// Como `call`, sem redirect e com o corpo 2xx cru em `Zeroizing` até `limit`: a resposta pode levar
    /// senha e nunca vira `Value`, que não zera. Recusa (fora de 2xx) volta como no `call`. `long`: a
    /// consulta longa do cofre, sem o `READ_TIMEOUT` de 8 s, leitura e total de `LONG_POLL_TIMEOUT`.
    pub async fn send_secret(&self, long: bool, server: &str, method: reqwest::Method, path: &str, body: Option<(Vec<u8>, &'static str)>,
                         limit: usize) -> Result<(u16, Zeroizing<Vec<u8>>), PeerError> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten().ok_or(PeerError::Unknown)?;
        let (short_read, short_total, long_timeout) = match self.secret_timeouts {
            Some((short, long)) => (short, short, long),
            None => (READ_TIMEOUT, TOTAL_TIMEOUT, LONG_POLL_TIMEOUT),
        };
        let (slot, read, total) = if long { (&self.connections.long, long_timeout, long_timeout) } else { (&self.connections.secret, short_read, short_total) };
        let http = match slot.get() {
            Some(http) => http,
            None => {
                // Sem redirect: o 3xx volta como recusa, e nada com senha vai a outro endereço.
                let built = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(CONNECT_TIMEOUT).read_timeout(read).timeout(total).build()
                    .map_err(|e| transport(server, &e))?;
                slot.get_or_init(|| built)
            }
        };
        self.secret_over(http, server, &cfg, method, path, body, limit).await
    }

    /// Como `send_secret`, para o pacote pesado: o prazo total é pelo tamanho do que vai, ou de `limit` quando nada vai.
    pub async fn send_heavy(&self, server: &str, method: reqwest::Method, path: &str, body: Option<(Vec<u8>, &'static str)>, limit: usize)
        -> Result<(u16, Zeroizing<Vec<u8>>), PeerError> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten().ok_or(PeerError::Unknown)?;
        let bytes = body.as_ref().map_or(limit, |(body, _)| body.len()) as u64;
        if let Some(ssh) = &self.ssh {
            let body = body.as_ref().map(|(body, kind)| (body.as_slice(), *kind));
            if let Some(answer) = ssh.send(self, server, &cfg, &method, path, body, limit, upload_timeout(bytes)).await { return answer; }
        }
        let http = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).connect_timeout(CONNECT_TIMEOUT)
            .timeout(upload_timeout(bytes)).build().map_err(|e| transport(server, &e))?;
        self.secret_over(&http, server, &cfg, method, path, body, limit).await
    }

    async fn secret_over(&self, http: &reqwest::Client, server: &str, cfg: &PeerCfg, method: reqwest::Method, path: &str,
                         body: Option<(Vec<u8>, &'static str)>, limit: usize) -> Result<(u16, Zeroizing<Vec<u8>>), PeerError> {
        let kind = body.as_ref().map_or("application/json", |(_, kind)| *kind);
        // `Bytes` divide o mesmo buffer entre as tentativas: a senha não ganha cópia.
        let body = body.map(|(body, _)| bytes::Bytes::from(body));
        self.over_routes(server, cfg, true, |_, _, base, token| {
            let (url, method, body) = (format!("{base}{path}"), method.clone(), body.clone());
            async move { raw_once(http, server, &url, token, method, kind, &[], body, limit).await }
        }).await.map_err(|(e, _)| e)
    }

    /// Arquivo grande para outra máquina, lido do disco em fluxo (o pacote da mudança de máquina): prazo total
    /// pelo tamanho, sem prazo por leitura (lá grava em disco enquanto lê), sem redirect. O endereço salvo
    /// (rede local) vem antes do Connect, como no pedido com senha; o Connect só se o salvo não conectar.
    pub async fn upload(&self, server: &str, path: &str, file: &std::path::Path, headers: &[(&'static str, String)])
        -> Result<(u16, Option<Value>), PeerError> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten().ok_or(PeerError::Unknown)?;
        let bytes = tokio::fs::metadata(file).await.map_err(|e| transport(server, &e))?.len();
        let http = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).connect_timeout(CONNECT_TIMEOUT)
            .timeout(upload_timeout(bytes)).build().map_err(|e| transport(server, &e))?;
        self.over_routes(server, &cfg, true, |_, _, base, token| {
            let (url, http) = (format!("{base}{path}"), &http);
            async move {
                // Cada caminho lê o arquivo de novo: o corpo em fluxo não volta ao começo.
                let opened = tokio::fs::File::open(file).await.map_err(|e| Failed::sent(transport(server, &e)))?;
                let mut req = http.put(url).bearer_auth(token).header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                    .header(reqwest::header::CONTENT_LENGTH, bytes).body(reqwest::Body::from(opened));
                for (name, value) in headers { req = req.header(*name, value); }
                let mut resp = req.send().await.map_err(|e| Failed::from_send(server, &e))?;
                let status = resp.status();
                if !status.is_success() { return Err(refusal(resp).await); }
                let mut raw = Vec::new();
                while let Some(chunk) = resp.chunk().await.map_err(|e| Failed::lost(transport(server, &e)))? {
                    if raw.len() + chunk.len() > MAX_BODY { break; }
                    raw.extend_from_slice(&chunk);
                }
                Ok((status.as_u16(), serde_json::from_slice(&raw).ok()))
            }
        }).await.map_err(|(e, _)| e)
    }

    /// Por onde o `upload` vai começar agora: `connect`, `lan` ou `saved`. `None`: máquina desconhecida.
    pub async fn upload_route(&self, server: &str) -> Option<&'static str> {
        let book = self.book.clone();
        let key = server.to_owned();
        let cfg = tokio::task::spawn_blocking(move || book.get(&key)).await.ok().flatten()?;
        let (route, base, _) = *self.attempts(server, &cfg, true).first()?;
        Some(match route {
            Route::Connect => "connect",
            Route::Saved if crate::classify(base) == Some(hangar_telemetry::events::PeerKind::Lan) => "lan",
            Route::Saved => "saved",
        })
    }

    /// `call_group` de um pedido à dona que espera outras máquinas (`op: join`, `op: message`), com
    /// `OWNER_WAIT_TIMEOUT`.
    pub async fn call_group_waiting(&self, server: &str, path: &str, body: &Value) -> Result<Value, PeerError> {
        self.group(true, server, reqwest::Method::POST, path, Some(body)).await
    }

    /// Chamada a `/api/groups/*`: além do `call`, confere quem atendeu e se a máquina conhece
    /// grupos entre máquinas. Versão antiga só por sinal próprio: 404 sem `code` (a rota não
    /// existe lá) ou `GET /api/groups/{gid}` sem `protocol`; 404 com código é recusa comum.
    pub async fn call_group(&self, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, PeerError> {
        self.group(false, server, method, path, body).await
    }

    async fn group(&self, waiting: bool, server: &str, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, PeerError> {
        let group_get = method == reqwest::Method::GET
            && path.strip_prefix("/api/groups/").is_some_and(|rest| !rest.is_empty() && !rest.contains('/'));
        let answer = match self.send(None, if waiting { Wait::Owner } else { Wait::Read }, server, method, path, body).await.map(|(_, v)| v) {
            Err(error) if path.starts_with("/api/groups/") && error.missing_route() => {
                return Err(PeerError::OldVersion);
            }
            other => other?.unwrap_or(Value::Null),
        };
        if group_get && answer.get("protocol").and_then(Value::as_u64).is_none_or(|p| p < u64::from(hangar_group_store::PROTOCOL)) {
            return Err(PeerError::OldVersion);
        }
        // Só a sondagem (o GET do grupo) exige o `server_id`; nas operações, ausente é aceito e
        // presente tem de bater (204 ou corpo vazio não dizem quem atendeu).
        match answer.get("server_id").and_then(Value::as_str) {
            Some(reported) if reported != server => Err(PeerError::IdentityMismatch { key: server.to_owned(), reported: reported.to_owned() }),
            None if group_get => Err(PeerError::IdentityMismatch { key: server.to_owned(), reported: String::new() }),
            _ => Ok(answer),
        }
    }
}

/// Erro de uma tentativa; `unsent`: o endereço não forma um pedido ou a conexão nem abriu (DNS, recusada, prazo de conexão), nada chegou lá.
/// `bare_502`: 502 com o corpo lido até o fim e vazio, a resposta padrão do Caddy de lá sem alcançar a 8768
/// (sem `handle_errors` no Caddyfile). Os 502 do próprio Hangar sempre levam corpo; o `frps` e o `frpc` fora
/// derrubam o TLS, que já é falha de conexão.
struct Failed {
    error: PeerError,
    unsent: bool,
    bare_502: bool,
    /// Caiu ou passou do prazo depois de conectar.
    lost: bool,
}

impl Failed {
    fn sent(error: PeerError) -> Self { Self { error, unsent: false, bare_502: false, lost: false } }
    fn lost(error: PeerError) -> Self { Self { lost: true, ..Self::sent(error) } }
    fn from_send(label: &str, e: &reqwest::Error) -> Self {
        let unsent = e.is_connect() || e.is_builder();
        Self { error: transport(label, e), unsent, bare_502: false, lost: !unsent }
    }
    /// Resposta fora de 2xx; `complete`: o corpo foi lido até o fim, sem corte nem erro no meio.
    fn refused(status: reqwest::StatusCode, raw: &[u8], complete: bool) -> Self {
        let text = String::from_utf8_lossy(raw);
        let bare_502 = status == reqwest::StatusCode::BAD_GATEWAY && complete && text.trim().is_empty();
        let detail = match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(mut map)) => map.remove("detail").unwrap_or_else(|| Value::String(text.clone().into_owned())),
            _ => Value::String(text.into_owned()),
        };
        Self { bare_502, ..Self::sent(PeerError::Refused { status: status.as_u16(), detail }) }
    }
}

/// A recusa com o corpo dela, até `MAX_BODY`.
async fn refusal(mut resp: reqwest::Response) -> Failed {
    let status = resp.status();
    let mut raw = Vec::new();
    let (complete, lost) = loop {
        match resp.chunk().await {
            Ok(Some(chunk)) if raw.len() + chunk.len() <= MAX_BODY => raw.extend_from_slice(&chunk),
            Ok(Some(_)) => break (false, false),
            Ok(None) => break (true, false),
            Err(_) => break (false, true),
        }
    };
    Failed { lost, ..Failed::refused(status, &raw, complete) }
}

/// Uma tentativa do `send_secret` ou do `relay`, com o corpo 2xx cru em `Zeroizing`.
async fn raw_once(http: &reqwest::Client, server: &str, url: &str, token: &str, method: reqwest::Method, kind: &str,
                  headers: &[(&'static str, String)], body: Option<bytes::Bytes>, limit: usize) -> Result<(u16, Zeroizing<Vec<u8>>), Failed> {
    let mut req = http.request(method, url).header(reqwest::header::CONTENT_TYPE, kind).bearer_auth(token);
    for (name, value) in headers { req = req.header(*name, value); }
    if let Some(body) = body { req = req.body(body); }
    let mut resp = req.send().await.map_err(|e| Failed::from_send(server, &e))?;
    let status = resp.status();
    // Capacidade reservada antes: o vetor que cresce deixa cópias do corpo sem zerar.
    let mut raw = Zeroizing::new(Vec::with_capacity(resp.content_length().map_or(SECRET_RESERVE.min(limit), |n| (n as usize).min(limit))));
    let mut lost = false;
    let complete = loop {
        match resp.chunk().await {
            Ok(Some(chunk)) if raw.len() + chunk.len() > limit => {
                if status.is_success() { return Err(Failed::sent(PeerError::Transport(TOO_LARGE.into()))); }
                break false;
            }
            Ok(Some(chunk)) => raw.extend_from_slice(&chunk),
            Ok(None) => break true,
            Err(e) if status.is_success() => return Err(Failed::lost(transport(server, &e))),
            Err(_) => { lost = true; break false; }
        }
    };
    if !status.is_success() {
        return Err(Failed { lost, ..Failed::refused(status, &raw, complete) });
    }
    Ok((status.as_u16(), raw))
}

/// Prazo do envio de um arquivo: um minuto mais o tempo a 256 KiB/s, para rede lenta não cortar o pacote no meio.
pub fn upload_timeout(bytes: u64) -> Duration { Duration::from_secs(60 + bytes / (256 * 1024)) }

pub fn json_body(body: Option<&Value>) -> Option<(Vec<u8>, &'static str)> { body.map(|b| (b.to_string().into_bytes(), "application/json")) }

/// O cliente com os prazos do `peers.call`: 8 s por leitura e 16 s no total.
pub fn client(builder: reqwest::ClientBuilder) -> reqwest::Result<reqwest::Client> {
    builder.connect_timeout(CONNECT_TIMEOUT).read_timeout(READ_TIMEOUT).timeout(TOTAL_TIMEOUT).build()
}

pub fn transport(label: &str, e: &dyn std::error::Error) -> PeerError {
    PeerError::Transport(format!("{label} inacessível: {}", chain(e)))
}

/// Pedido JSON a outra máquina, com o corpo até 1 MiB; `label` nomeia a máquina nos erros e o
/// token vazio não manda `Authorization`.
pub async fn request(http: &reqwest::Client, label: &str, url: &str, token: Option<&str>, method: reqwest::Method,
                            body: Option<&Value>) -> Result<(u16, Option<Value>), PeerError> {
    request_observed(None,None,None,false,http,label,url,token,method,body,None).await.map_err(|failed| failed.error)
}
async fn request_observed(agent: Option<&str>, message_source: Option<&str>, child_return: Option<bool>, notice: bool, http: &reqwest::Client, label: &str, url: &str, token: Option<&str>, method: reqwest::Method,
    body:Option<&Value>, operation:Option<&Operation>)->Result<(u16,Option<Value>),Failed> {
    let mut req = http.request(method.clone(), url).header(reqwest::header::CONTENT_TYPE, "application/json");
    if let Some(agent) = agent { req = req.header(reqwest::header::USER_AGENT, agent); }
    if matches!(method, reqwest::Method::POST | reqwest::Method::PUT | reqwest::Method::DELETE) {
        if let Some(source) = message_source {
            req = req.header("x-hangar-message-source", source);
        }
        if let Some(automatic) = child_return {
            req = req.header("x-hangar-child-return", if automatic { "1" } else { "0" });
        }
        if notice { req = req.header("x-hangar-notice", "1"); }
    }
    if let Some(operation)=operation &&!operation.context.request.is_empty(){req=req.header("x-hangar-req",&operation.context.request);}
    if let Some(token) = token.filter(|t| !t.is_empty()) { req = req.bearer_auth(token); }
    if let Some(body) = body { req = req.body(body.to_string()); }
    let mut resp = req.send().await.map_err(|e| {
        if let Some(operation)=operation{operation.result(&method,None,Some(("transporte_resultado_incerto",transport_kind(&e))));}
        Failed::from_send(label, &e)
    })?;
    let status = resp.status();
    let mut raw = Vec::new();
    let mut lost = false;
    let complete = loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                raw.extend_from_slice(&chunk);
                if raw.len() > MAX_BODY {
                    // A recusa ainda se lê pelo primeiro 1 MiB; o sucesso grande é incerto.
                    if !status.is_success() { raw.truncate(MAX_BODY); break false; }
                    if let Some(operation)=operation{operation.result(&method,None,Some(("transporte_resultado_incerto","OSError")));}
                    return Err(Failed::sent(PeerError::Transport(TOO_LARGE.into())));
                }
            }
            Ok(None) => break true,
            Err(e) if status.is_success() => {
                if let Some(operation)=operation{operation.result(&method,None,Some(("transporte_resultado_incerto",transport_kind(&e))));}
                return Err(Failed::lost(transport(label, &e)));
            },
            Err(_) => { lost = true; break false; }
        }
    };
    if !status.is_success() {
        if let Some(operation)=operation{operation.result(&method,Some(status.as_u16()),Some(("http_recusado","HTTPError")));}
        return Err(Failed { lost, ..Failed::refused(status, &raw, complete) });
    }
    let text = String::from_utf8_lossy(&raw);
    let result=if text.trim().is_empty(){Ok((status.as_u16(),None))}else{
        serde_json::from_str(&text).map(|v| (status.as_u16(), Some(v))).map_err(|e| PeerError::Transport(format!("{label} {UNREADABLE}: {e}")))
    };
    if let Some(operation)=operation{operation.result(&method,Some(status.as_u16()),result.as_ref().err().map(|_|("resposta_json_ilegivel","JSONDecodeError")));}
    result.map_err(Failed::sent)
}

/// O erro e suas causas numa linha: o do `reqwest` sozinho não diz o que caiu.
pub fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod connect_route_tests {
    use super::*;

    #[tokio::test]
    async fn message_source_peer_is_optional_bounded_and_scoped_to_the_call() {
        use serde_json::json;

        const POST: reqwest::Method = reqwest::Method::POST;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let app = axum::Router::new().route("/x", axum::routing::any(move |headers: axum::http::HeaderMap, body: String| {
            let log = log.clone();
            async move {
                let source = headers.get("x-hangar-message-source").map(|v| v.to_str().unwrap().to_owned());
                log.lock().unwrap().push((source, serde_json::from_str::<Value>(&body).unwrap()));
                "{}"
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, json!({"lab": {"base_url": url, "token": "dono"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file)));
        let body = json!({"op": "message"});
        client.with_message_source("agent").call_unsent("lab", POST, "/x", Some(&body)).await.unwrap();
        assert_eq!(client.route("lab"), Some(Route::Saved));
        client.with_message_source("hangar").call("lab", POST, "/x", Some(&body)).await.unwrap();
        client.with_message_source("person").call_opening("lab", POST, "/x", Some(&body)).await.unwrap();
        client.with_message_source("unknown").call_group("lab", POST, "/x", Some(&body)).await.unwrap();
        client.with_message_source("excluded").call_group_waiting("lab", "/x", &body).await.unwrap();
        client.with_message_source("nome-privado").call("lab", POST, "/x", Some(&body)).await.unwrap();
        client.with_message_source("hangar").call_group("lab", reqwest::Method::PUT, "/x", Some(&body)).await.unwrap();
        client.with_message_source("excluded").call_group("lab", reqwest::Method::DELETE, "/x", Some(&body)).await.unwrap();
        client.call("lab", POST, "/x", Some(&body)).await.unwrap();
        let expected = [Some("agent"), Some("hangar"), Some("person"), Some("unknown"), Some("excluded"), Some("excluded"),
            Some("hangar"), Some("excluded"), None];
        assert_eq!(*seen.lock().unwrap(), expected.map(|source| (source.map(str::to_owned), body.clone())));
        let failed = client.with_message_source("agent").call_unsent("missing", POST, "/x", Some(&body)).await;
        assert!(matches!(failed, Err((PeerError::Unknown, true))));
    }

    #[test]
    fn the_upload_deadline_grows_with_the_package() {
        assert_eq!(upload_timeout(0), Duration::from_secs(60));
        // 100 MiB a 256 KiB/s: 400 s, mais o minuto.
        assert_eq!(upload_timeout(100 * 1024 * 1024), Duration::from_secs(460));
    }

    #[tokio::test(start_paused = true)]
    async fn connect_comes_before_a_saved_address_outside_the_local_network() {
        let client = PeerClient::new(PeerBook::new(None)).with_connect_route();
        let first = |server: &str, base: &str, secret: bool| {
            let cfg = PeerCfg { base_url: base.into(), token: "dono".into(), connect: Some(ConnectRoute { url: "https://lab.acme.hangar.dev.br".into(), token: "aparelho".into() }) };
            client.attempts(server, &cfg, secret)[0].0
        };
        assert_eq!(first("lab", "https://lab.tail1.ts.net", false), Route::Connect);
        assert_eq!(first("lab", "http://192.168.0.7:8765", false), Route::Saved, "rede local primeiro");
        assert_eq!(first("lab", "https://lab.tail1.ts.net", true), Route::Saved, "senha não prefere o Connect");
        client.remember("lab", Some(Route::Saved));
        assert_eq!(first("lab", "https://lab.tail1.ts.net", false), Route::Saved, "Connect que falhou espera");
        client.remember("lab", Some(Route::Connect));
        assert_eq!(first("lab", "https://lab.tail1.ts.net", false), Route::Connect);
        assert_eq!(first("lab", "https://lab.tail1.ts.net", true), Route::Saved, "nem com o Connect em uso");
        assert_eq!(first("lab", "http://192.168.0.7:8765", false), Route::Connect, "a rede local que acabou de falhar não paga o prazo a cada chamada");
        tokio::time::advance(CONNECT_RETRY).await;
        assert_eq!(first("lab", "http://192.168.0.7:8765", false), Route::Saved, "a rede local volta à frente");
        assert_eq!(first("lab", "https://lab.tail1.ts.net", false), Route::Connect);
        let _ = client.after("lab", Route::Connect, "aparelho", true, false, Ok(())).await;
        assert_eq!(first("lab", "http://192.168.0.7:8765", false), Route::Connect, "a rede local falhou de novo: mais um prazo");
    }

    #[tokio::test]
    async fn a_connect_that_fails_after_connecting_waits_behind_the_saved_address() {
        let client = PeerClient::new(PeerBook::new(None)).with_connect_route();
        let cfg = PeerCfg { base_url: "https://lab.tail1.ts.net".into(), token: "dono".into(), connect: Some(ConnectRoute { url: "https://lab.acme.hangar.dev.br".into(), token: "aparelho".into() }) };
        let cut = || Err::<(), _>(Failed::lost(PeerError::Transport("lab inacessível".into())));
        client.remember("lab", Some(Route::Connect));
        assert!(matches!(client.after("lab", Route::Connect, "aparelho", false, false, cut()).await, ControlFlow::Break(Err(_))), "o pedido pode ter chegado: não se repete");
        assert_eq!(client.attempts("lab", &cfg, false)[0].0, Route::Saved);
        client.remember("lab", Some(Route::Connect));
        let _ = client.after("lab", Route::Connect, "aparelho", true, false, cut()).await;
        assert_eq!(client.attempts("lab", &cfg, false)[0].0, Route::Connect, "o endereço salvo já tinha falhado");
    }

    #[tokio::test]
    async fn an_answer_the_client_cannot_use_keeps_connect_first() {
        let client = PeerClient::new(PeerBook::new(None)).with_connect_route();
        let cfg = PeerCfg { base_url: "https://lab.tail1.ts.net".into(), token: "dono".into(), connect: Some(ConnectRoute { url: "https://lab.acme.hangar.dev.br".into(), token: "aparelho".into() }) };
        client.remember("lab", Some(Route::Connect));
        let _ = client.after("lab", Route::Connect, "aparelho", false, false, Err::<(), _>(Failed::sent(PeerError::Transport(TOO_LARGE.into())))).await;
        assert_eq!(client.attempts("lab", &cfg, false)[0].0, Route::Connect);
    }

    #[tokio::test(start_paused = true)]
    async fn a_secret_stops_waiting_for_a_saved_address_that_just_failed() {
        let client = PeerClient::new(PeerBook::new(None)).with_connect_route();
        let cfg = PeerCfg { base_url: "https://lab.tail1.ts.net".into(), token: "dono".into(), connect: Some(ConnectRoute { url: "https://lab.acme.hangar.dev.br".into(), token: "aparelho".into() }) };
        assert_eq!(client.attempts("lab", &cfg, true)[0].0, Route::Saved);
        let unreached = || Err::<(), _>(Failed { unsent: true, ..Failed::sent(PeerError::Transport("lab inacessível".into())) });
        let _ = client.after("lab", Route::Saved, "dono", false, true, unreached()).await;
        assert_eq!(client.attempts("lab", &cfg, true)[0].0, Route::Connect, "sem depender do que o Connect respondeu");
        tokio::time::advance(CONNECT_RETRY).await;
        assert_eq!(client.attempts("lab", &cfg, true)[0].0, Route::Saved);
        let _ = client.after("lab", Route::Saved, "dono", false, true, unreached()).await;
        let refused = Failed::refused(reqwest::StatusCode::NOT_FOUND, b"{}", true);
        let _ = client.after("lab", Route::Saved, "dono", true, false, Err::<(), _>(refused)).await;
        assert_eq!(client.attempts("lab", &cfg, true)[0].0, Route::Saved, "o salvo respondeu");
    }

    #[test]
    fn an_entry_written_by_a_device_also_uses_its_connect_route() {
        let entry = serde_json::json!({"base_url": "http://192.168.0.7:8765", "token": "dono", "connect": true,
            "connect_url": "https://lab.acme.hangar.dev.br", "connect_token": "aparelho", "connect_device": "abc"});
        assert_eq!(cfg(&entry).unwrap().connect.unwrap().url, "https://lab.acme.hangar.dev.br");
    }

    /// Porta que aceita e nunca fala TLS: para o cliente é o mesmo que o endereço de outra rede, que não recusa nem responde.
    #[tokio::test(start_paused = true)]
    async fn an_address_that_never_answers_counts_as_unreached() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, serde_json::json!({"lab": {"base_url": format!("https://{}", silent.local_addr().unwrap()), "token": "dono"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file)));
        for method in [reqwest::Method::GET, reqwest::Method::POST] {
            let (error, unsent) = client.call_unsent("lab", method, "/x", None).await.unwrap_err();
            assert!(unsent, "o outro caminho pode ser tentado: {error:?}");
        }
        client.connections.saved_down.lock().unwrap().clear();
        client.send_secret(false, "lab", reqwest::Method::POST, "/x", None, 1024).await.unwrap_err();
        assert!(client.connections.saved_down.lock().unwrap().contains_key("lab"), "o pedido com senha também");
    }

    #[tokio::test]
    async fn an_address_that_builds_no_request_counts_as_unsent() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, serde_json::json!({"lab": {"base_url": "http://[", "token": "dono"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file)));
        let (error, unsent) = client.relay("lab", reqwest::Method::POST, "/x", &[], None, 1024).await.unwrap_err();
        assert!(unsent, "{error:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_cut_from_outside_leaves_the_other_route_first() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("https://{}", silent.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, serde_json::json!({"lab": {"base_url": base, "token": "dono", "connect_url": "https://lab.acme.hangar.dev.br",
            "connect_token": "aparelho", "connect_device": "abc"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file))).with_connect_route();
        let first = || client.attempts("lab", &client.book.get("lab").unwrap(), false)[0].0;
        for (wait, then) in [(Duration::from_millis(500), Route::Saved), (Duration::from_secs(3), Route::Connect)] {
            client.remember("lab", None);
            client.remember("lab", Some(Route::Saved));
            assert!(tokio::time::timeout(wait, client.call("lab", reqwest::Method::GET, "/x", None)).await.is_err());
            assert_eq!(first(), then, "{wait:?}");
            assert_eq!(client.has_untried_path("lab"), then == Route::Connect, "só repete quem ficou com outro caminho por tentar");
            assert_eq!(client.route("lab"), Some(Route::Saved), "o caminho que ainda não atendeu não aparece");
        }
        // Rede local: a preferida volta à frente a cada prazo, e o Connect que já era o da vez anterior precisa de um prazo novo.
        let cfg = PeerCfg { base_url: "http://192.168.0.7:8765".into(), ..client.book.get("lab").unwrap() };
        client.remember("lab", Some(Route::Connect));
        tokio::time::advance(CONNECT_RETRY).await;
        assert_eq!(client.attempts("lab", &cfg, false)[0].0, Route::Saved);
        drop(Cut { client: &client, server: "lab", next: Some(Route::Connect), since: Instant::now() - CUT_AFTER });
        client.remember("lab", Some(Route::Connect));
        assert_eq!(client.attempts("lab", &cfg, false)[0].0, Route::Connect);
    }

    /// Resposta 200 que não é JSON: chegou de lá, então não é "nada chegou" nem falha de rede.
    #[tokio::test]
    async fn an_answer_that_is_not_json_is_an_unreadable_answer_from_a_reached_machine() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let _ = stream.read(&mut [0; 4096]).await;
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n<html>").await;
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, serde_json::json!({"lab": {"base_url": format!("http://{addr}"), "token": "dono"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file)));
        let (error, unsent) = client.call_unsent("lab", reqwest::Method::GET, "/x", None).await.unwrap_err();
        assert!(!unsent && error.is_transport() && error.is_unreadable_answer(), "{error:?} {unsent}");
        assert!(PeerError::Transport(TOO_LARGE.into()).is_unreadable_answer());
        assert!(!PeerError::Transport("lab inacessível: operation timed out".into()).is_unreadable_answer());
    }

    #[tokio::test]
    async fn an_error_answer_cut_midway_sends_the_next_call_to_the_saved_address() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let connect = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let _ = stream.read(&mut [0; 4096]).await;
                let _ = stream.write_all(b"HTTP/1.1 503 X\r\nContent-Length: 50\r\n\r\n{").await;
            }
        });
        for secret in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("peers.json");
            std::fs::write(&file, serde_json::json!({"lab": {"base_url": "https://lab.tail1.ts.net", "token": "dono",
                "connect_url": format!("http://{connect}"), "connect_token": "aparelho", "connect_device": "abc"}}).to_string()).unwrap();
            let client = PeerClient::new(PeerBook::new(Some(file))).with_connect_route();
            if secret {
                client.connections.saved_down.lock().unwrap().insert("lab".into(), Instant::now());
                assert!(client.send_secret(false, "lab", reqwest::Method::POST, "/x", None, 1024).await.is_err());
            } else {
                assert!(client.call("lab", reqwest::Method::GET, "/x", None).await.is_err());
            }
            let cfg = client.book.get("lab").unwrap();
            assert_eq!(client.attempts("lab", &cfg, secret)[0].0, Route::Saved);
        }
    }

    #[tokio::test]
    async fn secrets_go_through_connect_only_when_the_saved_address_does_not_connect() {
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        let app = axum::Router::new().route("/x", axum::routing::any(move |headers: axum::http::HeaderMap| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned());
                "{\"via\":\"connect\"}"
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let connect = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        // Porta que acabou de ser liberada: recusa a conexão.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("peers.json");
        std::fs::write(&file, serde_json::json!({"lab": {"base_url": format!("http://{closed}"), "token": "dono",
            "connect_url": format!("http://{connect}"), "connect_token": "aparelho", "connect_device": "abc"}}).to_string()).unwrap();
        let client = PeerClient::new(PeerBook::new(Some(file))).with_connect_route();
        let (status, raw) = client.send_secret(false, "lab", reqwest::Method::POST, "/x", Some((b"{}".to_vec(), "application/json")), 1024).await.unwrap();
        assert_eq!((status, raw.as_slice()), (200, b"{\"via\":\"connect\"}".as_slice()));
        assert_eq!(*seen.lock().unwrap(), vec!["Bearer aparelho".to_owned()]);
        assert_eq!(client.route("lab"), Some(Route::Connect));
    }
}
