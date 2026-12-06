
use super::*;

#[test]
fn shared_panes_belong_to_the_program_and_expire() {
    let dir = tempfile::tempdir().unwrap();
    let (list, watcher) = (Mux::with_program(dir.path().join("mux"), Duration::from_secs(1)), Mux::with_program(dir.path().join("mux"), Duration::from_secs(1)));
    let other = Mux::with_program(dir.path().join("other-mux"), Duration::from_secs(1));
    assert!(watcher.shared(Duration::from_secs(60)).is_none(), "nada publicado ainda");
    let panes = std::sync::Arc::new(vec![Pane { session: "s".into(), ..Default::default() }]);
    // A leitura começou antes da janela de validade.
    list.share_aged(Duration::from_secs(5), panes);
    assert!(watcher.shared(Duration::from_secs(1)).is_none(), "a idade conta do começo da leitura, não da publicação");
    assert_eq!(watcher.shared(Duration::from_secs(60)).unwrap()[0].session, "s", "outro Mux do mesmo programa lê o publicado");
    assert!(watcher.shared(Duration::ZERO).is_none(), "passado o prazo, não vale");
    assert!(other.shared(Duration::from_secs(60)).is_none(), "outro programa não recebe");
}

#[test]
fn parses_list_panes_fields() {
    let out = "main\t1\t100\t/home/a b\t%0\t\tclaude\t1700000000\n\
               main\t0\t101\t/home\t%1\t\t\t1700000000\n\
               v1.2\t1\t200\t/srv\t%2\t1\tpi\t0\n\
               old\t1\tx\t/o\t%3\n\
               raw\t1\t300\t/r\t%4\t#{@cp_hidden}\tbash\t\n\
               short\t1\t5\n\n";
    let (panes, dropped) = parse_list_panes(out);
    assert_eq!(panes.len(), 5);
    assert_eq!(dropped, 1, "a linha curta conta; a vazia não");
    assert_eq!(panes[0], Pane { session: "main".into(), active: true, pid: Some(100), cwd: "/home/a b".into(),
        pane_id: "%0".into(), hidden: false, provider: Some("claude".into()), session_created: Some(1700000000),
        ..Pane::default() });
    assert!(!panes[1].active);
    assert_eq!(panes[1].provider, None);
    assert_eq!(panes[2].session, "v1.2");
    assert!(panes[2].hidden);
    assert_eq!(panes[2].provider.as_deref(), Some("pi"));
    assert_eq!(panes[2].session_created, None, "zero não é nascimento");
    assert_eq!((panes[3].pid, panes[3].hidden, &panes[3].provider, panes[3].session_created), (None, false, &None, None));
    assert_eq!((panes[4].hidden, &panes[4].provider), (false, &None), "campo cru e provedor desconhecido");
}

#[test]
fn deleted_cwd_keeps_the_original_path() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("x (deleted)");
    std::fs::create_dir(&real).unwrap();
    let out = format!("a\t1\t1\t/sumiu/wt-PM-1 (deleted)\t%0\nb\t1\t2\t{}\t%1\n", real.display());
    let (panes, _) = parse_list_panes(&out);
    assert_eq!(panes[0].cwd, "/sumiu/wt-PM-1");
    assert_eq!(panes[1].cwd, real.display().to_string(), "pasta que existe com esse nome fica");
}

#[test]
fn dead_pane_is_marked() {
    let (panes, _) = parse_list_panes("morto\t1\t\t\t%9\t\t\t1\t0\t0\t1\nvivo\t1\t5\t/w\t%1\t\t\t1\t0\t0\t0\n");
    assert_eq!((panes[0].dead, panes[1].dead), (true, false));
}

#[test]
fn parses_psmux_list_panes() {
    // psmux numera `%N` por sessão: as duas têm `%1`, e só `=<sessão>:<janela>.<pane>` mira certo.
    let out = b"zzX\t1\t40\tC:\\w\t%1\t\tclaude\t1700000000\t0\t0\n\
                zzY\t1\t41\tC:\\S\xe3o\t%1\t\tpi\t1700000001\t2\t1\n\
                zzZ\t1\t42\tC:\\z\t%1\n";
    let (panes, _) = parse_list_panes(&String::from_utf8_lossy(out));
    assert_eq!(panes.len(), 3);
    assert_eq!(panes[0].psmux_target().as_deref(), Some("=zzX:0.0"));
    assert_eq!(panes[1].psmux_target().as_deref(), Some("=zzY:2.1"));
    assert_eq!(panes[1].cwd, "C:\\S\u{fffd}o", "byte inválido trocado, pane mantido");
    assert_eq!(panes[2].psmux_target(), None, "sem janela/pane não há alvo preciso");
    assert_eq!(panes[0].target().as_deref(), Some(if cfg!(windows) { "=zzX:0.0" } else { "%1" }));
}

