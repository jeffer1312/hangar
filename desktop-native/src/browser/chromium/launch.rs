//! Acha o Chromium da máquina e o sobe sem janela, falando CDP por pipe (fd 3 e 4), sem porta de depuração.
use std::{
    env,
    fs::File,
    io::{self, PipeReader, PipeWriter},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
};

/// Ordem de busca: o pedido explícito, o baixado pelo instalador (`chrome-headless-shell`) e o do sistema. O Chrome
/// completo vem antes só quando a pessoa pede nas configurações: o gerenciador de senhas dele prende a entrada do site
/// depois do primeiro login enviado, e o shell não tem essa parte.
const SYSTEM: [&str; 4] = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser"];

/// Achado uma vez por processo e por escolha: roda a cada desenho do menu do painel. A troca vale para o próximo
/// Chromium que subir.
pub fn find() -> Result<&'static Path, String> {
    let look = crate::appearance::get();
    if look.ardia_browser && env::var_os("HANGAR_CHROMIUM").is_none() {
        static ARDIA: OnceLock<PathBuf> = OnceLock::new();
        if let Some(cached) = ARDIA.get() {
            return Ok(cached.as_path());
        }
        if let Some(found) = find_ardia_bin() {
            return Ok(ARDIA.get_or_init(|| found).as_path());
        }
    }
    find_for(look.full_chrome)
}

/// Motor do painel: quando o Ardia (Beta) está ligado e instalado, usa o binário Chromium dele (PDF inline e
/// Chromium atual); sem `HANGAR_CHROMIUM` explícito, cai no motor escolhido nas Configurações › Geral.
pub fn find_panel() -> Result<PathBuf, String> {
    let look = crate::appearance::get();
    if look.ardia_browser && env::var_os("HANGAR_CHROMIUM").is_none() {
        if let Some(bin) = find_ardia_bin() {
            return Ok(bin);
        }
    }
    find_for(look.full_chrome).map(Path::to_path_buf)
}

/// Procura o binário Chromium do Ardia instalado pelo Hangar ou pelo sistema/usuário (sem cache negativo:
/// instalar o Ardia no Beta já funciona na próxima abertura do painel sem reiniciar o app).
pub fn find_ardia_bin() -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    find_ardia_in(home.as_deref(), &[Path::new("/usr/lib/ardia/ardia"), Path::new("/opt/ardia/ardia")])
}

fn find_ardia_in(home: Option<&Path>, system: &[&Path]) -> Option<PathBuf> {
    if let Some(home) = home {
        let managed = home.join(".hangar/ardia/current/ardia");
        if usable(&managed) { return Some(managed); }
    }
    for bin in system {
        if usable(bin) { return Some(bin.to_path_buf()); }
    }
    if let Some(home) = home {
        for rel in [".local/lib/ardia/ardia", ".local/share/ardia/ardia"] {
            let bin = home.join(rel);
            if usable(&bin) { return Some(bin); }
        }
    }
    None
}

/// Com `full = false` (padrão ou `Kind::Pages`), prefere o `chrome-headless-shell` baixado mesmo quando a configuração
/// pede o Chrome completo para o painel.
pub fn find_for(full: bool) -> Result<&'static Path, String> {
    static FOUND: [OnceLock<Result<PathBuf, String>>; 2] = [OnceLock::new(), OnceLock::new()];
    FOUND[full as usize].get_or_init(|| {
        let found = search(env::var_os("HANGAR_CHROMIUM").map(PathBuf::from), downloaded(), env::var_os("PATH"), full);
        // Sem o shell baixado o Chrome completo entra no lugar, com o gerenciador de senhas que prende o login: fica no
        // diário qual motor está em uso e por quê. Vale até o app reiniciar.
        match &found {
            Ok(bin) if !full && !is_shell(bin) => eprintln!("[nav] motor: {} (chrome-headless-shell ausente em {}; rode scripts/install-chromium.sh)",
                bin.display(), downloaded().map_or_else(|| "?".into(), |d| d.display().to_string())),
            Ok(bin) => eprintln!("[nav] motor: {}", bin.display()),
            Err(e) => eprintln!("[nav] motor: nenhum ({e})"),
        }
        found
    }).as_ref().map(PathBuf::as_path).map_err(Clone::clone)
}

