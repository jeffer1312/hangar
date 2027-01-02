//! A ligação de um app, da tela aberta pela pessoa até a credencial, e o que cada app ligado guarda.
//!
//! O pedido só é aceito enquanto a pessoa está com a tela de conectar aberta: fora dela, quem achar o endereço na
//! internet não consegue nem fazer um cartão aparecer.
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use hangar_core::credentials;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use crate::history::{Action, Deed, History, Paces};
use crate::oauth::{self, Client, OauthError};
use crate::state::{self, Access, App, Note, Opened, State};

pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub const KINDS: [&str; 5] = ["muse", "chatgpt", "claude", "grok", "other"];
pub const ACCESS_TTL: u64 = 24 * 60 * 60;
pub const WINDOW_TTL: u64 = 15 * 60;
const CODE_TTL: u64 = 2 * 60;
const MAX_REQUESTS: usize = 3;
/// O app renova antes de vencer e pode ter mais de um processo: os acessos recentes seguem valendo juntos.
const MAX_ACCESS: usize = 6;
const MAX_NEXT_REFRESH: usize = 4;
/// Janelas fechadas lembradas: o pedido de abrir que chega depois do de fechar não a reabre.
const MAX_CLOSED: usize = 16;
/// O uso vai ao disco no máximo uma vez neste intervalo.
const LAST_SEEN_SAVE_EVERY: u64 = 60 * 60;
const SHOWN_NOTES: usize = 20;
const MAX_NOTE_CHARS: usize = 4000;
const PREFIX: &str = "app:";

/// Quem chama pelo MCP, depois da credencial conferida.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub id: String,
    /// `app:muse`: o nome dele para as sessões.
    pub address: String,
    pub name: String,
}

