// Sem isto o Windows abre um console preto junto da janela. O build de desenvolvimento fica com ele, para ver o stderr.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod api;
mod app;
mod appearance;
mod audio;
mod browser;
mod cards;
mod chat;
mod code_theme;
mod composer;
mod context_refs;
mod lettered_questions;
mod source_map;
mod conversation;
mod delivery;
mod editdiff;
mod fileicons;
#[cfg(target_os = "linux")]
mod font_warmup;
mod http_links;
mod i18n;
mod interaction;
mod media;
mod effects;
mod electron;
mod mend;
mod motion;
mod news;
mod night;
mod plugin_ui;
mod port_forward;
#[cfg(target_os = "linux")]
mod socks;
mod queue_panel;
mod row_layout;
mod single_instance;
mod term_view;
mod status;
mod tables;
mod ws;
mod theme;
mod themes;
mod system_accent;
mod tour;
mod tray;
mod ui_map;
mod update;
mod video;
mod voice;
#[cfg(test)]
mod a11y_snapshot_tests {
    use gpui_kit::accesskit;
    include!("../vendor/gpui-0.3.0/src/window/a11y/snapshot.rs");
}
#[cfg(test)]
mod markdown_streaming_tests;
use gpui_kit::{component::{Root, Theme, ThemeMode}, *};
use std::{borrow::Cow, sync::{Arc, LazyLock}, time::Instant};

gpui_kit::assets::icon_assets!(ExtraIcons, [ArrowUp, Dices, Flag, X, Mail, QrCode, GitBranch, GitCompare, GitPullRequest, ShieldCheck, Video, RotateCcwClock, Paperclip, Plug, SquareSlash,
    Activity, Contrast, Droplet, Image, Keyboard, Layers, Lightbulb, List, Mic, Monitor, RefreshCw, Server, SlidersHorizontal, Type, Users,
    SquarePen, FilePlus, Wrench, Circle, CircleDashed, ChartColumn, Table, ListChecks, Download, Clock, Languages, Banknote,
    Zap, Rocket, MessageCircle, Key, Pencil, GripVertical, AudioLines, Volume2, VolumeX, Hash, LogIn, LogOut, Smartphone, FolderTree, ChevronsDownUp, FileCode,
    RotateCcw, CornerDownRight, MessageSquare, Square, Sparkles, CircleAlert, CircleCheck, TriangleAlert, Link, Wifi,
    CircleStop, Upload, Workflow, CloudDownload, ArrowDownToLine, ArrowUpFromLine, GitFork, Trash, MessageCircleQuestionMark, Brain,
    ListOrdered, CornerUpRight, TextQuote, MousePointerClick, TextCursorInput, Code, Hourglass,
    CreditCard, House, Laptop, Briefcase, Cloud, KeyRound, Wallet, UserRound, CircleUser, Contact, BadgeCheck, AtSign, Ticket, IdCard,
    Recycle, ChartLine, ChartBar, PiggyBank, Gauge, Database, Coins, Boxes, TrendingUp, TrendingDown, Package, Puzzle, FlaskConical, UserPlus, Lock, MapPin,
    CircleQuestionMark, Pin, MessagesSquare, CircleArrowDown, NotebookPen, RadioTower, Webhook, Share2, Repeat, CalendarClock, LockKeyhole,
    FolderPlus, AppWindow, PanelsTopLeft, SquareX, BookMarked, Ticket, ArrowLeftRight, Terminal, Blocks]);

