//! O que esta máquina responde a quem procura onde rodar um comando. Só lê: não cria cópia, não entra na fila e não reserva
//! nada.
use std::fs;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use crate::copies::Next;
use crate::eligible;
use crate::history::command_key;
use crate::protocol::{Offer, Refused, RunRequest, Slot};
use crate::turn;

/// `root`: a cópia do projeto ou o repositório daqui, de onde sai a versão do cargo. `next`: a cópia que o pedido usaria.
pub fn offer(home: &Path, request: &RunRequest, root: &Path, next: &Next, now: SystemTime) -> io::Result<Offer> {
    let tool = eligible::portable(&request.argv).map_err(|stay| io::Error::other(stay.to_string()))?;
    if !next.fits { return Ok(Offer::refusing(Refused::NoDisk)); }
    // A pasta do comando pode ser nova na origem.
    let wanted = tool.folder(root, &root.join(&request.cwd_rel));
    let folder = wanted.ancestors().find(|folder| folder.is_dir()).unwrap_or(root);
    let version = eligible::cargo_version(&request.argv, folder, &eligible::cargo_path(home), false);
    if version.ok().as_deref() != Some(&*request.toolchain) { return Ok(Offer::refusing(Refused::Toolchain)); }
    // Uma pasta qualquer entre as cópias: o que importa é o que está acima dela.
    let copy = crate::base_dir(home).join("copies/any");
    if eligible::outside_config(&eligible::cargo_home(home), &copy, &copy, |_| false).is_some() { return Ok(Offer::refusing(Refused::Settings)); }
    if on_battery(Path::new("/sys/class/power_supply")) { return Ok(Offer::refusing(Refused::Battery)); }

    let need = if next.warm { turn::needed(home, &command_key(request, tool), now)? } else { None };
    let slot = turn::vacancy(home, &turn::machine_lock(), need, crate::uptime())?;
    // Com vaga mas sem cópia livre, quem falta acabar é quem usa a cópia; ainda fora da fila, não se sabe quando.
    let slot = if next.free { slot } else { Slot { now: false, left_secs: slot.left_secs.filter(|left| *left > 0.0) } };
    Ok(Offer { refused: None, warm: next.warm, slot, free_memory: hangar_status::host::placement_load().mem_available })
}

/// A de um mouse ou teclado sem fio (`scope` igual a `Device`) não conta.
fn on_battery(supplies: &Path) -> bool {
    let is = |supply: &Path, name: &str, value: &str| fs::read_to_string(supply.join(name)).is_ok_and(|text| text.trim() == value);
    fs::read_dir(supplies).into_iter().flatten().flatten().map(|entry| entry.path())
        .any(|supply| is(&supply, "type", "Battery") && is(&supply, "status", "Discharging") && !is(&supply, "scope", "Device"))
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
        assert!(!on_battery(&dir.path().join("missing")));
        supply("AC", &[("type", "Mains"), ("online", "1")]);
        supply("mouse", &[("type", "Battery"), ("status", "Discharging"), ("scope", "Device")]);
        supply("BAT0", &[("type", "Battery"), ("status", "Charging")]);
        assert!(!on_battery(dir.path()));
        supply("BAT0", &[("status", "Discharging")]);
        assert!(on_battery(dir.path()));
    }

    #[test]
    fn a_machine_without_disk_or_with_another_cargo_refuses() {
        let home = tempfile::tempdir().unwrap();
        let request = RunRequest {
            id: "a".repeat(32), from: "nb".into(), origin: "https://example.com/a/b".into(), checkout: "/h/b".into(),
            argv: vec!["cargo".into(), "check".into()], cwd_rel: "nova/pasta".into(), env: Vec::new(), toolchain: "cargo 0.0.1".into(), max_wait_secs: None,
        };
        let refused = |fits: bool| {
            let next = Next { folder: None, free: true, warm: false, fits };
            offer(home.path(), &request, home.path(), &next, SystemTime::UNIX_EPOCH).unwrap().refused
        };
        assert_eq!((refused(false), refused(true)), (Some(Refused::NoDisk), Some(Refused::Toolchain)));
        assert!(!crate::base_dir(home.path()).exists(), "perguntar não deixa nada na máquina");
    }
}