#[cfg(unix)]
fn script(body: &str) -> (tempfile::TempDir, std::path::PathBuf) {

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fake-tmux");
    hangar_core::terminal_process::write_test_executable(&path, format!("#!/bin/sh\n{body}\n"));
    (dir, path)
}

#[cfg(unix)]
#[tokio::test]
async fn timeout_is_unavailable() {
    let (_dir, path) = script("sleep 5");
    let mux = Mux::with_program(&path, Duration::from_millis(200));
    assert_eq!(mux.list_panes().await, Err(MuxUnavailable { code: "mux_timeout" }));
    let missing = Mux::with_program("/nonexistent/tmux", Duration::from_secs(1));
    assert_eq!(missing.list_panes().await, Err(MuxUnavailable { code: "mux_missing" }));
}

/// Sem sessão, o psmux responde com o próprio nome na frente.
#[test]
fn the_psmux_absence_is_an_absence() {
    assert!(is_absence("psmux: no server running on session 'default'\n"));
    assert!(!is_absence("psmux: unknown command\n"));
}

#[cfg(unix)]
#[tokio::test]
async fn absence_is_empty_and_other_refusal_is_unavailable() {
    let (_d1, none) = script("echo 'no server running on /tmp/tmux-1000/default' >&2; exit 1");
    assert_eq!(Mux::with_program(&none, Duration::from_secs(2)).list_panes().await, Ok(Vec::new()));
    let (_d2, odd) = script("echo 'unknown failure' >&2; exit 1");
    assert_eq!(Mux::with_program(&odd, Duration::from_secs(2)).list_panes().await,
        Err(MuxUnavailable { code: "mux_refused" }));
    let (_d4, hidden) = script("echo 'invalid option: @cp_hidden' >&2; exit 1");
    assert_eq!(Mux::with_program(&hidden, Duration::from_secs(2)).list_panes().await,
        Err(MuxUnavailable { code: "mux_refused" }), "formato recusado não é ausência");
    let (_d5, signal) = script("echo 'no server' >&2; exit 2");
    assert_eq!(Mux::with_program(&signal, Duration::from_secs(2)).list_panes().await,
        Err(MuxUnavailable { code: "mux_refused" }), "ausência só com retorno 1");
    let (_d6, garbage) = script("echo 'garbage'");
    assert_eq!(Mux::with_program(&garbage, Duration::from_secs(2)).list_panes().await,
        Err(MuxUnavailable { code: "mux_unparsed" }));
    let (_d3, ok) = script("printf 'a\\t1\\t7\\t/w\\t%%0\\t\\tcodex\\t5\\n'");
    let (panes, problem) = Mux::with_program(&ok, Duration::from_secs(2)).list_panes_checked().await.unwrap();
    assert_eq!(panes[0].provider.as_deref(), Some("codex"));
    assert_eq!(problem, None);
    // cwd com `\n`: o pane parte em dois, a cabeça cai e o resto não parece pane.
    let (_d7, split) = script("printf 'b\\t1\\t8\\t/w/a\\nb\\t%%1\\n' ; printf 'c\\t1\\t9\\t/c\\t%%2\\n'");
    let (panes, problem) = Mux::with_program(&split, Duration::from_secs(2)).list_panes_checked().await.unwrap();
    assert_eq!(panes.len(), 1);
    assert_eq!(problem.map(|p| p.code), Some("mux_unparsed"), "descarte parcial vai ao diário");
}