pub const HANGAR_MARK: &str = "brand/hangar-mark.svg";
/// O ícone colorido do app (`assets/brand/icon.svg` da raiz), desenhado por `img`.
pub const HANGAR_ICON: &str = "brand/icon.svg";
/// Os três arcos da marca da página (`assets/brand/mark.svg`), um arquivo cada: a abertura do Connect acende um depois do outro.
pub const CONNECT_MARK_ARCS: [&str; 3] = ["brand/connect-mark-outer.svg", "brand/connect-mark-middle.svg", "brand/connect-mark-inner.svg"];
pub const GROUP_GLYPH: &str = "brand/group-glyph.svg";
pub const MACHINES_GLYPH: &str = "brand/machines.svg";
/// O robô do Lucide em duas peças, para a antena balançar sozinha. A antena tem o centro na base dela.
pub const BOT_BODY: &str = "signals/bot-body.svg";
pub const BOT_ANTENNA: &str = "signals/bot-antenna.svg";
pub const NO_TERMINAL: &str = "signals/no-terminal.svg";
/// Logo de quem patrocina o Hangar (`assets/brand/sponsor.svg` da raiz), numa cor só, tingido pelo tema.
pub const SPONSOR_LOGO: &str = "brand/sponsor.svg";
/// Símbolos próprios das páginas de Configurações (`assets/settings/`), sem ícone equivalente no Lucide.
pub const GLYPH_MEMORY: &str = "settings/memory.svg";
pub const GLYPH_INTEGRATIONS: &str = "settings/integrations.svg";
pub const GLYPH_ASSISTANT: &str = "settings/assistant.svg";
/// Ícones das ferramentas de memória, um por ação: as fichas do `GLYPH_MEMORY` com o selo da ação no canto.
pub const GLYPH_MEMORY_SAVE: &str = "memory/save.svg";
pub const GLYPH_MEMORY_UPDATE: &str = "memory/update.svg";
pub const GLYPH_MEMORY_SEARCH: &str = "memory/search.svg";
pub const GLYPH_MEMORY_READ: &str = "memory/read.svg";
pub const GLYPH_MEMORY_FORGET: &str = "memory/forget.svg";

/// Prints do guia de instalação no Android (`app::devices`), pelo caminho `install-guide/<arquivo>`.
macro_rules! install_guide {
    ($($name:literal),* $(,)?) => {
        fn install_guide(path: &str) -> Option<&'static [u8]> {
            match path.strip_prefix("install-guide/")? { $($name => Some(include_bytes!(concat!("../assets/install-guide/", $name))),)* _ => None }
        }
    };
}

install_guide!("android-01-abrir-navegador.png", "android-02-baixando.png", "android-03-abrir-arquivo.png", "android-04-aviso-fonte.png",
    "android-05-permitir-fonte.png", "android-06-instalar.png", "android-07-instalando.png", "android-08-abrir-app.png", "android-09-app-aberto.png",
    "android-10-deslizar-para-cima.png", "android-11-abrir-configuracoes.png", "android-12-apps.png", "android-13-hangar.png",
    "android-14-notificacoes.png", "android-15-ligar-notificacoes.png", "android-16-voltar.png", "android-17-uso-da-bateria.png",
    "android-18-segundo-plano.png", "android-19-sem-restricoes.png", "android-20-pronto.png");

