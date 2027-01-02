//! O que esta máquina responde a quem procura onde rodar um comando. Não cria cópia, não entra na fila, não reserva nada e
//! não pega a vez nem a trava das cópias.
use std::fs;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use crate::copies::Next;
use crate::eligible;
use crate::history::command_key;
use crate::protocol::{Offer, Refused, RunRequest, Slot};
use crate::turn;

/// `next`: a cópia que o pedido usaria.
pub fn offer(home: &Path, request: &RunRequest, next: &Next, now: SystemTime) -> io::Result<Offer> {
    let tool = eligible::portable(&request.argv).map_err(|stay| io::Error::other(stay.to_string()))?;
    if !next.fits { return Ok(Offer::refusing(Refused::NoDisk)); }
    // Uma pasta qualquer entre as cópias: o que importa é o que está acima dela.
    let copy = crate::base_dir(home).join("copies/any");
    let above = copy.ancestors().find(|folder| folder.is_dir()).unwrap_or(home);
    let version = eligible::cargo_version(toolchain(request).as_deref(), above, &eligible::cargo_path(home), false);
    if version.ok().as_deref() != Some(&*request.toolchain) { return Ok(Offer::refusing(Refused::Toolchain)); }
    if eligible::outside_config(&eligible::cargo_home(home), &copy, &copy, |_| false).is_some() { return Ok(Offer::refusing(Refused::Settings)); }
    if on_battery(Path::new("/sys/class/power_supply"))? { return Ok(Offer::refusing(Refused::Battery)); }

    let need = if next.warm { turn::needed(home, &command_key(request, tool), now)? } else { None };
    let slot = turn::vacancy(home, &turn::machine_lock(), need, crate::uptime())?;
    // Com vaga mas sem cópia livre, quem falta acabar é quem usa a cópia; ainda fora da fila, não se sabe quando.
    let slot = if next.free { slot } else { Slot { now: false, left_secs: slot.left_secs.filter(|left| *left > 0.0) } };
    Ok(Offer { refused: None, warm: next.warm, empty: next.empty, slot, free_memory: hangar_status::host::placement_load().mem_available, reports_writes: true })
}

/// O `+canal` com que o comando rodaria aqui. O arquivo do projeto que está na cópia pode ser o de antes de uma troca de versão.
fn toolchain(request: &RunRequest) -> Option<String> {
    eligible::toolchain_arg(&request.argv).map(str::to_owned).or_else(|| request.channel.as_ref().map(|channel| format!("+{channel}")))
}

/// A de um mouse ou teclado sem fio (`scope` igual a `Device`) não conta.
fn on_battery(supplies: &Path) -> io::Result<bool> {
    fn there<T>(read: io::Result<T>) -> io::Result<Option<T>> {
        match read { Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None), read => read.map(Some) }
    }
    let is = |supply: &Path, name: &str, value: &str| Ok::<_, io::Error>(there(fs::read_to_string(supply.join(name)))?.is_some_and(|text| text.trim() == value));
    for entry in there(fs::read_dir(supplies))?.into_iter().flatten() {
        let supply = entry?.path();
        // O estado por último: o de um aparelho sem fio que dorme dá erro.
        if is(&supply, "type", "Battery")? && !is(&supply, "scope", "Device")? && is(&supply, "status", "Discharging")? { return Ok(true); }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_battery_of_the_machine_counts() {
        let dir = tempfile::tempdir().unwrap();
        let supply = |name: &str, fields: &[(&str, &str)]| {
            fs::create_dir_all(dir.path().join(name)).unwrap();
            for (field, value) in fields { fs::write(dir.path().join(name).join(field), format!("{value}\n")).unwrap(); }
        };
        assert!(!on_battery(&dir.path().join("missing")).unwrap());
        supply("AC", &[("type", "Mains"), ("online", "1")]);
        supply("mouse", &[("type", "Battery"), ("status", "Discharging"), ("scope", "Device")]);
        supply("BAT0", &[("type", "Battery"), ("status", "Charging")]);
        assert!(!on_battery(dir.path()).unwrap());
        supply("BAT0", &[("status", "Discharging")]);
        assert!(on_battery(dir.path()).unwrap());
        fs::write(dir.path().join("BAT0/status"), [0xff]).unwrap();
        assert!(on_battery(dir.path()).is_err(), "sem saber, não se oferece");
    }

    fn request() -> RunRequest {
        RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: vec!["cargo".into(), "check".into()], cwd_rel: String::new(), env: Vec::new(), toolchain: "cargo 0.0.1".into(), max_wait_secs: None, channel: None, project: None,
        }
    }

    #[test]
    fn the_version_is_the_one_the_origin_asks_for() {
        assert_eq!(toolchain(&request()), None);
        let pinned = RunRequest { channel: Some("1.90.0".into()), ..request() };
        assert_eq!(toolchain(&pinned).as_deref(), Some("+1.90.0"));
        let asked = RunRequest { argv: vec!["cargo".into(), "+nightly".into(), "check".into()], ..pinned };
        assert_eq!(toolchain(&asked).as_deref(), Some("+nightly"));
    }

    #[test]
    fn a_machine_without_disk_or_with_another_cargo_refuses() {
        let home = tempfile::tempdir().unwrap();
        let refused = |fits: bool| {
            let next = Next { exists: false, free: true, warm: false, empty: true, fits };
            offer(home.path(), &request(), &next, SystemTime::UNIX_EPOCH).unwrap().refused
        };
        assert_eq!((refused(false), refused(true)), (Some(Refused::NoDisk), Some(Refused::Toolchain)));
        assert!(!crate::base_dir(home.path()).exists(), "perguntar não deixa nada na máquina");
    }
}