/// Servidor de sessão do psmux falso: conta conexões e responde como o real, ou segura a conexão calado.
struct FakeServer { port: u16, conns: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    silent: std::sync::Arc<std::sync::atomic::AtomicBool>, stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    reply: std::sync::Arc<std::sync::Mutex<String>>, errors: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    handle: Option<std::thread::JoinHandle<()>> }
impl FakeServer {
    fn start(key: &'static str, reply: String) -> Self {
        use std::io::{BufRead, Write};
        use std::sync::atomic::Ordering::SeqCst;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (conns, silent, stop) = (std::sync::Arc::default(), std::sync::Arc::default(), std::sync::Arc::default());
        let reply = std::sync::Arc::new(std::sync::Mutex::new(reply));
        let (c, s, st): (std::sync::Arc<std::sync::atomic::AtomicUsize>, std::sync::Arc<std::sync::atomic::AtomicBool>, std::sync::Arc<std::sync::atomic::AtomicBool>) =
            (std::sync::Arc::clone(&conns), std::sync::Arc::clone(&silent), std::sync::Arc::clone(&stop));
        let answer = std::sync::Arc::clone(&reply);
        let errors: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::default();
        let e = std::sync::Arc::clone(&errors);
        let handle = std::thread::spawn(move || {
            // Calado, a conexão fica aberta sem resposta até o fim: o cliente esgota o próprio prazo.
            let mut held = Vec::new();
            loop {
                let Ok((stream, _)) = listener.accept() else { continue };
                // O `Drop` conecta para acordar o `accept`; essa conexão não conta.
                if st.load(SeqCst) { break; }
                c.fetch_add(1, SeqCst);
                if s.load(SeqCst) { held.push(stream); continue; }
                // Cliente que desistiu no meio não derruba o servidor: a falha fica contada.
                let served = (|| -> std::io::Result<()> {
                    let mut reader = std::io::BufReader::new(stream.try_clone()?);
                    let (mut auth, mut cmd) = (String::new(), String::new());
                    reader.read_line(&mut auth)?;
                    let mut out = stream;
                    if auth.trim() != format!("AUTH {key}") { return out.write_all(b"ERROR: Invalid session key\n"); }
                    out.write_all(b"OK\n")?;
                    reader.read_line(&mut cmd)?;
                    let text = answer.lock().unwrap().clone();
                    out.write_all(text.as_bytes())
                })();
                if served.is_err() { e.fetch_add(1, SeqCst); }
            }
        });
        Self { port, conns, silent, stop, reply, errors, handle: Some(handle) }
    }
    fn replies(&self, text: &str) { *self.reply.lock().unwrap() = text.into(); }
    fn conns(&self) -> usize { self.conns.load(std::sync::atomic::Ordering::SeqCst) }
    fn errors(&self) -> usize { self.errors.load(std::sync::atomic::Ordering::SeqCst) }
    fn go_silent(&self) { self.silent.store(true, std::sync::atomic::Ordering::SeqCst); }
    fn register(&self, dir: &std::path::Path, base: &str, key: &str) {
        std::fs::write(dir.join(format!("{base}.port")), format!("{}\n", self.port)).unwrap();
        std::fs::write(dir.join(format!("{base}.key")), format!("{key}\n")).unwrap();
    }
}
impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
        if let Some(handle) = self.handle.take() { handle.join().unwrap(); }
    }
}

const LINE_A: &str = "a\t1\t7\t/w\t%0\t\tcodex\t5\t0\t0\t0\n";
const LINE_B: &str = "b\t1\t8\t/v\t%0\t\tclaude\t6\t0\t0\t0\n";

/// `tmux` falso: `-V` imprime o arquivo de versão (ou falha), `list-panes` conta a chamada e
/// imprime o arquivo de lista. Script do sistema, para rodar também no Windows.
struct FakeCli { dir: tempfile::TempDir, path: std::path::PathBuf, data: std::path::PathBuf, count: std::path::PathBuf, listing: std::path::PathBuf,
    probes: std::path::PathBuf }