/// Logos dos serviços do catálogo de integrações (Simple Icons, CC0), pelo `brand.icon` que o servidor manda.
fn integration_logo(path: &str) -> Option<&'static [u8]> {
    macro_rules! logos { ($($name:literal),*) => {{ $(if path == concat!("integrations/", $name, ".svg") {
        return Some(include_bytes!(concat!("../assets/integrations/", $name, ".svg")));
    })* None }} }
    logos!("google", "gmail", "googledrive", "googlecalendar", "notion", "linear", "slack", "figma", "atlassian", "github", "cloudflare",
        "sentry", "supabase")
}

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == HANGAR_MARK { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/hangar-mark.svg")))); }
        if path == HANGAR_ICON { return Ok(Some(Cow::Borrowed(include_bytes!("../../assets/brand/icon.svg")))); }
        if path == CONNECT_MARK_ARCS[0] { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/connect-mark-outer.svg")))); }
        if path == CONNECT_MARK_ARCS[1] { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/connect-mark-middle.svg")))); }
        if path == CONNECT_MARK_ARCS[2] { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/connect-mark-inner.svg")))); }
        if path == GROUP_GLYPH { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/group-glyph.svg")))); }
        if path == MACHINES_GLYPH { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/machines.svg")))); }
        if path == BOT_BODY { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/signals/bot-body.svg")))); }
        if path == BOT_ANTENNA { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/signals/bot-antenna.svg")))); }
        if path == SPONSOR_LOGO { return Ok(Some(Cow::Borrowed(include_bytes!("../../assets/brand/sponsor.svg")))); }
        if path == NO_TERMINAL { return Ok(Some(Cow::Borrowed(include_bytes!("../assets/signals/no-terminal.svg")))); }
        match path {
            "providers/claude.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/claude.svg")))),
            "providers/codex.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/codex.svg")))),
            "providers/kimi.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/kimi.svg")))),
            "providers/pi.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/pi.svg")))),
            "providers/omp.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/omp.svg")))),
            "providers/antigravity.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/antigravity.svg")))),
            "providers/opencode.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/providers/opencode.svg")))),
            "editors/vscode.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/editors/vscode.svg")))),
            "editors/zed.svg" => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/editors/zed.svg")))),
            GLYPH_MEMORY => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/settings/memory.svg")))),
            GLYPH_INTEGRATIONS => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/settings/integrations.svg")))),
            GLYPH_ASSISTANT => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/settings/assistant.svg")))),
            GLYPH_MEMORY_SAVE => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/memory-save.svg")))),
            GLYPH_MEMORY_UPDATE => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/memory-update.svg")))),
            GLYPH_MEMORY_SEARCH => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/memory-search.svg")))),
            GLYPH_MEMORY_READ => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/memory-read.svg")))),
            GLYPH_MEMORY_FORGET => return Ok(Some(Cow::Borrowed(include_bytes!("../assets/memory-forget.svg")))),
            _ => {}
        }
        if let Some(bytes) = fileicons::load(path).or_else(|| install_guide(path)).or_else(|| integration_logo(path)) { return Ok(Some(Cow::Borrowed(bytes))); }
        if let Some(bytes) = ExtraIcons.load(path)? { return Ok(Some(bytes)); }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Bytes das fontes embutidas compartilhados entre GPUI, rasterização SVG (`media`/`viewer`) e páginas (`page_card`),
/// evitando `include_bytes!` repetidos no binário.
pub(crate) mod embedded_fonts {
    pub(crate) const GEIST_REGULAR: &[u8] = include_bytes!("../assets/fonts/Geist-Regular.ttf");
    pub(crate) const GEIST_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Geist-Medium.ttf");
    pub(crate) const GEIST_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Geist-SemiBold.ttf");
    pub(crate) const GEIST_BOLD: &[u8] = include_bytes!("../assets/fonts/Geist-Bold.ttf");
    pub(crate) const GEIST_ITALIC: &[u8] = include_bytes!("../assets/fonts/Geist-Italic.ttf");
    pub(crate) const JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf");
}