fn downloaded() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("HOME")?).join(".hangar/native/chromium/chrome-headless-shell"))
}

fn search(explicit: Option<PathBuf>, downloaded: Option<PathBuf>, path: Option<std::ffi::OsString>, full: bool) -> Result<PathBuf, String> {
    if let Some(bin) = explicit {
        return usable(&bin).then_some(bin.clone()).ok_or_else(|| format!("HANGAR_CHROMIUM aponta para {}, que nao e um executavel", bin.display()));
    }
    let downloaded = downloaded.filter(|b| usable(b));
    if !full && let Some(bin) = downloaded.clone() { return Ok(bin); }
    let dirs: Vec<PathBuf> = path.map(|p| env::split_paths(&p).collect()).unwrap_or_default();
    for name in SYSTEM {
        for dir in &dirs {
            let bin = dir.join(name);
            if usable(&bin) && !snap(&bin) { return Ok(bin); }
        }
    }
    if let Some(bin) = downloaded { return Ok(bin); }
    Err("nenhum Chrome ou Chromium encontrado (instale o google-chrome ou o chromium, ou rode scripts/install-native.sh)".into())
}

/// O Chromium do snap roda confinado e não lê o perfil em pasta oculta da home (`~/.config`): vale como ausente.
/// Ele aparece como link para `/snap/...` ou para o `snap`, ou como script em `/usr/bin` que chama o `/snap/bin`.
fn snap(bin: &Path) -> bool {
    let real = std::fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf());
    if real.starts_with("/snap/") || real.file_name().is_some_and(|n| n == "snap") { return true; }
    let mut head = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::Read::take(match File::open(&real) { Ok(f) => f, Err(_) => return false }, 4096), &mut head);
    head.starts_with(b"#!") && head.windows(6).any(|w| w == b"/snap/")
}

pub(super) fn usable(bin: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(bin).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// O `chrome-headless-shell` já é sem janela; o Chrome completo precisa pedir.
pub(super) fn is_shell(bin: &Path) -> bool {
    bin.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains("headless-shell") || n.contains("headless_shell"))
}

/// O executável do Ardia se chama `ardia` em toda instalação (`find_ardia_in`), também quando vem do `HANGAR_CHROMIUM`.
pub(super) fn is_ardia(bin: &Path) -> bool { bin.file_name().is_some_and(|n| n == "ardia") }

/// Escala válida para `--force-device-scale-factor`, quantizada em centésimos para evitar ruído de ponto flutuante.
pub fn valid_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0. { (scale.clamp(0.5, 4.0) * 100.).round() / 100. } else { 1. }
}

fn scale_arg(scale: f32) -> String {
    let s = valid_scale(scale);
    if (s - s.round()).abs() < 0.005 { format!("{}", s.round() as u32) }
    else { format!("{s:.2}").trim_end_matches('0').trim_end_matches('.').to_owned() }
}

/// `scale`: a escala de todo quadro do processo. A densidade emulada por alvo (`setDeviceMetricsOverride`) muda o
/// `devicePixelRatio` da página, mas o screencast continua saindo nesta.
/// `keep_background_active`: mantém timers e renderers acordados em segundo plano (necessário para o painel que o agente
/// dirige fora da tela; dispensável nos cartões `html_render`).
pub fn args(bin: &Path, profile: &Path, scale: f32, keep_background_active: bool) -> Vec<String> {
    let mut args = vec![
        "--remote-debugging-pipe".into(),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        // Escala fixa do processo: páginas usam a escala da janela (1:1 sem bilinear); painel fica em 1.
        format!("--force-device-scale-factor={}", scale_arg(scale)),
        // Desativa serviços de fundo do Chrome que consomem RAM sem afetar cookies, login ou sites.
        "--disable-component-update".into(),
        "--disable-background-networking".into(),
        "--disable-sync".into(),
        "--metrics-recording-only".into(),
        "--no-pings".into(),
        // Cookies cifrados com a chave fixa nos dois motores: pelo chaveiro do sistema cada um usa uma chave, e trocar de
        // motor nas configurações deslogaria tudo.
        "--password-store=basic".into(),
        // `navigator.webdriver` ligado faz o Google recusar o login ("navegador pode não ser seguro").
        "--disable-blink-features=AutomationControlled".into(),
        // O diálogo nativo do FedCM não existe no headless; desativado, o login segue pelo fluxo web normal.
        "--disable-features=FedCm".into(),
        // Ambiente de teste local (túnel da VM em https://localhost) usa certificado autoassinado. Só localhost:
        // site de fora continua exigindo certificado válido.
        "--allow-insecure-localhost".into(),
    ];
    if keep_background_active {
        // Sem isto a página do agente, que ninguém está olhando, para de rodar timers e de pintar.
        args.push("--disable-background-timer-throttling".into());
        args.push("--disable-renderer-backgrounding".into());
        args.push("--disable-backgrounding-occluded-windows".into());
    }
    if !is_shell(bin) { args.insert(0, "--headless".into()); }
    args
}