#[derive(Debug)]
pub enum Refusal {
    /// A tela de conectar não está aberta.
    Closed,
    Busy,
    Unknown,
    Empty,
    TooLong,
    Io(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self { Self::Io(error) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision { Allow, Decline }

#[derive(Clone, Debug, Default)]
pub struct Authorize {
    pub client_id: String,
    pub redirect_uri: String,
    pub response_type: String,
    pub state: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
}

impl Authorize {
    /// O endereço de retorno com `params` e o `state` que o app mandou.
    fn back(&self, params: &[(&str, &str)]) -> String {
        let mut params = params.to_vec();
        if !self.state.is_empty() { params.push(("state", &self.state)); }
        oauth::with_params(&self.redirect_uri, &params)
    }
}

/// O que a página aberta pelo app mostra, e como ela pergunta pelo desfecho.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Browser { pub ticket: String, pub code: String, pub name: String }

#[derive(Debug, PartialEq, Eq)]
pub enum Poll { Waiting, Declined, Go(String), Gone }

#[derive(Debug)]
pub struct Tokens { pub access: String, pub refresh: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Waiting,
    /// O app já perguntou ao Hangar como se conecta.
    Found,
    /// Aprovado; falta o app buscar a credencial.
    Linking,
    Linked,
    Declined,
}

#[derive(Clone, Debug, Serialize)]
pub struct WindowView { pub id: String, pub kind: String, pub stage: Stage, pub expires_at: u64, #[serde(skip_serializing_if = "Option::is_none")] pub app_id: Option<String> }

#[derive(Clone, Debug, Serialize)]
pub struct RequestView { pub id: String, pub code: String, pub name: String, pub returns_to: String }

#[derive(Clone, Debug, Serialize)]
pub struct AppView {
    pub id: String, pub kind: String, pub name: String, pub address: String, pub last_seen: Option<u64>,
    /// O `id` da última linha do histórico: só com outro há o que reler.
    pub last_deed: Option<u64>,
    pub notes: Vec<Note>, pub opened: Vec<Opened>,
}

#[derive(Clone, Debug, Serialize)]
pub struct View { pub rev: u64, pub window: Option<WindowView>, pub requests: Vec<RequestView>, pub apps: Vec<AppView> }

struct Window { id: String, kind: String, until: u64, stage: Stage, app_id: Option<String> }

enum Outcome { Waiting, Declined, Approved { grant: String, until: u64 } }

struct Request { id: String, ticket: String, code: String, name: String, ask: Authorize, at: u64, outcome: Outcome, by: Option<String> }

#[derive(Default)]
struct Inner { disk: State, saved: bool, window: Option<Window>, closed: VecDeque<String>, requests: Vec<Request> }

pub struct Service {
    path: PathBuf,
    clock: Clock,
    inner: Mutex<Inner>,
    fault: Option<String>,
    history: Mutex<History>,
    paces: Mutex<Paces>,
    rev: watch::Sender<u64>,
}

fn same(a: &str, b: &str) -> bool { bool::from(a.as_bytes().ct_eq(b.as_bytes())) }

fn digest(token: &str) -> String { credentials::hash(token.as_bytes()) }

/// Quatro dígitos sorteados sem viés perceptível: a pessoa compara, não digita.
fn four_digits() -> String {
    let raw = credentials::random(4);
    format!("{:04}", raw.iter().fold(0u32, |sum, b| (sum << 8) | u32::from(*b)) % 10_000)
}

fn slug(name: &str) -> String {
    let raw: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let slug = raw.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    if slug.is_empty() { "app".into() } else { slug }
}

fn product(kind: &str) -> Option<&'static str> {
    Some(match kind { "muse" => "Muse", "chatgpt" => "ChatGPT", "claude" => "Claude", "grok" => "Grok Bot", _ => return None })
}

impl Service {
    pub fn new(path: PathBuf) -> Self { Self::with_clock(path, Arc::new(|| hangar_core::clock::wall_now() as u64)) }

    pub fn with_clock(path: PathBuf, clock: Clock) -> Self {
        let (mut disk, fault) = state::load(&path);
        for app in &mut disk.apps { app.last_seen_saved = app.last_seen; }
        let saved = fault.is_none() && path.is_file();
        let history = Mutex::new(History::load(path.with_file_name("outside-apps-history.jsonl"), clock()));
        Self { history, paces: Mutex::default(), path, clock, inner: Mutex::new(Inner { disk, saved, ..Inner::default() }), fault, rev: watch::channel(1).0 }
    }

    /// Lido uma vez, na subida: o arquivo ilegível fica como está e nada é gravado por cima.
    pub fn fault(&self) -> Option<&str> { self.fault.as_deref() }

    pub fn changes(&self) -> watch::Receiver<u64> { self.rev.subscribe() }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }

    fn bump(&self) { self.rev.send_modify(|rev| *rev += 1); }

    /// Grava antes de valer.
    fn write<T>(&self, inner: &mut Inner, change: impl FnOnce(&mut State) -> T) -> Result<T, Refusal> {
        if let Some(fault) = &self.fault { return Err(Refusal::Io(io::Error::other(fault.clone()))); }
        let mut next = inner.disk.clone();
        let value = change(&mut next);
        state::save(&self.path, &next)?;
        for app in &mut next.apps { app.last_seen_saved = app.last_seen; }
        inner.disk = next;
        inner.saved = true;
        Ok(value)
    }

    fn sweep(&self, inner: &mut Inner) -> u64 {
        let now = (self.clock)();
        if inner.window.as_ref().is_some_and(|w| w.until <= now) { inner.window = None; }
        if inner.window.is_none() { inner.requests.clear(); }
        inner.requests.retain(|r| r.at + WINDOW_TTL > now && !matches!(&r.outcome, Outcome::Approved { until, .. } if *until <= now));
        // O aprovado venceu, ou gastou o código, sem o app buscar a credencial: ele pode pedir de novo.
        if let Some(window) = inner.window.as_mut().filter(|w| w.stage == Stage::Linking)
            && !inner.requests.iter().any(|r| matches!(r.outcome, Outcome::Approved { .. })) { window.stage = Stage::Waiting; }
        now
    }

    /// A pessoa abriu a tela de conectar: por `WINDOW_TTL`, um pedido de app é aceito. `id` é de quem abriu: só ele a fecha.
    ///
    /// # Errors
    ///
    /// App desconhecido, ou janela que já foi fechada.
    pub fn open_window(&self, kind: &str, id: &str) -> Result<(), Refusal> {
        if !KINDS.contains(&kind) || id.is_empty() || id.len() > 64 { return Err(Refusal::Unknown); }
        let mut inner = self.lock();
        if inner.closed.iter().any(|closed| closed == id) { return Err(Refusal::Closed); }
        let now = self.sweep(&mut inner);
        inner.requests.clear();
        inner.window = Some(Window { id: id.to_owned(), kind: kind.to_owned(), until: now + WINDOW_TTL, stage: Stage::Waiting, app_id: None });
        drop(inner);
        self.bump();
        Ok(())
    }

    /// A de outro aparelho continua aberta.
    pub fn close_window(&self, id: &str) {
        let mut inner = self.lock();
        if inner.closed.len() >= MAX_CLOSED { inner.closed.pop_front(); }
        inner.closed.push_back(id.to_owned());
        if inner.window.as_ref().is_none_or(|w| w.id != id) { return; }
        inner.window = None;
        inner.requests.clear();
        drop(inner);
        self.bump();
    }

    /// Um app leu como se conectar.
    pub fn noticed(&self) {
        let mut inner = self.lock();
        self.sweep(&mut inner);
        let Some(window) = inner.window.as_mut().filter(|w| w.stage == Stage::Waiting) else { return };
        window.stage = Stage::Found;
        drop(inner);
        self.bump();
    }

    /// O cadastro do cliente, que volta assinado no `client_id`.
    ///
    /// # Errors
    ///
    /// A chave que assina não pôde ser gravada.
    pub fn seal(&self, client: &Client) -> Result<String, Refusal> {
        let mut inner = self.lock();
        if !inner.saved { self.write(&mut inner, |_| ())?; }
        Ok(client.seal(inner.disk.key.as_bytes()))
    }

    /// `Err((erro, retorno))`: com retorno, o erro volta ao app; sem ele, o endereço não é de confiança e o erro fica na página.
    ///
    /// # Errors
    ///
    /// Pedido fora do contrato do OAuth.
    pub fn check(&self, ask: &Authorize) -> Result<Client, (OauthError, Option<String>)> {
        let client = Client::open(self.lock().disk.key.as_bytes(), &ask.client_id)
            .ok_or((OauthError("invalid_client", "client_id desconhecido"), None))?;
        if !client.allows(&ask.redirect_uri) { return Err((OauthError("invalid_redirect_uri", "redirect_uri fora do cadastro"), None)); }
        let back = |error: OauthError| {
            let url = ask.back(&[("error", error.0), ("error_description", error.1)]);
            (error, Some(url))
        };
        if ask.response_type != "code" { return Err(back(OauthError("unsupported_response_type", "só response_type=code"))); }
        if ask.code_challenge_method != "S256" || !oauth::challenge_ok(&ask.code_challenge) {
            return Err(back(OauthError("invalid_request", "PKCE com S256 é obrigatório")));
        }
        Ok(client)
    }

    /// O pedido já conferido por `check` vira um cartão no Hangar. A mesma página recarregada fica com o mesmo código.
    ///
    /// # Errors
    ///
    /// Tela de conectar fechada, ou pedidos demais esperando.
    pub fn ask(&self, client: &Client, ask: Authorize) -> Result<Browser, Refusal> {
        let mut guard = self.lock();
        let now = self.sweep(&mut guard);
        // Pelo guarda, cada campo pediria o estado inteiro emprestado.
        let inner = &mut *guard;
        let window = inner.window.as_mut().ok_or(Refusal::Closed)?;
        let page = |r: &Request| Browser { ticket: r.ticket.clone(), code: r.code.clone(), name: r.name.clone() };
        if let Some(known) = inner.requests.iter().find(|r| r.ask.client_id == ask.client_id && r.ask.state == ask.state && r.ask.code_challenge == ask.code_challenge) {
            return Ok(page(known));
        }
        if matches!(window.stage, Stage::Linking | Stage::Linked) { return Err(Refusal::Closed); }
        if inner.requests.iter().filter(|r| matches!(r.outcome, Outcome::Waiting)).count() >= MAX_REQUESTS { return Err(Refusal::Busy); }
        window.stage = Stage::Found;
        let name = product(&window.kind).map(str::to_owned).or_else(|| Some(client.name.clone()).filter(|n| !n.is_empty()))
            .unwrap_or_else(|| oauth::returns_to(&ask.redirect_uri));
        let code = loop {
            let code = four_digits();
            if !inner.requests.iter().any(|r| r.code == code) { break code; }
        };
        let request = Request { id: credentials::id(), ticket: credentials::token(), code, name, ask, at: now, outcome: Outcome::Waiting, by: None };
        let browser = page(&request);
        inner.requests.push(request);
        drop(guard);
        self.bump();
        Ok(browser)
    }

    /// `by`: o aparelho que respondeu pela internet.
    ///
    /// # Errors
    ///
    /// O pedido já não espera resposta.
    pub fn decide(&self, id: &str, decision: Decision, by: Option<String>) -> Result<(), Refusal> {
        let mut inner = self.lock();
        let now = self.sweep(&mut inner);
        let request = inner.requests.iter_mut().find(|r| r.id == id && matches!(r.outcome, Outcome::Waiting)).ok_or(Refusal::Unknown)?;
        let stage = match decision {
            Decision::Allow => {
                request.by = by;
                request.outcome = Outcome::Approved { grant: credentials::token(), until: now + CODE_TTL };
                Stage::Linking
            }
            Decision::Decline => { request.outcome = Outcome::Declined; Stage::Declined }
        };
        let others = inner.requests.iter().any(|r| matches!(r.outcome, Outcome::Waiting));
        if decision == Decision::Allow {
            for other in inner.requests.iter_mut().filter(|r| matches!(r.outcome, Outcome::Waiting)) { other.outcome = Outcome::Declined; }
        }
        if let Some(window) = inner.window.as_mut() && (decision == Decision::Allow || !others) { window.stage = stage; }
        drop(inner);
        self.bump();
        Ok(())
    }

    /// A página pergunta pelo desfecho. `issuer` volta ao app para ele conferir de quem é a resposta (RFC 9207).
    pub fn poll(&self, ticket: &str, issuer: &str) -> Poll {
        let mut inner = self.lock();
        self.sweep(&mut inner);
        let Some(request) = inner.requests.iter().find(|r| same(&r.ticket, ticket)) else { return Poll::Gone };
        match &request.outcome {
            Outcome::Waiting => Poll::Waiting,
            Outcome::Declined => Poll::Declined,
            Outcome::Approved { grant, .. } => Poll::Go(request.ask.back(&[("code", grant), ("iss", issuer)])),
        }
    }

    /// O endereço de volta com a recusa, para a página levar ao app.
    pub fn declined_back(&self, ticket: &str) -> Option<String> {
        let inner = self.lock();
        let request = inner.requests.iter().find(|r| same(&r.ticket, ticket) && matches!(r.outcome, Outcome::Declined))?;
        Some(request.ask.back(&[("error", "access_denied")]))
    }

    /// Troca o código pela credencial, uma vez só. Ligar de novo o mesmo app fica no lugar da ligação anterior, com os recados.
    ///
    /// # Errors
    ///
    /// `Ok(None)` é código que não vale; `Err`, gravação que falhou.
    pub fn exchange(&self, code: &str, client_id: &str, redirect_uri: &str, verifier: &str) -> Result<Option<Tokens>, Refusal> {
        let mut inner = self.lock();
        let now = self.sweep(&mut inner);
        let found = inner.requests.iter().position(|r| matches!(&r.outcome, Outcome::Approved { grant, .. } if same(grant, code)));
        let Some(at) = found else { return Ok(None) };
        let ask = &inner.requests[at].ask;
        // O OAuth 2.1 tirou o `redirect_uri` daqui: vale conferir só quando ele vem.
        if ask.client_id != client_id || (!redirect_uri.is_empty() && ask.redirect_uri != redirect_uri) || !oauth::proves(verifier, &ask.code_challenge) {
            inner.requests.remove(at);
            self.sweep(&mut inner);
            return Ok(None);
        }
        let (kind, name, by) = (inner.window.as_ref().map_or_else(|| "other".to_owned(), |w| w.kind.clone()), inner.requests[at].name.clone(), inner.requests[at].by.clone());
        let tokens = Tokens { access: credentials::token(), refresh: credentials::token() };
        let id = self.write(&mut inner, |state| {
            let before = state.apps.iter().position(|a| a.kind == kind && (kind != "other" || a.name == name)).map(|at| state.apps.remove(at));
            let handle = before.as_ref().map_or_else(|| free_handle(&state.apps, &if kind == "other" { slug(&name) } else { kind.clone() }), |a| a.handle.clone());
            let app = App { id: credentials::id(), kind, name, handle, client_id: client_id.to_owned(), last_seen: None, last_seen_saved: None,
                approved_by: by, access: vec![Access { hash: digest(&tokens.access), until: now + ACCESS_TTL }], refresh: digest(&tokens.refresh), next_refresh: Vec::new(),
                notes: before.as_ref().map(|a| a.notes.clone()).unwrap_or_default(), opened: before.map(|a| a.opened).unwrap_or_default() };
            let id = app.id.clone();
            state.apps.push(app);
            id
        })?;
        inner.requests.remove(at);
        if let Some(window) = inner.window.as_mut() { (window.stage, window.app_id) = (Stage::Linked, Some(id)); }
        drop(inner);
        self.bump();
        Ok(Some(tokens))
    }

    /// Renova o acesso. A renovação anterior vale até a nova ser usada: a resposta pode ter se perdido no caminho.
    ///
    /// # Errors
    ///
    /// `Ok(None)` é renovação que não vale; `Err`, gravação que falhou.
    pub fn refresh(&self, token: &str, client_id: &str) -> Result<Option<Tokens>, Refusal> {
        let hash = digest(token);
        let mut inner = self.lock();
        let now = (self.clock)();
        let is = |known: &str| same(known, &hash);
        let mine = |a: &App| a.client_id == client_id && (is(&a.refresh) || a.next_refresh.iter().any(|next| is(next)));
        let found = inner.disk.apps.iter().any(mine);
        if !found { return Ok(None); }
        let tokens = Tokens { access: credentials::token(), refresh: credentials::token() };
        self.write(&mut inner, |state| {
            for app in state.apps.iter_mut().filter(|a| mine(a)) {
                if app.next_refresh.iter().any(|next| is(next)) {
                    app.refresh.clone_from(&hash);
                    app.next_refresh.clear();
                }
                while app.next_refresh.len() >= MAX_NEXT_REFRESH { app.next_refresh.remove(0); }
                app.next_refresh.push(digest(&tokens.refresh));
                app.access.retain(|a| a.until > now);
                while app.access.len() >= MAX_ACCESS { app.access.remove(0); }
                app.access.push(Access { hash: digest(&tokens.access), until: now + ACCESS_TTL });
            }
        })?;
        Ok(Some(tokens))
    }

    /// De quem é a credencial. `device_active` diz se o aparelho que aprovou ainda vale.
    pub fn verify(&self, token: &str, device_active: impl Fn(&str) -> bool) -> Option<Caller> {
        let hash = digest(token);
        let mut inner = self.lock();
        let now = (self.clock)();
        let app = inner.disk.apps.iter_mut().find(|a| a.access.iter().any(|known| known.until > now && same(&known.hash, &hash)))?;
        if !app.valid(&device_active) { return None; }
        let caller = Caller { id: app.id.clone(), address: format!("{PREFIX}{}", app.handle), name: app.name.clone() };
        let fresh = app.last_seen.is_none_or(|at| at + 60 <= now);
        app.last_seen = Some(now);
        let stale = app.last_seen_saved.is_none_or(|at| at + LAST_SEEN_SAVE_EVERY <= now);
        if stale {
            // Falhar aqui só envelhece a hora do último uso; a tentativa conta para não repetir a cada pedido.
            app.last_seen_saved = Some(now);
            let _ = self.write(&mut inner, |_| ());
        }
        drop(inner);
        if fresh { self.bump(); }
        Some(caller)
    }

    /// Desligar corta na hora: a credencial e a renovação saem do disco.
    ///
    /// # Errors
    ///
    /// App que não está ligado, ou gravação que falhou.
    pub fn disconnect(&self, id: &str) -> Result<(), Refusal> {
        let mut inner = self.lock();
        if !inner.disk.apps.iter().any(|a| a.id == id) { return Err(Refusal::Unknown); }
        self.write(&mut inner, |state| state.apps.retain(|a| a.id != id))?;
        drop(inner);
        self.bump();
        Ok(())
    }

    /// O app ligado de endereço `app:muse` (sem diferença de caixa): `(id, nome)`.
    pub fn addressed(&self, address: &str, device_active: impl Fn(&str) -> bool) -> Option<(String, String)> {
        let handle = address.trim().to_lowercase();
        let handle = handle.strip_prefix(PREFIX)?;
        self.lock().disk.apps.iter().find(|a| a.handle == handle && a.valid(&device_active)).map(|a| (a.id.clone(), a.name.clone()))
    }

    pub fn unread(&self, id: &str) -> usize {
        self.lock().disk.apps.iter().find(|a| a.id == id).map_or(0, |a| a.notes.iter().filter(|n| n.read_at.is_none()).count())
    }

    pub fn is_linked(&self, id: &str, device_active: impl Fn(&str) -> bool) -> bool { self.lock().disk.apps.iter().any(|a| a.id == id && a.valid(&device_active)) }

    fn handle(&self, id: &str) -> Result<String, Refusal> {
        self.lock().disk.apps.iter().find(|a| a.id == id).map(|a| a.handle.clone()).ok_or(Refusal::Unknown)
    }

    /// Cabe mais um pedido deste app? `Err(segundos)`: quanto esperar. O que não coube entra no histórico.
    pub fn pace(&self, id: &str, action: Option<Action>) -> Result<(), u64> {
        // Desligado no meio do pedido: quem recusa é a tool.
        let Ok(handle) = self.handle(id) else { return Ok(()) };
        self.paces.lock().unwrap_or_else(|e| e.into_inner()).take(&handle, action, (self.clock)())
    }

    /// Guarda o que o app fez; `target` é a sessão, a nota, a integração.
    ///
    /// # Errors
    ///
    /// App que não está ligado, ou gravação que falhou.
    pub fn did(&self, id: &str, action: Action, target: Option<&str>, ok: bool) -> Result<(), Refusal> {
        let handle = self.handle(id)?;
        let new = self.history.lock().unwrap_or_else(|e| e.into_inner()).record(&handle, action, target, ok, (self.clock)())?;
        if new { self.bump(); }
        Ok(())
    }

    /// Da mais nova à mais velha, antes de `before`.
    ///
    /// # Errors
    ///
    /// App que não está ligado.
    pub fn history(&self, id: &str, before: Option<u64>, limit: usize) -> Result<Vec<Deed>, Refusal> {
        let handle = self.handle(id)?;
        Ok(self.history.lock().unwrap_or_else(|e| e.into_inner()).page(&handle, before, limit, (self.clock)()))
    }

    /// Os endereços dos apps ligados, para a recusa dizer quais existem.
    pub fn addresses(&self, device_active: impl Fn(&str) -> bool) -> Vec<String> {
        self.lock().disk.apps.iter().filter(|a| a.valid(&device_active)).map(|a| format!("{PREFIX}{}", a.handle)).collect()
    }

    pub fn is_address(target: &str) -> bool { target.trim().to_lowercase().starts_with(PREFIX) && !target.contains("::") }

    /// # Errors
    ///
    /// Recado vazio ou grande demais, app que não está ligado, ou gravação que falhou.
    pub fn leave_note(&self, id: &str, text: &str, from: Option<&str>) -> Result<Note, Refusal> {
        let text = text.trim();
        if text.is_empty() { return Err(Refusal::Empty); }
        if text.chars().count() > MAX_NOTE_CHARS { return Err(Refusal::TooLong); }
        let note = Note { id: credentials::id(), text: text.to_owned(), from: from.map(str::to_owned), at: (self.clock)(), read_at: None };
        self.on_app(id, |app| app.leave(note.clone()))?;
        Ok(note)
    }

    /// # Errors
    ///
    /// App ou recado que não existe, ou gravação que falhou.
    pub fn remove_note(&self, id: &str, note: &str) -> Result<(), Refusal> {
        let removed = self.on_app(id, |app| { let before = app.notes.len(); app.notes.retain(|n| n.id != note); app.notes.len() < before })?;
        if removed { Ok(()) } else { Err(Refusal::Unknown) }
    }

    /// Os recados que o app ainda não leu, que passam a lidos; com `again`, também os lidos.
    ///
    /// # Errors
    ///
    /// App que não está ligado, ou gravação que falhou.
    pub fn read_notes(&self, id: &str, again: bool) -> Result<Vec<Note>, Refusal> {
        let now = (self.clock)();
        let notes: Vec<Note> = {
            let inner = self.lock();
            let app = inner.disk.apps.iter().find(|a| a.id == id).ok_or(Refusal::Unknown)?;
            app.notes.iter().filter(|n| again || n.read_at.is_none()).cloned().collect()
        };
        if notes.iter().any(|n| n.read_at.is_none()) {
            self.on_app(id, |app| for note in app.notes.iter_mut().filter(|n| notes.iter().any(|read| read.id == n.id)) { note.read_at.get_or_insert(now); })?;
        }
        Ok(notes)
    }

    /// O app abriu a sessão (`created`) ou escreveu nela; `before` é a resposta que já estava lá.
    ///
    /// # Errors
    ///
    /// App que não está ligado, ou gravação que falhou.
    pub fn touched(&self, id: &str, session: &str, created: bool, before: Option<String>) -> Result<(), Refusal> {
        let now = (self.clock)();
        // Sem avisar as telas: a linha do histórico da mesma ação avisa.
        self.change(id, |app| app.touch(session, now, created, before))
    }

    /// # Errors
    ///
    /// App que não está ligado, ou gravação que falhou.
    pub fn delivered(&self, id: &str, session: &str, answer: &str) -> Result<(), Refusal> {
        if self.opened(id).iter().all(|o| o.session != session || o.delivered.as_deref() == Some(answer)) { return Ok(()); }
        self.on_app(id, |app| for opened in app.opened.iter_mut().filter(|o| o.session == session) { opened.delivered = Some(answer.to_owned()); })
    }

    pub fn opened(&self, id: &str) -> Vec<Opened> {
        self.lock().disk.apps.iter().find(|a| a.id == id).map(|a| a.opened.clone()).unwrap_or_default()
    }

    fn on_app<T>(&self, id: &str, change: impl FnOnce(&mut App) -> T) -> Result<T, Refusal> {
        let value = self.change(id, change)?;
        self.bump();
        Ok(value)
    }

    fn change<T>(&self, id: &str, change: impl FnOnce(&mut App) -> T) -> Result<T, Refusal> {
        let mut inner = self.lock();
        let at = inner.disk.apps.iter().position(|a| a.id == id).ok_or(Refusal::Unknown)?;
        self.write(&mut inner, |state| change(&mut state.apps[at]))
    }

    pub fn view(&self, device_active: impl Fn(&str) -> bool) -> View {
        let mut inner = self.lock();
        self.sweep(&mut inner);
        let window = inner.window.as_ref().map(|w| WindowView { id: w.id.clone(), kind: w.kind.clone(), stage: w.stage, expires_at: w.until, app_id: w.app_id.clone() });
        let requests = inner.requests.iter().filter(|r| matches!(r.outcome, Outcome::Waiting))
            .map(|r| RequestView { id: r.id.clone(), code: r.code.clone(), name: r.name.clone(), returns_to: oauth::returns_to(&r.ask.redirect_uri) }).collect();
        let history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let apps = inner.disk.apps.iter().filter(|a| a.valid(&device_active)).map(|a| AppView {
            id: a.id.clone(), kind: a.kind.clone(), name: a.name.clone(), address: format!("{PREFIX}{}", a.handle), last_seen: a.last_seen,
            last_deed: history.last(&a.handle), notes: a.notes.iter().rev().take(SHOWN_NOTES).cloned().collect(),
            opened: a.opened.iter().rev().filter(|o| o.created).cloned().collect() }).collect();
        View { rev: *self.rev.borrow(), window, requests, apps }
    }
}

fn free_handle(apps: &[App], wanted: &str) -> String {
    let taken = |name: &str| apps.iter().any(|a| a.handle == name);
    if !taken(wanted) { return wanted.to_owned(); }
    (2..).map(|n| format!("{wanted}-{n}")).find(|name| !taken(name)).unwrap_or_else(|| wanted.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::json;

    use super::*;

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    const BACK: &str = "https://muse.ai/cb";

    struct Rig { service: Service, now: Arc<AtomicU64>, dir: tempfile::TempDir }

    impl Rig {
        fn new() -> Self {
            let (now, dir) = (Arc::new(AtomicU64::new(1_000_000)), tempfile::tempdir().unwrap());
            Self { service: Self::open(&dir, &now), now, dir }
        }

        fn open(dir: &tempfile::TempDir, now: &Arc<AtomicU64>) -> Service {
            let clock = now.clone();
            Service::with_clock(dir.path().join("outside-apps.json"), Arc::new(move || clock.load(Ordering::SeqCst)))
        }

        fn later(&self, seconds: u64) { self.now.fetch_add(seconds, Ordering::SeqCst); }

        fn client(&self) -> (Client, String) {
            let client = Client::register(&json!({"client_name": "muse-agent", "redirect_uris": [BACK]})).unwrap();
            let id = self.service.seal(&client).unwrap();
            (client, id)
        }

        fn ask(&self, state: &str) -> Result<Browser, Refusal> {
            let (_, client_id) = self.client();
            let ask = Authorize { client_id, redirect_uri: BACK.into(), response_type: "code".into(), state: state.into(), code_challenge: CHALLENGE.into(),
                code_challenge_method: "S256".into() };
            let client = self.service.check(&ask).unwrap();
            self.service.ask(&client, ask)
        }

        fn grant(&self, ticket: &str) -> String {
            let Poll::Go(url) = self.service.poll(ticket, "https://pc.acme.hangar.dev.br") else { panic!("sem aprovação") };
            url::Url::parse(&url).unwrap().query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned()
        }

        fn link(&self, kind: &str) -> Tokens {
            self.service.open_window(kind, "tela").unwrap();
            let browser = self.ask("s").unwrap();
            let id = self.service.view(|_| true).requests[0].id.clone();
            self.service.decide(&id, Decision::Allow, None).unwrap();
            let code = self.grant(&browser.ticket);
            self.service.exchange(&code, &self.client().1, BACK, VERIFIER).unwrap().unwrap()
        }

        fn who(&self, token: &str) -> Option<Caller> { self.service.verify(token, |_| true) }
    }

    #[test]
    fn nobody_asks_with_the_screen_closed() {
        let rig = Rig::new();
        assert!(matches!(rig.ask("s"), Err(Refusal::Closed)));
        rig.service.open_window("muse", "tela").unwrap();
        assert!(rig.ask("s").is_ok());
        rig.later(WINDOW_TTL);
        assert!(matches!(rig.ask("s2"), Err(Refusal::Closed)));
        assert!(rig.service.view(|_| true).requests.is_empty());
    }

    #[test]
    fn the_card_and_the_page_show_the_same_code_and_reloading_keeps_it() {
        let rig = Rig::new();
        rig.service.open_window("muse", "tela").unwrap();
        let (first, again) = (rig.ask("s").unwrap(), rig.ask("s").unwrap());
        assert_eq!(first, again);
        let view = rig.service.view(|_| true);
        assert_eq!((view.requests.len(), view.requests[0].code.as_str(), view.requests[0].name.as_str()), (1, first.code.as_str(), "Muse"));
        assert_eq!(rig.service.poll(&first.ticket, "i"), Poll::Waiting);
        assert_eq!(rig.service.poll("outro", "i"), Poll::Gone);
    }

    #[test]
    fn approving_one_request_refuses_the_others() {
        let rig = Rig::new();
        rig.service.open_window("other", "tela").unwrap();
        let (mine, stranger) = (rig.ask("a").unwrap(), rig.ask("b").unwrap());
        let id = rig.service.view(|_| true).requests.iter().find(|r| r.code == mine.code).unwrap().id.clone();
        rig.service.decide(&id, Decision::Allow, None).unwrap();
        assert_eq!(rig.service.poll(&stranger.ticket, "i"), Poll::Declined);
        assert!(matches!(rig.ask("c"), Err(Refusal::Closed)));
        assert!(matches!(rig.service.decide(&id, Decision::Allow, None), Err(Refusal::Unknown)));
    }

    #[test]
    fn the_code_works_once_and_only_with_its_proof() {
        let rig = Rig::new();
        rig.service.open_window("muse", "tela").unwrap();
        let approve = |state: &str| {
            let browser = rig.ask(state).unwrap();
            let id = rig.service.view(|_| true).requests[0].id.clone();
            rig.service.decide(&id, Decision::Allow, None).unwrap();
            rig.grant(&browser.ticket)
        };
        let code = approve("s");
        let (_, client) = rig.client();
        assert!(rig.service.exchange(&code, &client, BACK, &"x".repeat(43)).unwrap().is_none(), "prova errada");
        assert!(rig.service.exchange(&code, &client, BACK, VERIFIER).unwrap().is_none(), "a tentativa errada gasta o código");
        rig.service.open_window("muse", "tela").unwrap();
        let code = approve("s2");
        assert!(rig.service.exchange(&code, &client, BACK, VERIFIER).unwrap().is_some());
        assert!(rig.service.exchange(&code, &client, BACK, VERIFIER).unwrap().is_none(), "usado");
        rig.service.open_window("muse", "tela").unwrap();
        let code = approve("s3");
        rig.later(CODE_TTL);
        assert!(rig.service.exchange(&code, &client, BACK, VERIFIER).unwrap().is_none(), "vencido");
    }

    #[test]
    fn an_approval_nobody_used_lets_the_app_ask_again() {
        let rig = Rig::new();
        rig.service.open_window("muse", "tela").unwrap();
        rig.ask("s").unwrap();
        let id = rig.service.view(|_| true).requests[0].id.clone();
        rig.service.decide(&id, Decision::Allow, None).unwrap();
        rig.later(CODE_TTL);
        assert!(rig.ask("s2").is_ok());
    }

    #[test]
    fn a_code_is_exchanged_without_the_return_address_and_never_with_another() {
        for (redirect, works) in [("", true), ("https://outro.app/cb", false)] {
            let rig = Rig::new();
            rig.service.open_window("muse", "tela").unwrap();
            let browser = rig.ask("s").unwrap();
            let id = rig.service.view(|_| true).requests[0].id.clone();
            rig.service.decide(&id, Decision::Allow, None).unwrap();
            let code = rig.grant(&browser.ticket);
            assert_eq!(rig.service.exchange(&code, &rig.client().1, redirect, VERIFIER).unwrap().is_some(), works, "{redirect}");
        }
    }

    #[test]
    fn only_who_opened_the_window_closes_it_and_a_late_opening_is_refused() {
        let rig = Rig::new();
        rig.service.open_window("muse", "pc").unwrap();
        rig.service.open_window("claude", "celular").unwrap();
        rig.service.close_window("pc");
        assert_eq!(rig.service.view(|_| true).window.map(|w| w.id).as_deref(), Some("celular"));
        rig.service.close_window("celular");
        assert!(rig.service.view(|_| true).window.is_none());
        assert!(matches!(rig.service.open_window("claude", "celular"), Err(Refusal::Closed)));
    }

    #[test]
    fn the_apps_are_the_ones_the_screens_show() {
        let shown: serde_json::Value = serde_json::from_str(include_str!("../../../packages/core/src/outsideApps.json")).unwrap();
        let shown: Vec<(&str, &str)> = shown.as_array().unwrap().iter().map(|app| (app["kind"].as_str().unwrap(), app["name"].as_str().unwrap())).collect();
        assert_eq!(KINDS.map(|kind| (kind, product(kind).unwrap_or_default())).to_vec(), shown);
    }

    #[test]
    fn the_access_survives_a_restart_and_ends_on_disconnect() {
        let rig = Rig::new();
        let tokens = rig.link("muse");
        let caller = rig.who(&tokens.access).unwrap();
        assert_eq!((caller.address.as_str(), caller.name.as_str()), ("app:muse", "Muse"));
        let raw = std::fs::read_to_string(rig.dir.path().join("outside-apps.json")).unwrap();
        assert!(!raw.contains(&tokens.access) && !raw.contains(&tokens.refresh), "só o resumo vai ao disco");
        let again = Rig::open(&rig.dir, &rig.now);
        assert_eq!(again.verify(&tokens.access, |_| true), Some(caller.clone()));
        rig.service.disconnect(&caller.id).unwrap();
        assert!(rig.who(&tokens.access).is_none());
        assert!(rig.service.refresh(&tokens.refresh, &rig.client().1).unwrap().is_none());
    }

    #[test]
    fn a_lost_renewal_answer_does_not_cut_the_app_off() {
        let rig = Rig::new();
        let (first, client) = (rig.link("muse"), rig.client().1);
        rig.later(ACCESS_TTL);
        assert!(rig.who(&first.access).is_none(), "vencido");
        let lost = rig.service.refresh(&first.refresh, &client).unwrap().unwrap();
        let second = rig.service.refresh(&first.refresh, &client).unwrap().expect("a anterior vale até a nova ser usada");
        assert!(rig.who(&second.access).is_some());
        rig.service.refresh(&second.refresh, &client).unwrap().unwrap();
        assert!(rig.service.refresh(&lost.refresh, &client).unwrap().is_none(), "usada uma, a irmã acaba");
        assert!(rig.service.refresh(&first.refresh, &client).unwrap().is_none(), "usada a nova, a antiga acaba");
        assert!(rig.service.refresh(&second.refresh, "outro-cliente").unwrap().is_none());
    }

    #[test]
    fn a_revoked_phone_takes_the_app_it_approved() {
        let rig = Rig::new();
        rig.service.open_window("muse", "tela").unwrap();
        let browser = rig.ask("s").unwrap();
        let id = rig.service.view(|_| true).requests[0].id.clone();
        rig.service.decide(&id, Decision::Allow, Some("celular".into())).unwrap();
        let tokens = rig.service.exchange(&rig.grant(&browser.ticket), &rig.client().1, BACK, VERIFIER).unwrap().unwrap();
        assert!(rig.service.verify(&tokens.access, |by| by == "celular").is_some());
        assert!(rig.service.verify(&tokens.access, |_| false).is_none());
        assert!(rig.service.view(|_| false).apps.is_empty());
    }

    #[test]
    fn linking_again_keeps_the_notes_and_drops_the_old_access() {
        let rig = Rig::new();
        let old = rig.link("muse");
        let id = rig.who(&old.access).unwrap().id;
        rig.service.leave_note(&id, " posta amanhã ", None).unwrap();
        let new = rig.link("muse");
        assert!(rig.who(&old.access).is_none());
        let caller = rig.who(&new.access).unwrap();
        assert_eq!(rig.service.view(|_| true).apps.len(), 1);
        let notes = rig.service.read_notes(&caller.id, false).unwrap();
        assert_eq!(notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["posta amanhã"]);
        assert!(rig.service.read_notes(&caller.id, false).unwrap().is_empty(), "lido uma vez");
        assert_eq!(rig.service.read_notes(&caller.id, true).unwrap().len(), 1);
    }

    #[test]
    fn a_full_box_drops_the_read_notes_first() {
        let rig = Rig::new();
        let id = rig.who(&rig.link("grok").access).unwrap().id;
        rig.service.leave_note(&id, "lido", None).unwrap();
        rig.service.read_notes(&id, false).unwrap();
        for n in 0..state::MAX_NOTES { rig.service.leave_note(&id, &format!("recado {n}"), Some("web")).unwrap(); }
        let unread = rig.service.read_notes(&id, false).unwrap();
        assert_eq!((unread.len(), unread[0].text.as_str()), (state::MAX_NOTES, "recado 0"));
        assert!(matches!(rig.service.leave_note(&id, "  ", None), Err(Refusal::Empty)));
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("outside-apps.json");
        std::fs::write(&path, "{quebrado").unwrap();
        let service = Service::new(path.clone());
        assert!(service.fault().is_some());
        let client = Client::register(&json!({"redirect_uris": [BACK]})).unwrap();
        assert!(service.seal(&client).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{quebrado");
    }

    #[test]
    fn a_session_keeps_its_last_delivery_between_messages() {
        let rig = Rig::new();
        let id = rig.who(&rig.link("muse").access).unwrap().id;
        rig.service.touched(&id, "pagina", true, None).unwrap();
        rig.service.delivered(&id, "pagina", "r1").unwrap();
        rig.service.touched(&id, "pagina", false, Some("r1".into())).unwrap();
        let opened = rig.service.opened(&id);
        assert_eq!(opened.len(), 1);
        assert!(opened[0].created && opened[0].delivered.as_deref() == Some("r1") && opened[0].before.as_deref() == Some("r1"));
    }
}