// Os temas prontos (Tokyo Night, Dark, Claude, Fiorde, Vidro) trazem as próprias famílias; a licença de cada fonte fica em assets/fonts/LICENSES/.
const FONTS: [&[u8]; 38] = [
    embedded_fonts::GEIST_REGULAR, embedded_fonts::GEIST_MEDIUM,
    embedded_fonts::GEIST_SEMIBOLD, embedded_fonts::GEIST_BOLD,
    embedded_fonts::GEIST_ITALIC,
    include_bytes!("../assets/fonts/inter/Inter-Regular.ttf"), include_bytes!("../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-SemiBold.ttf"), include_bytes!("../assets/fonts/inter/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Italic.ttf"),
    embedded_fonts::JETBRAINS_MONO_REGULAR,
    include_bytes!("../assets/fonts/geist-mono/GeistMono-Bold.ttf"),
    include_bytes!("../assets/fonts/geist-mono/GeistMono-Medium.ttf"),
    include_bytes!("../assets/fonts/geist-mono/GeistMono-Regular.ttf"),
    include_bytes!("../assets/fonts/geist-mono/GeistMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/ibm-plex-mono/IBMPlexMono-Bold.ttf"),
    include_bytes!("../assets/fonts/ibm-plex-mono/IBMPlexMono-Italic.ttf"),
    include_bytes!("../assets/fonts/ibm-plex-mono/IBMPlexMono-Medium.ttf"),
    include_bytes!("../assets/fonts/ibm-plex-mono/IBMPlexMono-Regular.ttf"),
    include_bytes!("../assets/fonts/ibm-plex-mono/IBMPlexMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/instrument-sans/InstrumentSans-Bold.ttf"),
    include_bytes!("../assets/fonts/instrument-sans/InstrumentSans-Italic.ttf"),
    include_bytes!("../assets/fonts/instrument-sans/InstrumentSans-Medium.ttf"),
    include_bytes!("../assets/fonts/instrument-sans/InstrumentSans-Regular.ttf"),
    include_bytes!("../assets/fonts/instrument-sans/InstrumentSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/manrope/Manrope-Bold.ttf"),
    include_bytes!("../assets/fonts/manrope/Manrope-Medium.ttf"),
    include_bytes!("../assets/fonts/manrope/Manrope-Regular.ttf"),
    include_bytes!("../assets/fonts/manrope/Manrope-SemiBold.ttf"),
    include_bytes!("../assets/fonts/plus-jakarta-sans/PlusJakartaSans-Bold.ttf"),
    include_bytes!("../assets/fonts/plus-jakarta-sans/PlusJakartaSans-Italic.ttf"),
    include_bytes!("../assets/fonts/plus-jakarta-sans/PlusJakartaSans-Medium.ttf"),
    include_bytes!("../assets/fonts/plus-jakarta-sans/PlusJakartaSans-Regular.ttf"),
    include_bytes!("../assets/fonts/plus-jakarta-sans/PlusJakartaSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/source-serif-4/SourceSerif4-Bold.ttf"),
    include_bytes!("../assets/fonts/source-serif-4/SourceSerif4-It.ttf"),
    include_bytes!("../assets/fonts/source-serif-4/SourceSerif4-Regular.ttf"),
    include_bytes!("../assets/fonts/source-serif-4/SourceSerif4-SemiBold.ttf"),
];

/// Só para medir: HANGAR_NATIVE_WINDOW=LxA abre a janela nesse tamanho lógico. Sem a variável, 1180×800.
fn window_size() -> Size<Pixels> {
    let parsed = std::env::var("HANGAR_NATIVE_WINDOW").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))
    }).filter(|(w, h)| *w >= 640. && *h >= 480.);
    let (w, h) = parsed.unwrap_or((1180., 800.));
    size(px(w), px(h))
}

/// Pasta de logs do Hangar, a mesma do backend e do shell Electron (`log_paths.base()`).
pub(crate) fn log_dir() -> std::path::PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(|| home_dir().join("AppData/Local"));
        root.join("hangar/logs/privado")
    } else {
        home_dir().join(".hangar/logs/privado")
    }
}

/// Falha sem pânico também precisa de rastro: aberto pelo lançador, o stderr vai pro nada.
pub fn log_line(text: &str) {
    use std::io::Write;
    let dir = log_dir();
    let _ = std::fs::create_dir_all(&dir);
    let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("native.log")) {
        let _ = writeln!(file, "[{when}] {text} (v{})", env!("CARGO_PKG_VERSION"));
    }
}

fn home_dir() -> std::path::PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from).unwrap_or_default()
}

