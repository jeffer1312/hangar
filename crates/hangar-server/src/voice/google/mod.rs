//! O `agy` da voz do Google: uma pasta própria (`~/.hangar/voice-call-<porta>`), sem terminal nem arquivos, só com o MCP da chamada,
//! pelo token que nasce e morre com ela. No Linux e no macOS ele abre num tmux só dele; no Windows, num pseudoterminal do
//! servidor. Uma chamada por vez, separada da ligação do número de agente: as duas podem estar abertas juntas.
mod mcp;
mod talk;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use hangar_agy_mic::{AgyMic, Links, MicOptions, Speech, SpeechSink};
use hangar_antigravity::Account;
use hangar_antigravity::call::{CallTmux, McpCommand, Pane, agent_markdown, agent_path, call_args, call_env, pane_command_from_file, settings};
use hangar_mcp_stdio::call::Credential;
use hangar_terminal_pty::console::{Console, Program};
use hangar_voice::google::{Brief, CallAudio, Host, RATE, TalkLine, ToolRequest};
use serde_json::Value;
use tokio::sync::{OwnedMutexGuard, watch};

use crate::assistant::{VOICE_LIVE, turn_on};
use crate::routes::AppState;
use crate::transcription::{model::Profile, routes::{configuration, transcribe_here}};

pub use mcp::router;
pub(super) use mcp::{Door, Served};

const FOLDER: &str = "voice-call";
const WORKSPACE: &str = "workspace";
/// A pasta só do dono com o token e a primeira mensagem, que leva a memória dele.
const SECRET: &str = "credential";
const SOCKET: &str = "hangar-voice-call";
/// Quadros dele à espera do microfone do `agy`: aqui cada um tem 20 ms, e isto guarda cerca de 1 s.
const HEARD_BUFFER: usize = 50;
/// O modelo que ouve e fala.
const MODEL: &str = "gemini-4-neon-low";
/// Quanto o `agy` tem para subir o MCP antes de a voz ligar mesmo assim: com o `/voice live` depois, a abertura ainda cabe no
/// prazo do celular.
const READY_WAIT: Duration = Duration::from_secs(15);
/// Teto da primeira mensagem, em bytes: a linha de comando do Windows não passa de 32 mil caracteres e a do Linux leva 128 KiB
/// por argumento.
const OPENING_MAX: usize = if cfg!(windows) { 28_000 } else { 100_000 };
/// O que fica do começo da mensagem cortada: as regras. O fim traz as ferramentas.
const OPENING_HEAD: usize = 6_000;
/// O corpo do agente: a voz não o lê, só o modelo de texto da abertura.
const AGENT_BODY: &str = "Siga a primeira mensagem da conversa: ela traz as regras e as ferramentas desta chamada.";

/// Se esta máquina fala pela voz do Google.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach { Ready, NoAgy, SignedOut }

impl Reach {
    /// O código da recusa, para o aparelho.
    pub fn refusal(self) -> Option<&'static str> {
        match self { Self::Ready => None, Self::NoAgy => Some("google_missing"), Self::SignedOut => Some("google_signed_out") }
    }
}

/// Bloqueia: sem resposta guardada, pergunta ao `agy`. O login que não se soube conta como pronto: a abertura mostra o erro.
pub(super) fn reach(st: &AppState) -> Reach {
    if crate::cli_probe::resolve_program("agy", &st.accounts.env).is_none() { return Reach::NoAgy; }
    match crate::accounts::antigravity::probe_signed(&st.accounts.env, &Account::default()) { Some(false) => Reach::SignedOut, _ => Reach::Ready }
}

/// As chamadas do Google deste servidor.
#[derive(Default)]
pub struct GoogleCalls {
    door: Mutex<Option<Arc<Door>>>,
    /// Presa da abertura do `agy` até ele fechar: a chamada seguinte espera a pasta e o soquete.
    turn: Arc<tokio::sync::Mutex<()>>,
}

impl GoogleCalls {
    fn door(&self) -> MutexGuard<'_, Option<Arc<Door>>> { lock(&self.door) }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> { mutex.lock().unwrap_or_else(PoisonError::into_inner) }

/// Onde o `agy` roda.
enum Screen { Tmux(CallTmux, Option<Pane>), Console(Console) }

impl Screen {
    async fn type_line(&self, text: &'static str) -> Result<(), String> {
        match self {
            Self::Console(console) => console.send_line(text).await.map_err(str::to_owned),
            Self::Tmux(tmux, _) => {
                let tmux = tmux.clone();
                blocking(move || tmux.send_line(text)).await
            }
        }
    }