impl FakeCli {
    fn new(version: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (data, count, listing, probes) = (dir.path().join("data"), dir.path().join("count"), dir.path().join("listing"), dir.path().join("probes"));
        let (version_file, fail, slow) = (dir.path().join("version"), dir.path().join("fail"), dir.path().join("slow"));
        std::fs::create_dir(&data).unwrap();
        std::fs::write(&listing, "").unwrap();
        std::fs::write(&version_file, version).unwrap();
        #[cfg(unix)]
        let path = {
            let path = dir.path().join("fake-tmux");
            hangar_core::terminal_process::write_test_executable(&path, format!("#!/bin/sh\ncase \"$1\" in -V) echo x >> '{}' ; [ -e '{}' ] && exec sleep 10 ; [ -e '{}' ] && exit 1 ; cat '{}' ;; list-panes) echo x >> '{}' ; cat '{}' ;; esac\n",
                probes.display(), slow.display(), fail.display(), version_file.display(), count.display(), listing.display()));
            path
        };
        #[cfg(windows)]
        let path = {
            let path = dir.path().join("fake-tmux.cmd");
            std::fs::write(&path, format!("@echo off\r\nif \"%~1\"==\"-V\" (\r\n  >>\"{}\" echo x\r\n  if exist \"{}\" ping -n 11 127.0.0.1 >nul\r\n  if exist \"{}\" exit /b 1\r\n  type \"{}\"\r\n  exit /b 0\r\n)\r\nif \"%~1\"==\"list-panes\" (\r\n  >>\"{}\" echo x\r\n  type \"{}\"\r\n)\r\n",
                probes.display(), slow.display(), fail.display(), version_file.display(), count.display(), listing.display())).unwrap();
            path
        };
        Self { dir, path, data, count, listing, probes }
    }
    fn lists(&self, text: &str) { std::fs::write(&self.listing, text).unwrap(); }
    /// Outro programa no mesmo caminho: a versão nova e o executável com outro tamanho.
    fn reports(&self, version: &str) {
        std::fs::write(self.dir.path().join("version"), version).unwrap();
        let mut content = std::fs::read_to_string(&self.path).unwrap();
        #[cfg(unix)]
        {
            content.push_str("# trocado\n");
            // Reescreve via inode novo para não abrir o executável para escrita e causar ETXTBSY sob fork paralelo.
            hangar_core::terminal_process::write_test_executable(&self.path, content);
        }
        #[cfg(windows)]
        {
            content.push_str("rem trocado\r\n");
            std::fs::write(&self.path, content).unwrap();
        }
    }
    /// Quantas vezes o `-V` rodou.
    fn probes(&self) -> usize { std::fs::read_to_string(&self.probes).map_or(0, |t| t.lines().count()) }
    /// O que foi ao diário desta pasta.
    fn diary(&self) -> Vec<DirectOff> { REPORTS.lock().unwrap().iter().filter(|(d, _)| *d == self.data).map(|(_, off)| *off).collect() }
    fn strikes(&self) -> u8 { shared_gate(&self.path.clone().into_os_string(), &self.data).lock().unwrap().strikes }
    fn fails_version(&self, fail: bool) {
        let flag = self.dir.path().join("fail");
        if fail { std::fs::write(flag, "").unwrap(); } else { let _ = std::fs::remove_file(flag); }
    }
    /// Prolonga o `-V` para exercitar o prazo da sondagem.
    fn slow_version(&self) { std::fs::write(self.dir.path().join("slow"), "").unwrap(); }
    fn calls(&self) -> usize { std::fs::read_to_string(&self.count).map_or(0, |t| t.lines().count()) }
    /// Conta leituras concluídas porque o cliente pode reconectar após um reset.
    fn reads(&self) -> usize { DIRECT_READS.lock().unwrap().iter().filter(|d| **d == self.data).count() }
    /// Evita que a carga da máquina force o fallback do teste para o CLI.
    fn mux(&self, timeout: Duration) -> Mux {
        Mux::with_direct(&self.path, timeout, self.data.clone()).direct_budget(ROOMY / 2)
    }
    /// O mesmo programa e pasta, conferindo de novo a cada leitura.
    fn eager(&self, timeout: Duration) -> Mux { self.mux(timeout).revalidating(Duration::ZERO) }
}

const UNKNOWN: &str = "tmux 3.3\npsmux 3.3.7 (0000000 2026-06-01)";
const V338: &str = "tmux 3.3.8 psmux 3.3.8 (66cf613 2026-08-18)";
const V340: &str = "tmux 3.4.0 psmux 3.4.0 (20aa1d7 2026-10-13)";
/// Prazo dos testes que contam leitura direta × CLI: a leitura direta recebe metade dele.
const ROOMY: Duration = Duration::from_secs(20);

#[tokio::test]
async fn the_cli_runs_again_at_each_revalidation_and_keeps_the_direct_confirmed() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    // Vencido o intervalo, o CLI roda (e com ele a faxina do psmux) e a leitura direta é conferida de novo.
    cli.eager(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (2, 2));
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (2, 3), "reconferido, segue direto");
}

#[tokio::test]
async fn a_program_replaced_by_an_unknown_version_turns_the_direct_off() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    cli.reports(UNKNOWN);
    cli.eager(ROOMY).list_panes().await.unwrap();
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (3, 1), "versão não conferida não herda a conferência");
}

#[tokio::test]
async fn an_off_gate_reopens_when_the_program_is_fixed() {
    let cli = FakeCli::new(UNKNOWN);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!(a.conns(), 0);
    cli.reports(V338);
    cli.eager(ROOMY).list_panes().await.unwrap();
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (2, 2));
}

#[tokio::test]
async fn a_failed_version_probe_is_retried_not_kept_as_a_refusal() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.fails_version(true);
    cli.mux(ROOMY).list_panes().await.unwrap();
    cli.fails_version(false);
    cli.eager(ROOMY).list_panes().await.unwrap();
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (2, 2));
}

/// O `-V` que responde sem a versão do psmux respondeu: a queda é a da versão, não a da sondagem sem resposta.
#[tokio::test]
async fn an_unrecognized_version_reply_is_not_an_unanswered_probe() {
    let cli = FakeCli::new("tmux 3.5a");
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!(cli.diary().iter().map(|off| off.cause).collect::<Vec<_>>(), ["psmux_direct_version"]);
}