/// Aberto pelo lançador, o stderr vai pro nada: sem isto um pânico fecha a janela sem deixar rastro.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        let dir = log_dir();
        let _ = std::fs::create_dir_all(&dir);
        let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let thread = std::thread::current().name().unwrap_or("?").to_owned();
        let line = format!("[{when}] pânico na thread {thread} (v{}): {info}", env!("CARGO_PKG_VERSION"));
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("native.log")) {
            let _ = writeln!(file, "{line}");
        }
        // Só o pânico da thread principal fecha a janela; o de uma tarefa do tokio fica no log e o app segue.
        // No Windows o pânico atravessa a janela do sistema e vira um segundo, "cannot unwind", sem o lugar: vale o primeiro.
        if thread == "main" && !MAIN_PANICKED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let panic_at = info.location().map(|at| panic_site(at.file(), at.line()));
            let _ = std::fs::write(dir.join(CRASH_FILE), serde_json::json!({"error": line, "panic_at": panic_at}).to_string());
            // Daemon de notificação travado não pode segurar a janela morta aberta.
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = notify_rust::Notification::new().appname("Hangar").summary(&i18n::tr("crash_title")).body(&i18n::tr("crash_notify")).show();
                let _ = done.send(());
            });
            let _ = wait.recv_timeout(std::time::Duration::from_secs(2));
        }
        default(info);
    }));
}

const CRASH_FILE: &str = "native-crash.txt";
static MAIN_PANICKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A queda da execução anterior: o texto do aviso e o lugar que vai à telemetria (nunca a mensagem).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Crash {
    pub error: String,
    pub panic_at: Option<String>,
}

/// Erro que fechou a execução anterior, lido uma vez: quem abre depois não vê o mesmo aviso.
fn take_crash() -> Option<Crash> {
    let path = log_dir().join(CRASH_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    parse_crash(&text)
}

/// Versão anterior gravava só o texto.
fn parse_crash(text: &str) -> Option<Crash> {
    let crash = match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) => Crash { error: value["error"].as_str().unwrap_or_default().trim().to_owned(), panic_at: value["panic_at"].as_str().map(str::to_owned) },
        Err(_) => Crash { error: text.trim().to_owned(), panic_at: None },
    };
    Some(crash).filter(|crash| !crash.error.is_empty())
}

/// Pânico em crate do registro diz qual (`dependency.accesskit_consumer`): acessibilidade e microfone caem por libs diferentes.
fn dependency_site(file: &str) -> String {
    let krate = file.split("/registry/src/").nth(1).and_then(|rest| rest.split('/').nth(1))
        .map(|dir| dir.rsplit_once('-').map_or(dir, |(name, _)| name).to_ascii_lowercase());
    match krate { Some(name) if !name.is_empty() => format!("dependency.{name}").chars().take(64).collect(), _ => "dependency".to_owned() }
}

/// O lugar do pânico no formato `panic_at` da telemetria: o arquivo sem `.rs`, com `.` no lugar das pastas, e a linha,
/// em até 64 caracteres; comprido demais perde o começo, não o arquivo. Fora do repositório é `dependency`.
fn panic_site(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let (prefix, rest) = match file.find("/crates/hangar-") {
        Some(at) => ("crates.", &file[at + "/crates/".len()..]),
        None if !file.starts_with('/') && !file.starts_with("..") && !file.contains(':') => ("desktop-native.", file.as_str()),
        None => return dependency_site(&file),
    };
    let line = format!(":{line}");
    let dotted = rest.trim_end_matches(".rs").replace('/', ".").to_ascii_lowercase();
    let room = 64 - prefix.len() - line.len();
    let tail: String = dotted.chars().rev().take(room).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{prefix}{tail}{line}")
}

/// O script chama o atalho do assistente (`HANGAR_ASKPASS`) com o motivo e, quando o `sudo -S` recusou a senha anterior,
/// `--retry`; o atalho repassa como `--askpass <motivo> [--retry]`.
fn askpass_prompt(mut args: impl Iterator<Item = String>) -> Option<(String, bool)> {
    let _program = args.next();
    if args.next()? != "--askpass" { return None; }
    let reason = args.next().unwrap_or_default();
    Some((reason, args.next().as_deref() == Some("--retry")))
}

/// Fila dos links `hangar://` do app: os do sistema e os que a página do navegador embutido abre (retorno de login).
pub(crate) struct AppLinks(pub(crate) async_channel::Sender<String>);
impl Global for AppLinks {}

/// O início do processo, para o `app.pronto`.
static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);

#[cfg(target_os = "windows")]
fn is_remote_session() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    // SAFETY: GetSystemMetrics não recebe ponteiros e só consulta uma métrica de sessão do Windows.
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