    async fn close(self) -> Result<(), String> {
        match self {
            Self::Console(console) => console.close().await.map_err(str::to_owned),
            Self::Tmux(tmux, pane) => blocking(move || tmux.stop(pane.as_ref())).await,
        }
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> std::io::Result<T> + Send + 'static) -> Result<T, String> {
    match tokio::task::spawn_blocking(work).await { Ok(result) => result.map_err(|error| error.to_string()), Err(error) => Err(error.to_string()) }
}

struct Live { mic: Arc<AgyMic>, screen: Screen, _turn: OwnedMutexGuard<()> }

/// O `agy` de uma chamada.
pub(super) struct AgyHost { st: Arc<AppState>, door: Arc<Door>, shared: Arc<Shared>, since_ms: u64 }

#[derive(Default)]
struct Shared {
    /// Presa do começo ao fim da abertura: o fechamento vem sempre depois dela, ou ela não acontece.
    live: tokio::sync::Mutex<Option<Live>>,
    closed: AtomicBool,
    links: OnceLock<watch::Receiver<Links>>,
}

impl AgyHost {
    pub(super) fn new(st: Arc<AppState>, door: Arc<Door>) -> Self {
        Self { st, door, shared: Arc::default(), since_ms: chrono::Utc::now().timestamp_millis().max(0) as u64 }
    }

    async fn voice_on(&self) -> Result<(), String> {
        let mut ready = self.door.ready();
        if tokio::time::timeout(READY_WAIT, ready.wait_for(|ready| *ready)).await.is_err() {
            super::log("google tools did not answer in time; the voice opens anyway");
        }
        let mut links = self.shared.links.get().cloned().ok_or("o microfone do agy não abriu")?;
        let opened = turn_on(&mut links, || async {
            match &*self.shared.live.lock().await { Some(live) => live.screen.type_line(VOICE_LIVE).await, None => Err("a chamada acabou".to_owned()) }
        }).await?;
        if opened { Ok(()) } else { Err("o agy não ligou o microfone e o alto-falante a tempo".to_owned()) }
    }
}

impl Host for AgyHost {
    fn open(&self, brief: Brief, audio: Arc<CallAudio>) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            // Em tarefa própria: a chamada que acaba no meio larga este futuro, e o `agy` que já nasceu ficaria sem dono.
            let start = tokio::spawn(start(self.st.clone(), self.door.clone(), self.shared.clone(), brief, audio));
            start.await.map_err(|error| error.to_string())??;
            self.voice_on().await
        })
    }

    fn over(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Some(mut links) = self.shared.links.get().cloned() else { return };
            let _ = links.wait_for(|links| !(links.microphone && links.speaker)).await;
        })
    }

    fn follow(&self, told: async_channel::Sender<TalkLine>) -> BoxFuture<'_, ()> {
        let tail = talk::Tail::new(self.st.accounts.env.home.clone(), call_root(&self.st).join(WORKSPACE), self.since_ms);
        Box::pin(talk::follow(tail, told))
    }

    fn transcribe(&self, pcm: Vec<i16>) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            let configured = configuration(&self.st).await.ok()?;
            if configured.providers.is_empty() && configured.legacy.is_none() { return None; }
            match transcribe_here(&self.st, wav(&pcm).into(), Some("voz.wav".to_owned()), Profile::Dictation).await {
                Ok(said) => Some(said.text),
                Err(error) => { super::log(format!("google answer not transcribed code={}", error.code)); None }
            }
        })
    }

    /// O token e o som caem já; o `agy` termina de fechar por trás, e a chamada seguinte o espera.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.shared.closed.store(true, Ordering::SeqCst);
            self.door.shut();
            drop(self.st.voice.google().door().take_if(|door| Arc::ptr_eq(door, &self.door)));
            let (shared, root) = (self.shared.clone(), call_root(&self.st));
            tokio::spawn(async move {
                let Some(Live { mic, screen, _turn }) = shared.live.lock().await.take() else { return };
                mic.stop().await;
                if let Err(error) = screen.close().await { tracing::warn!(code = "voice_google_close_failed", %error, "o agy da voz não fechou"); }
                forget_files(&root);
            });
        })
    }
}

/// WAV de um canal e 16 bits a [`RATE`], o formato que nenhum serviço converte em disco.
fn wav(pcm: &[i16]) -> Vec<u8> {
    let bytes = pcm.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for sample in pcm { wav.extend_from_slice(&sample.to_le_bytes()); }
    wav
}