#[tokio::test]
async fn a_slow_version_probe_leaves_the_cli_its_deadline() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.slow_version();
    // Orçamento de produto: a conferência não pode levar o prazo inteiro do `list-panes`.
    let mux = Mux::with_direct(&cli.path, Duration::from_secs(5), cli.data.clone());
    let panes = mux.list_panes().await.unwrap();
    assert_eq!((panes[0].session.as_str(), cli.calls(), cli.reads()), ("a", 1, 0));
}

#[tokio::test]
async fn an_unparsable_direct_reply_goes_back_to_the_cli() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    let mux = cli.mux(ROOMY);
    mux.list_panes().await.unwrap();
    a.replies("lixo\n");
    let panes = mux.list_panes().await.unwrap();
    assert_eq!((panes.len(), panes[0].session.as_str(), cli.calls()), (1, "a", 2));
}

#[test]
fn the_direct_window_never_outlasts_the_overall_deadline() {
    for left in [0u64, 1, 10, 80, 120, 600, 5000] {
        let left = Duration::from_millis(left);
        let (until, wait) = window(left, DIRECT_BUDGET);
        assert!(wait <= left, "{left:?}");
        assert!(until <= left && until <= DIRECT_BUDGET, "{left:?}");
    }
}

#[tokio::test]
async fn direct_reading_starts_after_matching_the_cli_and_then_skips_it() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    let mux = cli.mux(ROOMY);
    let first = mux.list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (1, 1), "a primeira leitura confere o direto contra o CLI; {} servidor {}", mux.why(), a.errors());
    let second = mux.list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (1, 2), "conferido, o CLI não é aberto; {} servidor {}", mux.why(), a.errors());
    assert_eq!(first, second);
    assert_eq!(second[0].session, "a");
}

#[tokio::test]
async fn a_short_lived_mux_reuses_the_confirmation_of_the_same_program_and_folder() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!(cli.calls(), 1);
    // Quem cria um Mux por pedido (retomar sessão) não paga a conferência de novo.
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (1, 2));
}

#[tokio::test]
async fn the_two_line_version_the_real_psmux_prints_is_recognized() {
    let real = V338.replacen(" psmux", "\npsmux", 1);
    let cli = FakeCli::new(&real);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    let mux = cli.mux(ROOMY);
    for _ in 0..2 { mux.list_panes().await.unwrap(); }
    assert_eq!((cli.calls(), cli.reads()), (1, 2));
}

#[tokio::test]
async fn a_version_below_the_minimum_never_connects() {
    let cli = FakeCli::new(UNKNOWN);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    let mux = cli.mux(ROOMY);
    for _ in 0..2 { mux.list_panes().await.unwrap(); }
    assert_eq!((cli.calls(), a.conns()), (2, 0));
}

#[tokio::test]
async fn a_new_or_recreated_server_needs_a_new_comparison() {
    let cli = FakeCli::new(V338);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    let mux = cli.mux(ROOMY);
    mux.list_panes().await.unwrap();
    mux.list_panes().await.unwrap();
    assert_eq!(cli.calls(), 1, "{} servidor {}", mux.why(), a.errors());
    let b = FakeServer::start("kb", LINE_B.into());
    b.register(&cli.data, "b", "kb");
    // O psmux lista na ordem da pasta, que o tmpfs devolve ao contrário da criação.
    let listed: String = std::fs::read_dir(&cli.data).unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok()?.strip_suffix(".port").map(str::to_owned))
        .map(|base| if base == "a" { LINE_A } else { LINE_B }).collect();
    cli.lists(&listed);
    let both = mux.list_panes().await.unwrap();
    assert_eq!(both.len(), 2);
    assert_eq!(cli.calls(), 2, "servidor novo não herda a conferência antiga");
    mux.list_panes().await.unwrap();
    assert_eq!(cli.calls(), 2, "{} servidores {} {}", mux.why(), a.errors(), b.errors());
    // Mesmo nome, outra porta e outra chave: outra vida.
    let b2 = FakeServer::start("kb2", LINE_B.into());
    b2.register(&cli.data, "b", "kb2");
    mux.list_panes().await.unwrap();
    assert_eq!(cli.calls(), 3);
}

#[tokio::test]
async fn a_mismatch_keeps_the_cli_and_gives_up_after_three_tries() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_B.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    let mux = cli.mux(ROOMY);
    for _ in 0..4 { assert_eq!(mux.list_panes().await.unwrap()[0].session, "a"); }
    assert_eq!((cli.calls(), cli.reads()), (4, 3));
}

