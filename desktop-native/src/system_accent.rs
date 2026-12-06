//! Cor de destaque do sistema operacional, para tema com `accent_source: system` (o Vidro). Lida fora da janela a
//! cada 30 s; sem leitura, o tema usa o destaque da própria paleta.
use std::sync::atomic::{AtomicU32, Ordering};

const NONE: u32 = u32::MAX;
static ACCENT: AtomicU32 = AtomicU32::new(NONE);

/// `0xrrggbb`, quando o sistema informa.
pub fn get() -> Option<u32> { Some(ACCENT.load(Ordering::Relaxed)).filter(|v| *v != NONE) }

pub fn start() {
    let _ = std::thread::Builder::new().name("system-accent".into()).spawn(|| loop {
        ACCENT.store(read().unwrap_or(NONE), Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_secs(30));
    });
}

#[cfg(target_os = "linux")]
fn read() -> Option<u32> { portal().or_else(kdeglobals).or_else(gnome) }

/// `org.freedesktop.appearance accent-color` do portal: (r, g, b) de 0 a 1; fora disso é "não definido".
#[cfg(target_os = "linux")]
fn portal() -> Option<u32> {
    use zbus::zvariant::{OwnedValue, Value};
    // Portal que aceita e não responde prenderia a leitura: com prazo, cai no kdeglobals e no GNOME.
    let bus = zbus::blocking::connection::Builder::session().ok()?
        .method_timeout(std::time::Duration::from_secs(5)).build().ok()?;
    let reply = bus.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.Settings"), "ReadOne", &("org.freedesktop.appearance", "accent-color")).ok()?;
    let value: OwnedValue = reply.body().deserialize().ok()?;
    let inner = match &*value { Value::Value(inner) => inner.try_clone().ok()?, other => other.try_clone().ok()? };
    let (r, g, b): (f64, f64, f64) = inner.try_into().ok()?;
    let channel = |v: f64| (0. ..=1.).contains(&v).then(|| (v * 255.).round() as u32);
    Some((channel(r)? << 16) | (channel(g)? << 8) | channel(b)?)
}

/// KDE grava o destaque escolhido em `[General] AccentColor=r,g,b`.
#[cfg(target_os = "linux")]
fn kdeglobals() -> Option<u32> {
    let home = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))?;
    parse_kdeglobals(&std::fs::read_to_string(home.join("kdeglobals")).ok()?)
}

#[cfg(any(target_os = "linux", test))]
fn parse_kdeglobals(text: &str) -> Option<u32> {
    let mut general = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') { general = line == "[General]"; continue; }
        let Some(value) = line.strip_prefix("AccentColor=").filter(|_| general) else { continue };
        let parts: Vec<u32> = value.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
        if let [r, g, b, ..] = parts[..] && r < 256 && g < 256 && b < 256 { return Some((r << 16) | (g << 8) | b); }
    }
    None
}

/// GNOME 47+ guarda um nome (`blue`, `teal`…); os tons são os da paleta do GNOME.
#[cfg(target_os = "linux")]
fn gnome() -> Option<u32> {
    let out = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "accent-color"])
        .stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success())?;
    gnome_named(String::from_utf8_lossy(&out.stdout).trim().trim_matches('\''))
}

#[cfg(any(target_os = "linux", test))]
fn gnome_named(name: &str) -> Option<u32> {
    Some(match name {
        "blue" => 0x3584e4, "teal" => 0x2190a4, "green" => 0x3a944a, "yellow" => 0xc88800, "orange" => 0xed5b00,
        "red" => 0xe62d42, "pink" => 0xd56199, "purple" => 0x9141ac, "slate" => 0x6f8396,
        _ => return None,
    })
}

/// `AccentColor` do DWM, em ABGR; sem ele, `ColorizationColor` (ARGB).
#[cfg(windows)]
fn read() -> Option<u32> {
    use windows::{Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW}, core::w};
    let value = |name: windows::core::PCWSTR| {
        let (mut data, mut size) = (0u32, 4u32);
        // SAFETY: `data` e `size` vivem até o fim da chamada e cabem um DWORD, o único tipo pedido.
        let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\DWM"), name, RRF_RT_REG_DWORD,
            None, Some(&mut data as *mut u32 as *mut _), Some(&mut size)) };
        status.is_ok().then_some(data)
    };
    if let Some(abgr) = value(w!("AccentColor")) { return Some(((abgr & 0xff) << 16) | (abgr & 0xff00) | ((abgr >> 16) & 0xff)); }
    value(w!("ColorizationColor")).map(|argb| argb & 0xffffff)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn read() -> Option<u32> { None }

#[cfg(test)]
mod tests {
    #[test]
    fn kde_and_gnome_accents_are_read() {
        let kde = "[Colors:View]\nAccentColor=1,2,3\n[General]\nColorScheme=Breeze\nAccentColor=61,174,233\n";
        assert_eq!(super::parse_kdeglobals(kde), Some(0x3daee9));
        assert_eq!(super::parse_kdeglobals("[General]\nLastUsedCustomAccentColor=184,117,220\n"), None);
        assert_eq!(super::gnome_named("blue"), Some(0x3584e4));
        assert_eq!(super::gnome_named("magenta"), None);
    }
}
