//! Transmissão da janela de login: mostra e opera o Chrome normal pela tela do sistema. O Chrome não
//! recebe ligação remota, porque ele a recusa no perfil que a pessoa usa no dia a dia.
use serde::Deserialize;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeskWindow {
    pub id: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Identificador para capturar só esta janela, mesmo coberta; sem ele, a captura é por área da tela.
    pub capture_id: Option<String>,
}

/// A página de autorização só liga o botão um tempo depois de a janela ganhar foco: clique antes disso
/// não faz nada, sem aviso.
#[cfg(any(target_os = "linux", windows))]
const FOCUS_SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);
/// A barra de endereço pega o foco depois do atalho; o texto antes disso iria para a página.
#[cfg(any(target_os = "linux", windows))]
const ADDRESS_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// Só as teclas de navegar e editar: atalho do sistema alcançaria o resto da máquina.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum DeskKey {
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "RawInput")]
pub enum DeskInput {
    /// Apertar e soltar juntos: soltar depois deixaria o botão preso se o fim não chegasse.
    Click { x: f64, y: f64 },
    Wheel { x: f64, y: f64, down: bool },
    Key { key: DeskKey },
    Text { text: String },
    Back,
}

/// Struct comum, não enum com `tag`: com o `arbitrary_precision` do crate, o enum etiquetado recusa
/// coordenada com casa decimal, que é o que os clientes mandam.
#[derive(Deserialize)]
struct RawInput {
    t: String,
    x: Option<f64>,
    y: Option<f64>,
    down: Option<bool>,
    key: Option<DeskKey>,
    text: Option<String>,
}

impl TryFrom<RawInput> for DeskInput {
    type Error = &'static str;

    fn try_from(raw: RawInput) -> Result<Self, Self::Error> {
        let RawInput { t, x, y, down, key, text } = raw;
        let point = x.zip(y);
        match t.as_str() {
            "click" => point.map(|(x, y)| Self::Click { x, y }),
            "wheel" => point.zip(down).map(|((x, y), down)| Self::Wheel { x, y, down }),
            "key" => key.map(|key| Self::Key { key }),
            "text" => text.map(|text| Self::Text { text }),
            "back" => Some(Self::Back),
            _ => None,
        }
        .ok_or("entrada da janela do login inválida")
    }
}

/// Bloqueia: quem chama faz fora da thread do runtime.
pub trait Desk: Send + Sync {
    /// `None` = a lista não veio agora, o que não quer dizer que a janela fechou.
    fn windows(&self) -> Option<Vec<DeskWindow>>;
    fn present(&self, window: &DeskWindow);
    fn capture(&self, window: &DeskWindow) -> Option<Vec<u8>>;
    /// Falso quando o sistema não entrega entrada: sessão desconectada do Windows.
    fn can_input(&self) -> bool;
    /// Falso quando a entrada não chegou: sem foco, nunca vai para a janela que está na frente.
    fn input(&self, window: &DeskWindow, input: &DeskInput) -> bool;
    fn close(&self, window: &DeskWindow);
    /// Digita o endereço na barra da janela e abre. Fora da lista de teclas dos clientes: só o
    /// servidor pede, com o link do login.
    fn navigate(&self, window: &DeskWindow, url: &str) -> bool;
    /// Reativa a sessão desconectada. Deixa o desktop aberto na tela física, por isso só a pedido.
    fn activate(&self) -> bool {
        false
    }
}

/// Coordenada da imagem para a tela, sem nunca sair da janela do login.
pub fn window_point(window: &DeskWindow, x: f64, y: f64) -> (i32, i32) {
    let inside = |value: f64, size: i32| {
        let value = if value.is_finite() { value } else { 0.0 };
        value.clamp(0.0, f64::from((size - 1).max(0))).round() as i32
    };
    (window.x + inside(x, window.w), window.y + inside(y, window.h))
}