/// Grava a pasta da chamada, liga o microfone falso e abre o `agy`.
async fn start(st: Arc<AppState>, door: Arc<Door>, shared: Arc<Shared>, brief: Brief, audio: Arc<CallAudio>) -> Result<(), String> {
    let mut live = shared.live.lock().await;
    let turn = st.voice.google().turn.clone().lock_owned().await;
    if shared.closed.load(Ordering::SeqCst) { return Err("a chamada acabou".to_owned()); }
    let agy = crate::cli_probe::resolve_program("agy", &st.accounts.env).ok_or("o agy não está instalado nesta máquina")?;
    let server = std::env::current_exe().map_err(|error| error.to_string())?;
    let speaker = audio.clone();
    let sink: SpeechSink = Arc::new(move |speech: Speech<'_>| match speech {
        Speech::Pcm(pcm) => speaker.speak(pcm),
        Speech::Cleared => speaker.clear(),
    });
    let mic = Arc::new(AgyMic::bind(sink, MicOptions { heard_buffer: HEARD_BUFFER, ..MicOptions::default() }).await.map_err(|error| format!("o microfone do agy não abriu ({error})"))?);
    let heard = mic.clone();
    audio.connect(move |pcm| heard.hear(pcm));
    let _ = shared.links.set(mic.links());
    door.offer(brief.tools);
    *st.voice.google().door() = Some(door.clone());
    let (root, port, mic_at) = (call_root(&st), st.cfg.listen.port(), mic.env_value());
    let opened = async {
        let (names, token, opening) = (door.names(), door.token().to_owned(), fit_opening(&brief.opening));
        let folder = root.clone();
        let files = blocking(move || Files::write(&folder, port, &server, &token, &names, &opening)).await?;
        // Sem ela o agy para na pergunta de confiança da pasta e a voz não liga.
        let own = Account::default().settings_path(&st.accounts.env.home);
        hangar_antigravity::settings::trust_workspace(&own, &files.workspace).map_err(|error| format!("a pasta da chamada não ficou confiável no agy ({error})"))?;
        let base = st.accounts.env.base.clone();
        blocking(move || {
            let inherited = |name: &str| base.get(name).or_else(|| base.iter().find(|(key, _)| cfg!(windows) && key.eq_ignore_ascii_case(name)).map(|(_, value)| value)).cloned();
            files.launch(&agy, port, &inherited, &mic_at)
        }).await
    }.await;
    match opened {
        Ok(screen) => { *live = Some(Live { mic, screen, _turn: turn }); Ok(()) }
        // O microfone guarda o som e o som guarda o microfone: sem o parar, a porta e a tarefa ficariam abertas.
        Err(error) => { mic.stop().await; forget_files(&root); Err(error) }
    }
}

/// O que a chamada grava para o `agy` ler.
struct Files { workspace: PathBuf, settings: PathBuf, opening: PathBuf,
    /// O processo do `agy`, para o servidor seguinte fechar o que este não viu acabar.
    pane: PathBuf }

impl Files {
    fn at(root: &Path) -> Self {
        let secret = root.join(SECRET);
        Self { workspace: root.join(WORKSPACE), settings: secret.join("settings.json"), opening: secret.join("opening.txt"), pane: secret.join("pane") }
    }

    fn write(root: &Path, port: u16, server: &Path, token: &str, tools: &[String], opening: &str) -> std::io::Result<Self> {
        let files = Self::at(root);
        let secret = root.join(SECRET);
        std::fs::create_dir_all(&secret)?;
        hangar_core::fs::chmod(&secret, 0o700)?;
        let credential = credential_path(root);
        Credential { url: mcp_url(port), token: token.to_owned() }.write(&credential)?;
        let command = McpCommand { program: server.to_owned(),
            args: vec!["mcp-stdio".into(), "--call".into(), credential.to_string_lossy().into_owned()] };
        let agent = agent_path(&files.workspace);
        if let Some(parent) = agent.parent() { std::fs::create_dir_all(parent)?; }
        let tools: Vec<&str> = tools.iter().map(String::as_str).collect();
        hangar_core::fs::atomic_write(&agent, agent_markdown(&command, AGENT_BODY, &tools).as_bytes())?;
        hangar_core::fs::atomic_write(&files.settings, settings().as_bytes())?;
        hangar_core::fs::atomic_write(&files.opening, opening.as_bytes())?;
        Ok(files)
    }

