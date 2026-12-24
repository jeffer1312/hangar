//! Identidade durável da sessão: liga o time à vida da sessão, não ao nome.
use crate::{runs, text};
use std::{path::Path, time::Duration};

pub fn identity(home: &Path, name: &str, mux: &str) -> Result<String, String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("nome de sessão inválido".into());
    }
    let claude = runs::json(
        &home
            .join(".hangar")
            .join("claude-headless")
            .join(format!("{name}.json")),
    )
    .unwrap_or_default();
    let codex = runs::json(
        &home
            .join(".hangar")
            .join("codex-sessions")
            .join(format!("{name}.json")),
    )
    .unwrap_or_default();
    for (p, c) in [("claude", &claude), ("codex", &codex)] {
        if !text(&c["key"]).is_empty() {
            return Ok(format!("{p}:{}", text(&c["key"])));
        }
    }
    if let Ok(out) = crate::bounded(
        mux,
        &[
            "display-message",
            "-p",
            "-t",
            &format!("={name}:"),
            "#{pid}\t#{session_id}\t#{session_created}",
        ],
        None,
        Duration::from_secs(5),
    ) {
        if out.status.success() {
            let out = String::from_utf8_lossy(&out.stdout);
            let f: Vec<_> = out.trim().split('\t').collect();
            if f.len() == 3
                && f[0].chars().all(|c| c.is_ascii_digit())
                && f[1]
                    .strip_prefix('$')
                    .is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                && f[2].chars().all(|c| c.is_ascii_digit())
            {
                if let Some(start) = f[0].parse::<u32>().ok().and_then(process_start) {
                    return Ok(tmux_identity(f[0],start,f[1],f[2]));
                }
            }
        }
    }
    if !text(&codex["thread_id"]).is_empty() {
        return Ok(format!(
            "codex-thread:{}:{}",
            text(&codex["codex_home"]),
            text(&codex["thread_id"])
        ));
    }
    Err("não foi possível identificar o contexto atual da sessão".into())
}
pub fn tmux_identity(pid:&str,started:f64,session:&str,created:&str)->String {
    format!("tmux:{pid}:{}:{session}:{created}",hangar_core::pycompat::pyjson::float_repr(started))
}

fn process_start(pid: u32) -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let ticks = raw[raw.rfind(')')? + 1..]
            .split_whitespace()
            .nth(19)?
            .parse::<f64>()
            .ok()?;
        let boot = std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("btime ").and_then(|s| s.parse::<f64>().ok()))?;
        Some(boot + ticks / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, FILETIME},
            System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let (mut creation, mut exit, mut kernel, mut user): (
                FILETIME,
                FILETIME,
                FILETIME,
                FILETIME,
            ) = std::mem::zeroed();
            let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            CloseHandle(handle);
            if ok != 0 {
                let ticks =
                    (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
                Some(filetime_seconds(ticks))
            } else {
                None
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        hangar_port_stop::start_of(pid).ok()?.map(|micros| micros as f64 / 1_000_000.)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = pid;
        None
    }
}
pub fn filetime_seconds(ticks: u64) -> f64 {
    (i128::from(ticks) - 116444736000000000i128) as f64 / 10000000.
}