pub fn detect() -> Option<Arc<dyn Desk>> {
    #[cfg(target_os = "linux")]
    return hyprland::detect();
    #[cfg(windows)]
    return Some(Arc::new(windows_desk::WindowsDesk));
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

#[cfg(target_os = "linux")]
mod hyprland {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Output, Stdio};

    pub struct HyprDesk {
        env: Vec<(String, String)>,
    }

    #[derive(Deserialize)]
    struct Client {
        address: String,
        class: String,
        title: String,
        at: [i32; 2],
        size: [i32; 2],
        #[serde(default = "mapped_default")]
        mapped: bool,
        #[serde(default, rename = "stableId")]
        stable_id: Option<String>,
    }

    #[derive(Deserialize)]
    struct Active {
        #[serde(default)]
        address: String,
    }

    fn mapped_default() -> bool {
        true
    }

    pub fn chrome_windows(clients: &[u8]) -> Option<Vec<DeskWindow>> {
        let clients: Vec<Client> = serde_json::from_slice(clients).ok()?;
        Some(
            clients
                .into_iter()
                .filter(|client| client.mapped && client.class.to_lowercase().contains("chrome"))
                .map(|client| DeskWindow {
                    id: client.address,
                    title: client.title,
                    x: client.at[0],
                    y: client.at[1],
                    w: client.size[0],
                    h: client.size[1],
                    capture_id: client.stable_id,
                })
                .collect(),
        )
    }

    fn on_path(name: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
    }

    pub fn detect() -> Option<Arc<dyn Desk>> {
        if !["hyprctl", "grim", "wtype", "ydotool", "timeout"].into_iter().all(on_path) {
            return None;
        }
        let mut env = hangar_core::display_env::for_launch(|key| std::env::var(key).ok());
        let value = |env: &[(String, String)], key: &str| {
            env.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone()).or_else(|| std::env::var(key).ok())
        };
        value(&env, "HYPRLAND_INSTANCE_SIGNATURE")?;
        let socket = std::path::PathBuf::from(value(&env, "XDG_RUNTIME_DIR")?).join(".ydotool_socket");
        if !socket.exists() {
            return None;
        }
        env.push(("YDOTOOL_SOCKET".to_owned(), socket.to_string_lossy().into_owned()));
        Some(Arc::new(HyprDesk { env }))
    }

    /// O prazo da rota só encerra a espera: sem matar o comando travado, cada quadro deixaria outro para trás.
    pub fn run_limited(env: &[(String, String)], limit: &str, program: &str, args: &[&str]) -> Option<Output> {
        let output = Command::new("timeout").arg(limit).arg(program).args(args).envs(env.iter().map(|(key, value)| (key, value))).output().ok()?;
        output.status.success().then_some(output)
    }

    /// Pela entrada, não pelo argumento: senha na linha de comando fica à vista de todo processo da máquina.
    pub fn run_with_input(env: &[(String, String)], limit: &str, program: &str, args: &[&str], input: &str) -> bool {
        let spawned = Command::new("timeout").arg(limit).arg(program).args(args).envs(env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = spawned else { return false };
        let wrote = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(input.as_bytes()).is_ok());
        child.wait().is_ok_and(|status| status.success()) && wrote
    }

    impl HyprDesk {
        fn run(&self, program: &str, args: &[&str]) -> Option<Output> {
            run_limited(&self.env, "5", program, args)
        }

        /// Hyprland com configuração em Lua recusa o dispatcher clássico e só aceita a chamada `hl.dsp.*`.
        fn dispatch(&self, classic: &[&str], lua: &str) -> Option<Output> {
            self.run("hyprctl", &[&["dispatch"], classic].concat()).or_else(|| self.run("hyprctl", &["dispatch", lua]))
        }

        fn focus(&self, window: &DeskWindow) {
            let address = format!("address:{}", window.id);
            self.dispatch(&["focuswindow", &address], &format!(r#"hl.dsp.focus({{ window = "{address}" }})"#));
        }

        fn focused(&self, window: &DeskWindow) -> bool {
            self.run("hyprctl", &["activewindow", "-j"])
                .and_then(|out| serde_json::from_slice::<Active>(&out.stdout).ok())
                .is_some_and(|active| active.address == window.id)
        }

        fn ensure_focus(&self, window: &DeskWindow) -> bool {
            if self.focused(window) { return true; }
            self.focus(window);
            std::thread::sleep(FOCUS_SETTLE);
            self.focused(window)
        }
    }

    impl Desk for HyprDesk {
        fn windows(&self) -> Option<Vec<DeskWindow>> {
            chrome_windows(&self.run("hyprctl", &["clients", "-j"])?.stdout)
        }

        // Janela comum do desktop: flutuando, ela ficaria por cima de tudo e bloquearia quem está na máquina.
        fn present(&self, window: &DeskWindow) {
            self.focus(window);
        }

        // Só a própria janela: capturar por área mandaria o que estivesse na tela naquele retângulo.
        fn capture(&self, window: &DeskWindow) -> Option<Vec<u8>> {
            let id = window.capture_id.as_deref()?;
            self.run("grim", &["-T", id, "-t", "jpeg", "-q", "75", "-"]).map(|out| out.stdout)
        }

        fn can_input(&self) -> bool {
            true
        }

        fn input(&self, window: &DeskWindow, input: &DeskInput) -> bool {
            let pointer = |x: f64, y: f64| {
                let (x, y) = window_point(window, x, y);
                self.dispatch(&["movecursor", &x.to_string(), &y.to_string()], &format!("hl.dsp.cursor.move({{ x = {x}, y = {y} }})")).is_some()
            };
            // O clique é na tela: só agora a janela precisa estar na frente, e sem isso ele cairia em outra.
            let on_top = || {
                self.ensure_focus(window)
                    && self.dispatch(
                        &["alterzorder", &format!("top,address:{}", window.id)],
                        &format!(r#"hl.dsp.window.alter_zorder({{ mode = "top", window = "address:{}" }})"#, window.id),
                    ).is_some()
            };
            match input {
                DeskInput::Click { x, y } => on_top() && pointer(*x, *y) && self.run("ydotool", &["click", "0xC0"]).is_some(),
                DeskInput::Wheel { x, y, down } => {
                    on_top() && pointer(*x, *y) && self.run("ydotool", &["mousemove", "--wheel", "-x", "0", "-y", if *down { "-1" } else { "1" }]).is_some()
                }
                DeskInput::Key { key } => {
                    if !self.ensure_focus(window) { return false; }
                    let name = match key {
                        DeskKey::Enter => "Return",
                        DeskKey::Tab => "Tab",
                        DeskKey::Backspace => "BackSpace",
                        DeskKey::Delete => "Delete",
                        DeskKey::Escape => "Escape",
                        DeskKey::ArrowLeft => "Left",
                        DeskKey::ArrowRight => "Right",
                        DeskKey::ArrowUp => "Up",
                        DeskKey::ArrowDown => "Down",
                        DeskKey::Home => "Home",
                        DeskKey::End => "End",
                    };
                    self.run("wtype", &["-k", name]).is_some()
                }
                DeskInput::Text { text } => self.ensure_focus(window) && run_with_input(&self.env, "5", "wtype", &["-"], text),
                DeskInput::Back => self.ensure_focus(window) && self.run("wtype", &["-M", "alt", "-k", "Left", "-m", "alt"]).is_some(),
            }
        }

        fn close(&self, window: &DeskWindow) {
            let address = format!("address:{}", window.id);
            if self.dispatch(&["closewindow", &address], &format!(r#"hl.dsp.window.close({{ window = "{address}" }})"#)).is_none() {
                tracing::warn!(code = "login_view_close_failed", "a janela do login não fechou");
            }
        }

        fn navigate(&self, window: &DeskWindow, url: &str) -> bool {
            if !self.ensure_focus(window) || self.run("wtype", &["-M", "ctrl", "-k", "l", "-m", "ctrl"]).is_none() {
                return false;
            }
            std::thread::sleep(ADDRESS_SETTLE);
            run_with_input(&self.env, "5", "wtype", &["-"], url) && self.run("wtype", &["-k", "Return"]).is_some()
        }
    }
}

#[cfg(windows)]
mod windows_desk {
    use super::*;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, SelectObject,
        },
        Storage::Xps::PrintWindow,
        System::{
            RemoteDesktop::ProcessIdToSessionId,
            StationsAndDesktops::{CloseDesktop, OpenInputDesktop},
            Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext},
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
                MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput, VIRTUAL_KEY,
                VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
                mouse_event,
            },
            WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
                IsZoomed, PostMessageW, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER, SetCursorPos, SetForegroundWindow, SetWindowPos, ShowWindow,
                WM_CLOSE,
            },
        },
    };

    const PW_RENDERFULLCONTENT: u32 = 2;
    // Em pixel lógico: cabe a página de autorização inteira sem sobrar faixa vazia dos lados.
    const LOGIN_WIDTH: i32 = 1000;
    const LOGIN_HEIGHT: i32 = 900;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DESKTOP_READOBJECTS: u32 = 0x0001;

    pub struct WindowsDesk;

    fn handle(window: &DeskWindow) -> HWND {
        window.id.parse::<isize>().unwrap_or(0) as HWND
    }

    /// Por thread: a geometria, a captura e o clique precisam falar em pixel real.
    fn aware() {
        // SAFETY: troca só a consciência de DPI desta thread, sem ponteiro envolvido.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }

    fn is_chrome_process(pid: u32) -> bool {
        // SAFETY: o handle é conferido e fechado aqui, e o buffer vive durante a chamada.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return false;
            }
            let mut path = [0u16; 1024];
            let mut size = path.len() as u32;
            let read = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut size);
            CloseHandle(process);
            read != 0 && String::from_utf16_lossy(&path[..size as usize]).to_lowercase().ends_with("\\chrome.exe")
        }
    }

    unsafe extern "system" fn collect(window: HWND, found: LPARAM) -> i32 {
        // SAFETY: `found` é o `Vec` de `windows`, vivo durante o `EnumWindows`.
        unsafe {
            let found = &mut *(found as *mut Vec<DeskWindow>);
            if IsWindowVisible(window) == 0 {
                return 1;
            }
            let mut class = [0u16; 64];
            let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
            if String::from_utf16_lossy(&class[..length.max(0) as usize]) != "Chrome_WidgetWin_1" {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(window, &mut pid);
            if !is_chrome_process(pid) {
                return 1;
            }
            let mut title = [0u16; 512];
            let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
            if length <= 0 {
                return 1;
            }
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(window, &mut rect);
            found.push(DeskWindow {
                id: (window as isize).to_string(),
                title: String::from_utf16_lossy(&title[..length as usize]),
                x: rect.left,
                y: rect.top,
                w: rect.right - rect.left,
                h: rect.bottom - rect.top,
                capture_id: None,
            });
            1
        }
    }

    fn keyboard(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        }
    }

    fn send(inputs: &[INPUT]) -> bool {
        // SAFETY: a lista vive durante a chamada, e o tamanho é o do tipo passado.
        unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) as usize == inputs.len() }
    }

    /// Processo em segundo plano não traz janela para a frente; uma entrada vazia o torna o dono da última entrada.
    fn bring_to_front(window: HWND) {
        let empty = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: 0, time: 0, dwExtraInfo: 0 } },
        };
        send(&[empty]);
        // SAFETY: sem ponteiro; handle morto só faz a chamada falhar.
        unsafe { SetForegroundWindow(window) };
    }

    /// Janela do tamanho da tela larga encolhe a página no quadro: a do login ganha tamanho de página.
    fn fit(window: HWND) {
        // SAFETY: a saída é uma variável local, e handle morto só faz as chamadas falharem.
        unsafe {
            if IsZoomed(window) != 0 || IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            let mut monitor: MONITORINFO = std::mem::zeroed();
            monitor.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0 {
                return;
            }
            let area = monitor.rcWork;
            let scale = GetDpiForWindow(window).max(96) as i32;
            let width = (LOGIN_WIDTH * scale / 96).min(area.right - area.left);
            let height = (LOGIN_HEIGHT * scale / 96).min(area.bottom - area.top);
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(window, &mut rect);
            let x = rect.left.clamp(area.left, area.right - width);
            let y = rect.top.clamp(area.top, area.bottom - height);
            SetWindowPos(window, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
        // SAFETY: sem ponteiro; a posição já foi dada por `SetCursorPos`.
        unsafe { mouse_event(flags, 0, 0, data, 0) };
    }

    /// O Windows pode recusar o primeiro plano: aí nada é enviado, ou iria para o app da frente.
    fn to_front(window: &DeskWindow) -> bool {
        // SAFETY: sem ponteiro; handle morto só faz a chamada falhar.
        unsafe {
            if GetForegroundWindow() == handle(window) { return true; }
            if IsIconic(handle(window)) != 0 { ShowWindow(handle(window), SW_RESTORE); }
            bring_to_front(handle(window));
            std::thread::sleep(FOCUS_SETTLE);
            GetForegroundWindow() == handle(window)
        }
    }

    fn own_session() -> Option<u32> {
        let mut session = 0u32;
        // SAFETY: a saída é uma variável local.
        (unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } != 0).then_some(session)
    }

    impl Desk for WindowsDesk {
        fn windows(&self) -> Option<Vec<DeskWindow>> {
            aware();
            let mut found = Vec::new();
            // SAFETY: `collect` só usa o `Vec` enquanto esta chamada durar.
            (unsafe { EnumWindows(Some(collect), &mut found as *mut Vec<DeskWindow> as LPARAM) } != 0).then_some(found)
        }

        fn present(&self, window: &DeskWindow) {
            aware();
            fit(handle(window));
            bring_to_front(handle(window));
        }

        fn capture(&self, window: &DeskWindow) -> Option<Vec<u8>> {
            aware();
            let (width, height) = (window.w, window.h);
            if width <= 0 || height <= 0 {
                return None;
            }
            // Em DIB próprio, sem o DC da tela: é o que continua valendo na sessão desconectada.
            // SAFETY: os objetos GDI são conferidos e liberados aqui, e `bits` vale até o `DeleteObject`.
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                if dc.is_null() {
                    return None;
                }
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits = std::ptr::null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let previous = SelectObject(dc, bitmap);
                let printed = PrintWindow(handle(window), dc, PW_RENDERFULLCONTENT) != 0;
                let bgra = std::slice::from_raw_parts(bits as *const u8, (width as usize) * (height as usize) * 4);
                let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect();
                SelectObject(dc, previous);
                DeleteObject(bitmap);
                DeleteDC(dc);
                if !printed {
                    return None;
                }
                let mut jpeg = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
                    .encode(&rgb, width as u32, height as u32, image::ExtendedColorType::Rgb8)
                    .ok()?;
                Some(jpeg)
            }
        }

        fn can_input(&self) -> bool {
            // SAFETY: o handle é conferido e fechado aqui.
            unsafe {
                let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
                if desktop.is_null() {
                    return false;
                }
                CloseDesktop(desktop);
                true
            }
        }

        fn input(&self, window: &DeskWindow, input: &DeskInput) -> bool {
            aware();
            let pointer = |x: f64, y: f64| {
                let (x, y) = window_point(window, x, y);
                // SAFETY: sem ponteiro.
                unsafe { SetCursorPos(x, y) != 0 }
            };
            let front = || to_front(window);
            match input {
                DeskInput::Click { x, y } => {
                    if !front() || !pointer(*x, *y) { return false; }
                    mouse(MOUSEEVENTF_LEFTDOWN, 0);
                    mouse(MOUSEEVENTF_LEFTUP, 0);
                    true
                }
                DeskInput::Wheel { x, y, down } => {
                    if !front() || !pointer(*x, *y) { return false; }
                    mouse(MOUSEEVENTF_WHEEL, if *down { -120 } else { 120 });
                    true
                }
                DeskInput::Key { key } => {
                    if !front() { return false; }
                    let vk = match key {
                        DeskKey::Enter => VK_RETURN,
                        DeskKey::Tab => VK_TAB,
                        DeskKey::Backspace => VK_BACK,
                        DeskKey::Delete => VK_DELETE,
                        DeskKey::Escape => VK_ESCAPE,
                        DeskKey::ArrowLeft => VK_LEFT,
                        DeskKey::ArrowRight => VK_RIGHT,
                        DeskKey::ArrowUp => VK_UP,
                        DeskKey::ArrowDown => VK_DOWN,
                        DeskKey::Home => VK_HOME,
                        DeskKey::End => VK_END,
                    };
                    send(&[keyboard(vk, 0, 0), keyboard(vk, 0, KEYEVENTF_KEYUP)])
                }
                DeskInput::Text { text } => {
                    if !front() { return false; }
                    let inputs: Vec<INPUT> = text
                        .encode_utf16()
                        .flat_map(|unit| {
                            [keyboard(0, unit, KEYEVENTF_UNICODE), keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]
                        })
                        .collect();
                    send(&inputs)
                }
                DeskInput::Back => {
                    if !front() { return false; }
                    send(&[
                        keyboard(VK_MENU, 0, 0),
                        keyboard(VK_LEFT, 0, 0),
                        keyboard(VK_LEFT, 0, KEYEVENTF_KEYUP),
                        keyboard(VK_MENU, 0, KEYEVENTF_KEYUP),
                    ])
                }
            }
        }

        fn navigate(&self, window: &DeskWindow, url: &str) -> bool {
            const KEY_L: VIRTUAL_KEY = 0x4C;
            let focus_address = [
                keyboard(VK_CONTROL, 0, 0),
                keyboard(KEY_L, 0, 0),
                keyboard(KEY_L, 0, KEYEVENTF_KEYUP),
                keyboard(VK_CONTROL, 0, KEYEVENTF_KEYUP),
            ];
            aware();
            if !to_front(window) || !send(&focus_address) {
                return false;
            }
            std::thread::sleep(ADDRESS_SETTLE);
            self.input(window, &DeskInput::Text { text: url.to_owned() }) && self.input(window, &DeskInput::Key { key: DeskKey::Enter })
        }

        fn close(&self, window: &DeskWindow) {
            // SAFETY: handle morto só faz a chamada falhar.
            if unsafe { PostMessageW(handle(window), WM_CLOSE, 0, 0) } == 0 {
                tracing::warn!(code = "login_view_close_failed", "a janela do login não fechou");
            }
        }

        fn activate(&self) -> bool {
            let Some(session) = own_session() else { return false };
            std::process::Command::new("tscon")
                .args([&session.to_string(), "/dest:console"])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .is_ok_and(|status| status.success())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> DeskWindow {
        DeskWindow { id: "w".into(), title: "t".into(), x: 100, y: 50, w: 800, h: 600, capture_id: None }
    }

    #[test]
    fn point_stays_inside_the_login_window() {
        assert_eq!(window_point(&window(), 10.0, 20.0), (110, 70));
        assert_eq!(window_point(&window(), -500.0, 5000.0), (100, 649));
        assert_eq!(window_point(&window(), 5000.0, -1.0), (899, 50));
        assert_eq!(window_point(&window(), f64::NAN, f64::INFINITY), (100, 50));
    }

    #[test]
    fn keys_outside_the_list_are_refused() {
        assert!(serde_json::from_str::<DeskInput>(r#"{"t":"key","key":"Enter"}"#).is_ok());
        assert!(serde_json::from_str::<DeskInput>(r#"{"t":"key","key":"Super_L"}"#).is_err());
        assert!(serde_json::from_str::<DeskInput>(r#"{"t":"shell","cmd":"x"}"#).is_err());
        assert!(serde_json::from_str::<DeskInput>(r#"{"t":"click","x":1}"#).is_err());
    }

    #[test]
    fn fractional_coordinates_are_accepted() {
        let raw = r#"{"t":"click","x":494.37,"y":803.5}"#;
        assert_eq!(serde_json::from_str::<DeskInput>(raw).unwrap(), DeskInput::Click { x: 494.37, y: 803.5 });
        let value: serde_json::Value = serde_json::from_str(r#"{"t":"wheel","x":1.5,"y":2.25,"down":true}"#).unwrap();
        assert_eq!(serde_json::from_value::<DeskInput>(value).unwrap(), DeskInput::Wheel { x: 1.5, y: 2.25, down: true });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hyprland_list_keeps_only_mapped_chrome_windows() {
        let clients = br#"[
            {"address":"0x1","class":"google-chrome","title":"Claude","at":[1,2],"size":[3,4],"mapped":true,"stableId":"18"},
            {"address":"0x2","class":"kitty","title":"t","at":[0,0],"size":[1,1],"mapped":true},
            {"address":"0x3","class":"google-chrome","title":"h","at":[0,0],"size":[1,1],"mapped":false}
        ]"#;
        assert!(hyprland::chrome_windows(b"nao e json").is_none());
        let windows = hyprland::chrome_windows(clients).unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0], DeskWindow { id: "0x1".into(), title: "Claude".into(), x: 1, y: 2, w: 3, h: 4, capture_id: Some("18".into()) });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stuck_desk_command_ends_at_the_deadline() {
        let started = std::time::Instant::now();
        assert!(hyprland::run_limited(&[], "0.1", "sleep", &["120"]).is_none());
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
        assert!(hyprland::run_limited(&[], "60", "true", &[]).is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn typed_text_goes_through_stdin() {
        let expect = ["-c", r#"test "$(cat)" = segredo"#];
        assert!(hyprland::run_with_input(&[], "5", "sh", &expect, "segredo"));
        assert!(!hyprland::run_with_input(&[], "5", "sh", &expect, "outro"));
    }
}