fn main() {
    LazyLock::force(&STARTED);
    // Antes da instância única: senão esta execução viraria um repasse para a janela e sairia sem imprimir a senha.
    if let Some((reason, retry)) = askpass_prompt(std::env::args()) { std::process::exit(single_instance::askpass_client(&reason, retry)); }
    log_panics();
    let (url_tx, links) = match single_instance::claim(single_instance::invite_arg(std::env::args())) {
        single_instance::Claim::Forwarded => {
            eprintln!("Hangar já está aberto; o pedido foi entregue à janela existente.");
            return;
        }
        single_instance::Claim::Primary(tx, rx) => (tx, rx),
    };
    let crash = take_crash();
    let runtime = Arc::new(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("async runtime"));
    // Lida antes da primeira janela: o tema já nasce na escolha salva. Falha de leitura abre no padrão e aparece na tela.
    let appearance_error = match appearance::load() { Ok(value) => { appearance::set(value); None } Err(e) => Some(e) };
    i18n::set_language(appearance::get().language);
    let mut rows = row_layout::load(appearance::get().tabs_full);
    rows.align(appearance::get().tabs_full, appearance::get().sidebar_compact);
    row_layout::set(rows, None);
    #[cfg(target_os = "linux")]
    font_warmup::warm_system_fonts();
    let app = gpui_kit::application().with_assets(AppAssets);
    // macOS entrega o link por aqui; Linux e Windows, pela linha de comando (acima).
    let browser_links = AppLinks(url_tx.clone());
    app.on_open_urls(move |urls| for url in urls.into_iter().filter(|u| u.starts_with("hangar://")) { let _ = url_tx.try_send(url); });
    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.set_global(browser_links);
        // Em sessão RDP do Windows o sistema desliga SPI_GETCLIENTAREAANIMATION por padrão, apagando toda animação do app.
        #[cfg(target_os = "windows")]
        if is_remote_session() && std::env::var_os("HANGAR_NATIVE_REDUCE_MOTION").is_none() {
            if cx.reduce_motion() { log_line("windows: sessão RDP detectada; animações reativadas (SPI_GETCLIENTAREAANIMATION estava desligado)"); }
            gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Allow, cx);
        }
        // Só para provar: HANGAR_NATIVE_REDUCE_MOTION=1 liga o movimento reduzido onde o sistema não informa.
        if std::env::var_os("HANGAR_NATIVE_REDUCE_MOTION").is_some() {
            gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx);
        }
        Theme::change(ThemeMode::Dark, None, cx);
        if let Err(error) = cx.text_system().add_fonts(FONTS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect()) {
            eprintln!("fonte embutida recusada: {error}");
        }
        themes::rescan(true);
        themes::load_applied();
        themes::load_fonts(cx);
        system_accent::start();
        theme::sync_kit(None, cx);
        update::start(runtime.clone(), cx);
        let opening = cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, window_size(), cx))),
            app_id: Some("com.hangar.native".into()),
            // No Windows a barra do app faz as vezes da do sistema, com os botões dela (`topbar::window_buttons`).
            titlebar: Some(TitlebarOptions { title: Some("Hangar".into()), appears_transparent: cfg!(target_os = "windows"), ..Default::default() }),
            // A raiz pinta o fundo escolhido; o Vidro troca para Blurred no Windows e no macOS (`refresh_backdrop`).
            window_background: WindowBackgroundAppearance::Transparent,
            // Fora de foco limita a 30 fps: mantém streaming suave no outro monitor sem queimar 60–144 fps ocioso.
            inactive_frame_interval: Some(std::time::Duration::from_millis(33)),
            ..Default::default()
        }, move |window, cx| {
            ui_map::install(window);
            let view = cx.new(|cx| app::Hangar::new(runtime.clone(), appearance_error.clone(), crash.clone(), links.clone(), window, cx));
            cx.new(|cx| Root::new(view, window, cx).bg(rgba(0x00000000)))
        });
        // O atualizador só dá o app por vivo depois que a janela abriu.
        cx.spawn(async move |cx| {
            opening.await.expect("open native window");
            update::report_alive();
            cx.update(|cx| cx.activate(true));
        }).detach();
        cx.on_window_closed(|cx, _| { if cx.windows().is_empty() { cx.quit(); } }).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob da gpui_kit traz um `test` que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn panic_site_names_the_app_file_and_line() {
        assert_eq!(panic_site("src\\app\\controls.rs", 42), "desktop-native.src.app.controls:42");
        assert_eq!(panic_site("vendor/gpui-pre-windows-0.3.12/src/events.rs", 7), "desktop-native.vendor.gpui-pre-windows-0.3.12.src.events:7");
        assert_eq!(panic_site("C:\\b\\hangar\\crates\\hangar-api\\src\\lib.rs", 3), "crates.hangar-api.src.lib:3");
        assert_eq!(panic_site("/rustc/abc/library/core/src/panicking.rs", 225), "dependency");
        assert_eq!(panic_site("C:\\Users\\m\\.cargo\\registry\\src\\index.crates.io-1949cf8c\\accesskit_consumer-0.38.0\\src\\tree.rs", 225), "dependency.accesskit_consumer");
        let long = panic_site("vendor/gpui-pre-windows-0.3.12/src/platform/windows/window_procedures.rs", 1234);
        assert!(long.len() <= 64 && long.starts_with("desktop-native.") && long.ends_with("window_procedures:1234"), "{long}");
    }

    #[test]
    fn crash_file_keeps_the_error_and_the_place() {
        let written = serde_json::json!({"error": "pânico na thread main: index out of bounds", "panic_at": "desktop-native.src.interaction:171"}).to_string();
        assert_eq!(parse_crash(&written), Some(Crash { error: "pânico na thread main: index out of bounds".into(), panic_at: Some("desktop-native.src.interaction:171".into()) }));
        assert_eq!(parse_crash("[2026-11-30] pânico na thread main"), Some(Crash { error: "[2026-11-30] pânico na thread main".into(), panic_at: None }), "arquivo da versão anterior");
        assert_eq!(parse_crash("  "), None);
    }

    #[test]
    fn askpass_mode_takes_the_reason_and_the_retry_marker() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        assert_eq!(askpass_prompt(args(&["hangar-native", "--askpass", "instalar o tmux"])), Some(("instalar o tmux".into(), false)));
        assert_eq!(askpass_prompt(args(&["hangar-native", "--askpass", "instalar o tmux", "--retry"])), Some(("instalar o tmux".into(), true)));
        assert_eq!(askpass_prompt(args(&["hangar-native", "--askpass"])), Some((String::new(), false)));
        assert_eq!(askpass_prompt(args(&["hangar-native", "hangar://convite/h:8443/AB"])), None);
    }

    fn kebab(name: &str) -> String {
        let mut out = String::new();
        let mut prev: Option<char> = None;
        for c in name.chars() {
            let boundary = prev.is_some_and(|p| (c.is_ascii_uppercase() && (p.is_ascii_lowercase() || p.is_ascii_digit()))
                || (c.is_ascii_digit() && p.is_ascii_alphabetic()));
            if boundary { out.push('-'); }
            out.push(c.to_ascii_lowercase());
            prev = Some(c);
        }
        out
    }

    // Ícone fora do catálogo embutido não dá erro: o botão só fica em branco.
    #[test]
    fn every_icon_used_in_the_source_is_embedded() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src];
        let mut missing = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() { stack.push(path); continue; }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") { continue; }
                let text = std::fs::read_to_string(&path).unwrap();
                for piece in text.split("IconName::").skip(1) {
                    let name: String = piece.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                    if !name.starts_with(|c: char| c.is_ascii_uppercase()) { continue; }
                    let asset = format!("icons/{}.svg", kebab(&name));
                    if !matches!(AppAssets.load(&asset), Ok(Some(_))) { missing.push(name); }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "ícones sem SVG embutido (acrescentar em ExtraIcons): {missing:?}");
    }
}