/// O que o processo do assistente próprio tem a mais: a conversa abre pelo atalho, sem clique na página, e o microfone. O
/// `chrome-headless-shell` recusa o microfone mesmo com a permissão dada pelo CDP, e a opção que o abre vale para toda
/// página: nele quem prende o microfone à origem configurada é o `mic_guard`. Os outros motores seguem a permissão.
fn assistant_args(bin: &Path) -> Vec<&'static str> {
    let mut args = vec!["--autoplay-policy=no-user-gesture-required"];
    if is_shell(bin) { args.push("--use-fake-ui-for-media-stream"); }
    args
}

/// O Chromium lê de `writer` (fd 3 dele) e escreve em `reader` (fd 4 dele).
pub struct Launched {
    pub child: Child,
    pub reader: PipeReader,
    pub writer: PipeWriter,
}

pub fn spawn(bin: &Path, profile: &Path, scale: f32, keep_background_active: bool, assistant: bool) -> io::Result<Launched> {
    // O perfil guarda cookies e sessões logadas: só o dono entra.
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(profile)?;
        std::fs::set_permissions(profile, std::fs::Permissions::from_mode(0o700))?;
    }
    let (their_in, writer) = io::pipe()?;
    let (reader, their_out) = io::pipe()?;
    let (fd_in, fd_out) = (their_in.as_raw_fd(), their_out.as_raw_fd());
    let mut command = Command::new(bin);
    if super::fluid::is(bin) { command.args(super::fluid::args(profile, &scale_arg(scale))); }
    else { command.args(args(bin, profile, scale, keep_background_active)).args(if assistant { assistant_args(bin) } else { Vec::new() }); }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log_file());
    // SAFETY: só chamadas async-signal-safe entre o fork e o exec.
    unsafe {
        command.pre_exec(move || {
            // Copia para longe antes: uma das pontas pode já ser o fd 3 ou 4.
            let a = libc::fcntl(fd_in, libc::F_DUPFD, 10);
            let b = libc::fcntl(fd_out, libc::F_DUPFD, 10);
            if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 { return Err(io::Error::last_os_error()); }
            // App que morre sem fechar leva o Chromium junto.
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let child = command.spawn()?;
    drop((their_in, their_out));
    Ok(Launched { child, reader, writer })
}

/// A saída do Chromium vai para o diário do app, não para o terminal de quem o abriu.
fn log_file() -> Stdio {
    log_path().and_then(|path| File::options().create(true).append(true).open(path).ok()).map_or_else(Stdio::null, Stdio::from)
}

pub fn log_path() -> Option<PathBuf> { crate::appearance::dir().map(|dir| dir.join("chromium.log")) }

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join(name);
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    #[test]
    fn search_prefers_explicit_then_downloaded_then_system_unless_full_chrome_is_asked() {
        let dir = std::env::temp_dir().join(format!("hangar-chromium-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let system = exe(&dir, "chromium");
        let shell = exe(&dir, "chrome-headless-shell");
        let path = Some(dir.clone().into_os_string());
        assert_eq!(search(None, None, path.clone(), false), Ok(system.clone()));
        assert_eq!(search(None, Some(shell.clone()), path.clone(), false), Ok(shell.clone()));
        assert_eq!(search(None, Some(shell.clone()), path.clone(), true), Ok(system.clone()));
        assert_eq!(search(None, Some(shell.clone()), None, true), Ok(shell.clone()));
        assert_eq!(search(None, Some(dir.join("nada")), path.clone(), false), Ok(system.clone()));
        assert_eq!(search(Some(shell.clone()), None, path.clone(), true), Ok(shell.clone()));
        assert!(search(Some(dir.join("nada")), None, path, false).is_err());
        assert!(search(None, Some(dir.join("nada")), None, false).is_err());
        // O wrapper do Ubuntu em /usr/bin, que só chama o snap, não conta: cai no baixado.
        std::fs::write(&system, "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n").unwrap();
        assert!(search(None, None, Some(dir.clone().into_os_string()), true).is_err());
        assert_eq!(search(None, Some(shell.clone()), Some(dir.clone().into_os_string()), true), Ok(shell.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ardia_bin_prefers_managed_then_system_then_user_and_gets_headless_flag() {
        let dir = std::env::temp_dir().join(format!("hangar-ardia-{}", std::process::id()));
        let home = dir.join("home");
        let sys = dir.join("usr/lib/ardia");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&sys).unwrap();
        assert_eq!(find_ardia_in(Some(&home), &[&sys.join("ardia")]), None);
        let sys_bin = exe(&sys, "ardia");
        assert_eq!(find_ardia_in(Some(&home), &[&sys_bin]), Some(sys_bin.clone()));
        assert_eq!(args(&sys_bin, Path::new("/p"), 1.0, true)[0], "--headless");
        let managed_dir = home.join(".hangar/ardia/current");
        std::fs::create_dir_all(&managed_dir).unwrap();
        let managed_bin = exe(&managed_dir, "ardia");
        assert_eq!(find_ardia_in(Some(&home), &[&sys_bin]), Some(managed_bin));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_shell_opens_the_microphone_by_flag() {
        let flag = "--use-fake-ui-for-media-stream";
        assert!(assistant_args(Path::new("/x/chrome-headless-shell")).contains(&flag));
        assert!(!assistant_args(Path::new("/usr/lib/ardia/ardia")).contains(&flag));
        assert!(!args(Path::new("/x/chrome-headless-shell"), Path::new("/p"), 1.0, true).iter().any(|a| a == flag), "o painel nunca a leva");
    }

    #[test]
    fn only_the_full_chrome_asks_for_headless() {
        let profile = Path::new("/p");
        assert_eq!(args(Path::new("/usr/bin/google-chrome-stable"), profile, 1.0, true)[0], "--headless");
        let panel = args(Path::new("/x/chrome-headless-shell"), profile, 1.0, true);
        assert!(!panel.contains(&"--headless".to_string()));
        assert!(panel.contains(&"--force-device-scale-factor=1".to_string()));
        assert!(panel.contains(&"--password-store=basic".to_string()));
        assert!(panel.contains(&"--disable-blink-features=AutomationControlled".to_string()));
        assert!(panel.contains(&"--disable-features=FedCm".to_string()));
        assert!(panel.contains(&"--allow-insecure-localhost".to_string()));
        assert!(!panel.iter().any(|a| a == "--ignore-certificate-errors"));
        for flag in ["--disable-component-update", "--disable-background-networking", "--disable-sync", "--metrics-recording-only", "--no-pings"] {
            assert!(panel.iter().any(|a| a == flag), "flag segura ausente no painel: {flag}");
        }
        for flag in ["--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows"] {
            assert!(panel.iter().any(|a| a == flag), "painel mantém segundo plano ativo: {flag}");
        }
        let pages = args(Path::new("/x/chrome-headless-shell"), profile, 1.25, false);
        assert!(pages.contains(&"--force-device-scale-factor=1.25".to_string()));
        assert!(args(Path::new("/x/chrome-headless-shell"), profile, 1.5, false).contains(&"--force-device-scale-factor=1.5".to_string()));
        assert!(args(Path::new("/x/chrome-headless-shell"), profile, f32::NAN, false).contains(&"--force-device-scale-factor=1".to_string()));
        assert!(args(Path::new("/x/chrome-headless-shell"), profile, 8.0, false).contains(&"--force-device-scale-factor=4".to_string()));
        for flag in ["--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows"] {
            assert!(!pages.iter().any(|a| a == flag), "páginas não mantêm segundo plano ativo: {flag}");
        }
    }
}