#[tokio::test]
async fn no_sessions_is_the_cli_answer_and_does_not_disable_direct_reading() {
    let cli = FakeCli::new(V340);
    let mux = cli.mux(ROOMY);
    for _ in 0..4 { assert_eq!(mux.list_panes().await.unwrap(), Vec::new()); }
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    mux.list_panes().await.unwrap();
    mux.list_panes().await.unwrap();
    assert_eq!(cli.reads(), 2, "sem sessão não é falha da leitura direta; {} servidor {}", mux.why(), a.errors());
    assert_eq!(cli.calls(), 5, "{} servidor {}", mux.why(), a.errors());
}

#[tokio::test]
async fn a_failing_server_falls_back_to_the_cli_within_the_deadline() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    // A leitura direta tem 200 ms; o CLI, o resto do prazo. Passar do prazo seria `mux_timeout`, não a lista.
    let mux = Mux::with_direct(&cli.path, ROOMY, cli.data.clone()).direct_budget(Duration::from_millis(200));
    mux.list_panes().await.unwrap();
    a.go_silent();
    let panes = mux.list_panes().await.unwrap();
    assert_eq!((panes[0].session.as_str(), cli.calls()), ("a", 2), "o pedido cai no CLI");
    assert!(MISSES.lock().unwrap().iter().any(|(d, c)| *d == cli.data && *c == "psmux_direct_timeout"), "{}", mux.why());
}

#[test]
fn the_version_band_is_a_closed_list() {
    assert_eq!(PsmuxVersion::of(None), PsmuxVersion::Unreadable);
    assert_eq!(PsmuxVersion::of(Some("tmux 3.3a")), PsmuxVersion::Unreadable, "sem a versão do psmux");
    assert_eq!(PsmuxVersion::of(Some(UNKNOWN)), PsmuxVersion::BelowMin);
    assert_eq!(PsmuxVersion::of(Some(V338)), PsmuxVersion::MinOrNewer);
    assert_eq!(PsmuxVersion::of(Some(V340)).as_str(), "min_or_newer");
}

#[test]
fn the_wait_after_each_fall_grows_up_to_thirty_minutes() {
    let waits: Vec<u64> = (1..=6).map(|n| off_wait(STAMP_CHECK, n, true).as_secs()).collect();
    assert_eq!(waits, [30, 60, 300, 1800, 1800, 1800]);
    assert_eq!(off_wait(STAMP_CHECK, 9, false).as_secs(), 30, "versão recusada só reconfere o executável");
}

#[tokio::test]
async fn the_version_is_read_again_only_when_the_executable_changes() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    for _ in 0..3 { cli.eager(ROOMY).list_panes().await.unwrap(); }
    assert_eq!((cli.probes(), cli.reads()), (1, 4), "reconferir a lista não roda o -V; {} servidor {}", cli.mux(ROOMY).why(), a.errors());
    cli.reports(V338);
    cli.eager(ROOMY).list_panes().await.unwrap();
    assert_eq!(cli.probes(), 2, "executável trocado lê a versão de novo");
}

#[tokio::test]
async fn a_refused_version_is_not_probed_again_and_goes_to_the_diary_once() {
    let cli = FakeCli::new(UNKNOWN);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    for _ in 0..4 { cli.eager(ROOMY).list_panes().await.unwrap(); }
    assert_eq!((cli.probes(), cli.calls(), a.conns()), (1, 4, 0));
    assert_eq!(cli.diary(), [DirectOff { cause: "psmux_direct_version", version: PsmuxVersion::BelowMin, mismatch: None }]);
}

#[tokio::test]
async fn a_repeated_mismatch_waits_longer_and_goes_to_the_diary_once_until_it_matches() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_B.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    for _ in 0..6 { cli.eager(ROOMY).list_panes().await.unwrap(); }
    assert_eq!((cli.strikes(), cli.reads()), (2, 6), "{}", cli.mux(ROOMY).why());
    // A segunda queda espera dois intervalos: com o intervalo normal, nada é tentado.
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads()), (7, 6));
    assert_eq!(cli.diary(), [DirectOff { cause: "psmux_direct_mismatch", version: PsmuxVersion::MinOrNewer, mismatch: Some(MismatchKind::FieldDiff) }]);
    a.replies(LINE_A);
    cli.eager(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.strikes(), cli.probes()), (0, 1), "conferido zera a espera, sem rodar o -V de novo");
}