    /// Bloqueia até o `agy` nascer; a voz ele liga depois.
    fn launch(&self, agy: &Path, port: u16, inherited: &dyn Fn(&str) -> Option<String>, mic: &str) -> std::io::Result<Screen> {
        if cfg!(windows) {
            let mut args = call_args(Some(MODEL), &self.settings.to_string_lossy());
            args.extend(["--prompt-interactive".to_owned(), std::fs::read_to_string(&self.opening)?]);
            let program = Program { program: agy.to_owned(), args, env: call_env(true, inherited, mic), cwd: self.workspace.clone() };
            return Console::open(&program).map(Screen::Console).map_err(std::io::Error::other);
        }
        let tmux = tmux_of(port);
        let pane = tmux.start(&self.workspace, &pane_command_from_file(agy, inherited, mic, MODEL, &self.opening))?;
        if let Some(line) = pane.as_ref().and_then(Pane::to_line)
            && let Err(error) = hangar_core::fs::atomic_write(&self.pane, line.as_bytes()) {
            tracing::warn!(code = "voice_google_pane_unsaved", %error, "o processo do agy da voz não ficou anotado");
        }
        Ok(Screen::Tmux(tmux, pane))
    }
}

/// Uma pasta por porta: dois servidores da mesma pessoa não apagam os arquivos um do outro.
fn call_root(st: &AppState) -> PathBuf { st.hangar_dir.join(format!("{FOLDER}-{}", st.cfg.listen.port())) }

fn mcp_url(port: u16) -> String { format!("http://127.0.0.1:{port}{}", mcp::PATH) }

/// Com a porta no soquete, dois servidores da mesma pessoa não fecham a chamada um do outro.
fn tmux_of(port: u16) -> CallTmux { CallTmux { socket: format!("{SOCKET}-{port}"), ..CallTmux::default() } }

/// Na subida: o `agy` e os arquivos da chamada que o servidor anterior, morto no meio, não fechou. A primeira chamada espera.
pub(crate) fn sweep(st: &AppState) {
    let Ok(turn) = st.voice.google().turn.clone().try_lock_owned() else { return };
    let (root, port) = (call_root(st), st.cfg.listen.port());
    tokio::task::spawn_blocking(move || {
        let _turn = turn;
        sweep_folder(&root, port);
    });
}

/// Só o que a credencial diz ser do servidor desta porta.
fn sweep_folder(root: &Path, port: u16) {
    if !Credential::read(&credential_path(root)).is_ok_and(|credential| credential.url == mcp_url(port)) { return; }
    super::log("google call left behind by the previous server: cleaning");
    if !cfg!(windows) {
        let pane = std::fs::read_to_string(Files::at(root).pane).ok().and_then(|line| Pane::from_line(&line));
        if let Err(error) = tmux_of(port).stop(pane.as_ref()) { tracing::warn!(code = "voice_google_close_failed", %error, "o agy da chamada anterior não fechou"); }
    }
    forget_files(root);
}

fn credential_path(root: &Path) -> PathBuf { root.join(SECRET).join("mcp-call.json") }

/// O token, o agente e a primeira mensagem não ficam no disco depois da chamada.
fn forget_files(root: &Path) {
    let files = Files::at(root);
    for file in [credential_path(root), agent_path(&files.workspace), files.opening, files.settings, files.pane] {
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => tracing::warn!(code = "voice_google_file_left", %error, "um arquivo da chamada ficou"),
            _ => {}
        }
    }
}

/// A mensagem inteira ou, grande demais, sem o meio: é lá que estão a memória e os fatos do Assistente.
fn fit_opening(text: &str) -> String {
    if text.len() <= OPENING_MAX { return text.to_owned(); }
    super::log(format!("google opening cut bytes={}", text.len()));
    let head = &text[..text.floor_char_boundary(OPENING_HEAD)];
    let tail = &text[text.ceil_char_boundary(text.len() - (OPENING_MAX - OPENING_HEAD))..];
    format!("{head}\n[…]\n{tail}")
}

/// A porta aberta de uma chamada nova: o token e por onde as ferramentas chegam ao motor.
pub(super) fn door(served: Served) -> (Arc<Door>, async_channel::Receiver<ToolRequest>, Vec<Value>) {
    let (requests, tools) = async_channel::unbounded();
    let specs = served.specs();
    (Arc::new(Door::new(requests, served)), tools, specs)
}

#[cfg(test)]
mod tests;