#[test]
fn mismatch_classifier_distinguishes_every_divergence_without_raw_text() {
    assert_eq!(classify_mismatch(false, false, LINE_A, LINE_A.as_bytes()), MismatchKind::CliFailed);
    assert_eq!(classify_mismatch(true, true, LINE_A, LINE_A.as_bytes()), MismatchKind::EmptyServers);
    assert_eq!(classify_mismatch(true, false, LINE_A, &[0xff, 0xfe]), MismatchKind::NonUtf8);
    assert_eq!(classify_mismatch(true, false, &format!("{LINE_A}\n"), format!("{LINE_A}\r\n").as_bytes()), MismatchKind::Crlf);
    assert_eq!(classify_mismatch(true, false, LINE_A, format!("{LINE_A}\n").as_bytes()), MismatchKind::TrailingNewline);
    assert_eq!(classify_mismatch(true, false, &format!("{LINE_A}\n{LINE_B}\n"), format!("{LINE_A}\n").as_bytes()), MismatchKind::LineCount);
    assert_eq!(classify_mismatch(true, false, &format!("{LINE_A}\n{LINE_B}\n"), format!("{LINE_B}\n{LINE_A}\n").as_bytes()), MismatchKind::Order);
    assert_eq!(classify_mismatch(true, false, &format!("{LINE_A}\n"), format!("{LINE_B}\n").as_bytes()), MismatchKind::FieldDiff);
    assert_eq!(classify_mismatch(true, false, "lixo\n", b"lixo\n"), MismatchKind::FieldDiff, "texto idêntico inválido não é diferença de CRLF");
}

#[tokio::test]
async fn direct_verification_accepts_reordered_lines_crlf_and_transient_pane_changes() {
    let cli = FakeCli::new(V338);
    let direct_a = "a\t1\t7\tC:\\repo\\sub\t%1\t\tcodex\t5\t0\t0\t0\n";
    let direct_b = "b\t0\t8\tC:\\other\\dir\t%1\t\tclaude\t6\t0\t0\t0\n";
    let cli_out = "b\t1\t8\tC:\\other\t%1\t\tclaude\t6\t0\t0\t0\r\n\
                   a\t0\t7\tC:\\repo\t%1\t\tcodex\t5\t0\t0\t0\r\n";
    let a = FakeServer::start("ka", direct_a.into());
    let b = FakeServer::start("kb", direct_b.into());
    a.register(&cli.data, "a", "ka");
    b.register(&cli.data, "b", "kb");
    cli.lists(cli_out);
    let mux = cli.mux(ROOMY);
    let first = mux.list_panes().await.unwrap();
    assert_eq!(first.len(), 2);
    let second = mux.list_panes().await.unwrap();
    assert_eq!(second.len(), 2);
    assert_eq!((cli.calls(), cli.reads()), (1, 2), "ordem, CRLF e estado transitório não derrubam o direto; {}", mux.why());
}

#[test]
fn structural_comparison_rejects_broken_format_or_divergent_panes() {
    let cli = "a\t1\t7\tC:\\repo\t%1\t\tcodex\t5\t0\t0\t0\r\n";
    assert!(listings_match("a\t0\t7\tC:\\repo\\sub\t%1\t\tcodex\t5\t0\t0\t1\n", cli));
    // Rejeita campos sem expansão, cwd vazio contra caminho válido, colunas faltando e identidade divergente.
    for broken in [
        "",
        "a\t1\t7\t\t%1\t\tcodex\t5\t0\t0\t0\n",
        "a\t1\t7\t#{pane_current_path}\t%1\t\tcodex\t5\t0\t0\t0\n",
        "a\t#{pane_active}\t7\tC:\\repo\t%1\t\tcodex\t5\t0\t0\t0\n",
        "a\t1\t7\tC:\\repo\t%1\t#{@cp_hidden}\tcodex\t5\t0\t0\t0\n",
        "a\t1\t7\tC:\\repo\t%1\t\t#{CP_PROVIDER}\t5\t0\t0\t0\n",
        "a\t1\t7\tC:\\repo\t%1\n",
        "a\t1\t99\tC:\\repo\t%1\t\tcodex\t5\t0\t0\t0\n",
        "a\t1\t7\tC:\\repo\t%1\t\tcodex\t5\t0\t1\t0\n",
        "a\t1\t7\tC:\\repo\t%1\t\tcodex\t5\t0\t0\t0\nlixo\n",
        "a\t1\t7\tC:\\repo\u{fffd}\t%1\t\tcodex\t5\t0\t0\t0\n",
    ] {
        assert!(!listings_match(broken, cli), "não deveria aceitar {broken:?}");
    }
    // Pane morto sem pid/session_created no CLI não pode aceitar variável sem expansão ou lixo no direto.
    let dead_cli = "a\t1\t\t\t%1\t\t\t0\t0\t0\t1\n";
    assert!(listings_match("a\t1\t\t\t%1\t\t\t0\t0\t0\t1\r\n", dead_cli));
    for broken in [
        "a\t1\t#{pane_pid}\t\t%1\t\t\t0\t0\t0\t1\n",
        "a\t1\t\t\t%1\t\t\t#{session_created}\t0\t0\t1\n",
        "a\t1\t\t\t%1\t\t\t\t0\t0\t1\n",
    ] {
        assert!(!listings_match(broken, dead_cli), "não deveria aceitar {broken:?}");
    }
}

#[test]
fn the_version_window_leaves_half_the_deadline_for_the_cli() {
    assert!(VERSION_BUDGET > DIRECT_BUDGET, "sonda única de -V precisa de orçamento maior que o caminho quente");
    for left_ms in [0u64, 1, 100, 1000, 5000, 20000] {
        let left = Duration::from_millis(left_ms);
        let probe = version_window(left, VERSION_BUDGET);
        assert!(probe <= VERSION_BUDGET && probe <= left / 2, "{left:?} -> {probe:?}");
    }
    assert_eq!(version_window(Duration::from_secs(5), VERSION_BUDGET), Duration::from_secs(2));
}

#[tokio::test]
async fn version_probe_uses_version_budget_independently_of_direct_budget() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    // Mesmo com orçamento direto apertado, `-V` usa o orçamento próprio e fica em cache para as próximas.
    let probe_only = Mux::with_direct(&cli.path, ROOMY, cli.data.clone())
        .direct_budget(Duration::ZERO)
        .version_budget(Duration::from_secs(5));
    probe_only.list_panes().await.unwrap();
    assert_eq!(cli.probes(), 1, "sonda -V deve rodar mesmo com direct_budget zero");
    assert!(cli.diary().is_empty(), "não deve falhar com psmux_direct_version_unread");
    cli.mux(ROOMY).list_panes().await.unwrap();
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.probes(), cli.calls(), cli.reads()), (1, 2, 2), "versão ficou em cache e o direto assumiu");
}

#[tokio::test]
async fn stamp_check_skips_cli_when_binary_is_unchanged_and_rechecks_when_replaced() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_A.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads(), cli.probes()), (1, 1, 1));
    // Conferência leve do executável sem vencer `REVALIDATE`: binário igual não abre o CLI nem `-V`.
    cli.mux(ROOMY).stamp_check(Duration::ZERO).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads(), cli.probes()), (1, 2, 1), "binário igual segue direto sem abrir CLI");
    // Binário trocado para versão abaixo da mínima é detectado antes do fim de `REVALIDATE`.
    cli.reports(UNKNOWN);
    cli.mux(ROOMY).stamp_check(Duration::ZERO).list_panes().await.unwrap();
    assert_eq!((cli.calls(), cli.reads(), cli.probes()), (2, 2, 2), "binário trocado força nova conferência de -V e volta ao CLI");
}

#[test]
fn tab_in_cwd_still_parses_and_compares_trailing_provider_and_dead_fields() {
    let cli = "a\t1\t7\tC:\\dir\tsub\t%1\t\tcodex\t5\t0\t0\t0\n";
    let (panes, dropped) = parse_list_panes(cli);
    assert_eq!(dropped, 0);
    assert_eq!(panes[0].cwd, "C:\\dir\tsub");
    assert_eq!(panes[0].pane_id, "%1");
    assert_eq!(panes[0].provider.as_deref(), Some("codex"));
    assert_eq!((panes[0].window_index, panes[0].pane_index, panes[0].dead), (Some(0), Some(0), false));
    assert!(listings_match("a\t1\t7\tC:\\dir\tsub\t%1\t\tcodex\t5\t0\t0\t0\r\n", cli));
    // Divergência em `provider` ou `dead` malformado precisa falhar mesmo com tab no cwd.
    assert!(!listings_match("a\t1\t7\tC:\\dir\tsub\t%1\t\tclaude\t5\t0\t0\t0\n", cli));
    assert!(!listings_match("a\t1\t7\tC:\\dir\tsub\t%1\t\tcodex\t5\t0\t0\t#{pane_dead}\n", cli));
}

#[tokio::test]
async fn binary_replaced_while_trying_reprobes_version_instead_of_trusting_new_stamp() {
    let cli = FakeCli::new(V340);
    let a = FakeServer::start("ka", LINE_B.into());
    a.register(&cli.data, "a", "ka");
    cli.lists(LINE_A);
    // 1ª tentativa dá mismatch -> portão entra em `Trying(1)`.
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!((cli.probes(), cli.calls(), cli.reads()), (1, 1, 1));
    // Executável é trocado para versão abaixo do mínimo antes de a 2ª tentativa bater.
    cli.reports(UNKNOWN);
    a.replies(LINE_A);
    cli.mux(ROOMY).list_panes().await.unwrap();
    cli.mux(ROOMY).list_panes().await.unwrap();
    assert_eq!(
        (cli.probes(), cli.calls(), cli.reads()),
        (2, 3, 1),
        "troca durante Trying precisa resondar -V e desligar o direto; {}",
        cli.mux(ROOMY).why()
    );
}
