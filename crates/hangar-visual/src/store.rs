//! Os pares de prints de cada sessão em ~/.hangar/visual/<sessão>/<id>/: before.png, after.png, diff.png e pair.json.
//! A diferença é calculada uma vez e guardada; só volta a ser calculada quando as máscaras mudam.
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::{Options, Rect, compare};

/// Pares guardados por sessão; o mais velho sai.
pub const KEPT: usize = 30;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub id: String,
    pub url: String,
    /// "auto" (hooks do turno) ou "tool" (visual_check).
    pub source: String,
    pub created_at: u64,
    pub width: u32,
    pub height: u32,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub changed: f64,
    pub regions: Vec<Rect>,
    #[serde(default)]
    pub masks: Vec<Rect>,
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
}

pub struct Store {
    root: PathBuf,
    /// Duas trocas de máscara ao mesmo tempo deixariam o diff.png de uma e o pair.json da outra.
    masks: std::sync::Mutex<()>,
}

/// Pasta de print de antes sem par completo (turno que caiu, servidor que reiniciou) sai depois disso.
const ORPHAN_AGE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// O nome da sessão vira um nome de pasta que não sai da raiz. Nome que precisou de troca de caractere ganha o hash
/// dele: "web.1" e "web-1" não dividem pasta.
pub fn folder(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        if c.is_alphanumeric() || c == '_' {
            if gap { out.push('-'); gap = false; }
            out.push(c);
        } else {
            gap = true;
        }
    }
    if gap { out.push('-'); }
    // Com maiúscula, o hash: em disco sem distinção de caixa, "Web" e "web" cairiam na mesma pasta.
    if out == name && !name.chars().any(char::is_uppercase) { return out }
    let hash = name.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("{}-{hash:08x}", if out.is_empty() { "sessao" } else { &out })
}

/// Só ids gerados aqui: dígitos e hífen, nunca um caminho.
pub fn valid_id(id: &str) -> bool { !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_digit() || c == '-') }

fn invalid(what: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidInput, what.to_owned()) }

fn decode(path: &Path) -> io::Result<image::RgbaImage> {
    image::open(path).map(|img| img.to_rgba8()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))
}

impl Store {
    pub fn new(root: PathBuf) -> Self { Self { root, masks: std::sync::Mutex::new(()) } }

    fn session(&self, name: &str) -> PathBuf { self.root.join(folder(name)) }

    pub fn dir(&self, name: &str, id: &str) -> io::Result<PathBuf> {
        if !valid_id(id) { return Err(invalid("id invalido")) }
        Ok(self.session(name).join(id))
    }

    /// Caminho de before.png, after.png ou diff.png de um par.
    pub fn file(&self, name: &str, id: &str, side: &str) -> io::Result<PathBuf> {
        if !matches!(side, "before" | "after" | "diff") { return Err(invalid("lado invalido")) }
        Ok(self.dir(name, id)?.join(format!("{side}.png")))
    }

    /// A escolha da conversa; sem ela, ligado.
    pub fn session_choice(&self, name: &str) -> Option<bool> {
        read::<Settings>(&self.session(name).join("settings.json")).and_then(|s| s.enabled)
    }

    pub fn enabled(&self, name: &str) -> bool { self.session_choice(name).unwrap_or(true) }

    pub fn set_session_enabled(&self, name: &str, enabled: Option<bool>) -> io::Result<()> {
        write(&self.session(name).join("settings.json"), &Settings { enabled })
    }

    /// Grava um dos prints (`before` ou `after`) do par; o servidor manda o app gravar direto em `file`.
    pub fn save(&self, name: &str, id: &str, side: &str, png: &[u8]) -> io::Result<PathBuf> {
        let path = self.file(name, id, side)?;
        std::fs::create_dir_all(path.parent().unwrap_or(&self.root))?;
        hangar_core::fs::atomic_write(&path, png)?;
        Ok(path)
    }

    /// Descarta um par começado (turno interrompido, depois que falhou).
    pub fn discard(&self, name: &str, id: &str) -> io::Result<()> {
        match std::fs::remove_dir_all(self.dir(name, id)?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Com antes e depois gravados, calcula a diferença e registra o par; os mais velhos que KEPT saem.
    pub fn complete(&self, name: &str, id: &str, url: &str, source: &str, created_at: u64) -> io::Result<Pair> {
        let mut pair = Pair { id: id.to_owned(), url: url.to_owned(), source: source.to_owned(), created_at, width: 0, height: 0,
            before_bytes: size(&self.file(name, id, "before")?), after_bytes: size(&self.file(name, id, "after")?), changed: 0.0,
            regions: Vec::new(), masks: Vec::new() };
        self.analyze(name, &mut pair)?;
        self.prune(name)?;
        Ok(pair)
    }

    /// Troca as máscaras e refaz a diferença (o cache de diff.png vale para as máscaras gravadas). Cada máscara é
    /// recortada ao print; a que fica fora dele sai.
    pub fn set_masks(&self, name: &str, id: &str, masks: Vec<Rect>) -> io::Result<Pair> {
        let _one = self.masks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pair = self.pair(name, id)?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "par nao encontrado"))?;
        let (w, h) = (pair.width, pair.height);
        pair.masks = masks.into_iter().filter_map(|m| {
            let (x, y) = (m.x.min(w), m.y.min(h));
            let r = Rect { x, y, w: m.x.saturating_add(m.w).min(w) - x, h: m.y.saturating_add(m.h).min(h) - y };
            (r.w > 0 && r.h > 0).then_some(r)
        }).collect();
        self.analyze(name, &mut pair)?;
        Ok(pair)
    }

    fn analyze(&self, name: &str, pair: &mut Pair) -> io::Result<()> {
        let before = decode(&self.file(name, &pair.id, "before")?)?;
        let after = decode(&self.file(name, &pair.id, "after")?)?;
        let c = compare(&before, &after, &pair.masks, &Options::default());
        let mut png = Vec::new();
        c.image.write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(io::Error::other)?;
        hangar_core::fs::atomic_write(&self.file(name, &pair.id, "diff")?, &png)?;
        (pair.width, pair.height, pair.changed, pair.regions) = (c.width, c.height, c.changed, c.regions);
        write(&self.dir(name, &pair.id)?.join("pair.json"), pair)
    }

    pub fn pair(&self, name: &str, id: &str) -> io::Result<Option<Pair>> { Ok(read(&self.dir(name, id)?.join("pair.json"))) }

    /// Os pares completos da sessão, do mais novo para o mais velho.
    pub fn list(&self, name: &str) -> Vec<Pair> {
        let Ok(entries) = std::fs::read_dir(self.session(name)) else { return Vec::new() };
        let mut pairs: Vec<Pair> = entries.flatten().filter(|e| e.path().is_dir())
            .filter_map(|e| read::<Pair>(&e.path().join("pair.json"))).collect();
        pairs.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        pairs
    }

    fn prune(&self, name: &str) -> io::Result<()> {
        for old in self.list(name).into_iter().skip(KEPT) { self.discard(name, &old.id)?; }
        let Ok(entries) = std::fs::read_dir(self.session(name)) else { return Ok(()) };
        for entry in entries.flatten() {
            let path = entry.path();
            let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > ORPHAN_AGE);
            if old && path.is_dir() && !path.join("pair.json").exists() { let _ = std::fs::remove_dir_all(&path); }
        }
        Ok(())
    }

    /// A sessão trocou de nome: os pares e o interruptor vão junto. `Ok(false)`: não havia o que mover. A pasta que
    /// sobrou no nome novo é de sessão que já acabou (o nome está sendo tomado agora) e sai.
    pub fn rename(&self, old: &str, new: &str) -> io::Result<bool> {
        let (from, to) = (self.session(old), self.session(new));
        if from == to || !from.exists() { return Ok(false) }
        if to.exists() { self.forget(new)?; }
        std::fs::rename(from, to)?;
        Ok(true)
    }

    /// A sessão fechou: os prints dela saem.
    pub fn forget(&self, name: &str) -> io::Result<()> {
        match std::fs::remove_dir_all(self.session(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

fn size(path: &Path) -> u64 { std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) }

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    std::fs::read(path).ok().and_then(|raw| serde_json::from_slice(&raw).ok())
}

fn write<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    hangar_core::fs::atomic_write(path, &serde_json::to_vec(value).map_err(io::Error::other)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(color: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        RgbaImage::from_pixel(100, 50, Rgba(color)).write_to(&mut io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn a_completed_pair_is_listed_with_its_diff_and_share() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("minha sessão", "1-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("minha sessão", "1-0", "after", &png([0, 0, 0, 255])).unwrap();
        let pair = store.complete("minha sessão", "1-0", "http://localhost:5173/", "auto", 10).unwrap();
        assert_eq!(pair.changed, 1.0);
        assert_eq!((pair.width, pair.height), (100, 50));
        assert!(store.file("minha sessão", "1-0", "diff").unwrap().is_file());
        assert_eq!(store.list("minha sessão"), vec![pair]);
    }

    #[test]
    fn masking_the_whole_screen_recomputes_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("s", "1-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("s", "1-0", "after", &png([0, 0, 0, 255])).unwrap();
        store.complete("s", "1-0", "u", "auto", 1).unwrap();
        let masked = store.set_masks("s", "1-0", vec![Rect { x: 0, y: 0, w: 100, h: 50 }]).unwrap();
        assert_eq!(masked.changed, 0.0);
        assert_eq!(store.pair("s", "1-0").unwrap().unwrap().masks.len(), 1);
    }

    #[test]
    fn a_before_without_after_is_not_listed_and_old_pairs_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("s", "0-0", "before", &png([1, 1, 1, 255])).unwrap();
        assert!(store.list("s").is_empty());
        for i in 1..=KEPT as u64 + 2 {
            let id = format!("{i}-0");
            store.save("s", &id, "before", &png([1, 1, 1, 255])).unwrap();
            store.save("s", &id, "after", &png([1, 1, 1, 255])).unwrap();
            store.complete("s", &id, "u", "auto", i).unwrap();
        }
        let listed = store.list("s");
        assert_eq!(listed.len(), KEPT);
        assert_eq!(listed[0].created_at, KEPT as u64 + 2);
    }

    #[test]
    fn masks_are_clipped_to_the_screenshot() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("s", "1-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("s", "1-0", "after", &png([0, 0, 0, 255])).unwrap();
        store.complete("s", "1-0", "u", "auto", 1).unwrap();
        let pair = store.set_masks("s", "1-0", vec![Rect { x: 90, y: 40, w: u32::MAX, h: 100 }, Rect { x: 4_000_000_000, y: 0, w: 10, h: 10 }]).unwrap();
        assert_eq!(pair.masks, vec![Rect { x: 90, y: 40, w: 10, h: 10 }]);
    }

    #[test]
    fn renaming_moves_the_pairs_and_forgetting_removes_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("a", "1-0", "before", &png([1, 1, 1, 255])).unwrap();
        store.save("a", "1-0", "after", &png([1, 1, 1, 255])).unwrap();
        store.complete("a", "1-0", "u", "auto", 1).unwrap();
        store.save("b", "9-0", "before", &png([1, 1, 1, 255])).unwrap();
        assert!(store.rename("a", "b").unwrap(), "a sobra no nome novo sai");
        assert!(store.list("a").is_empty());
        assert_eq!(store.list("b").len(), 1);
        assert!(!store.rename("b", "b").unwrap());
        store.forget("b").unwrap();
        assert!(store.list("b").is_empty());
    }

    #[test]
    fn the_session_starts_on_and_only_its_choice_turns_it_off() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        assert!(store.enabled("s"));
        store.set_session_enabled("s", Some(false)).unwrap();
        assert!(!store.enabled("s"));
        store.set_session_enabled("s", None).unwrap();
        assert!(store.enabled("s"));
    }

    #[test]
    fn ids_and_sides_never_leave_the_session_folder() {
        let store = Store::new(PathBuf::from("/x"));
        assert!(store.dir("s", "../a").is_err());
        assert!(store.file("s", "1-0", "../../etc").is_err());
        assert!(folder("../x").starts_with("-x-") && !folder("../x").contains('/'));
        assert_ne!(folder("web.1"), folder("web-1"));
        assert_eq!(folder("minha_sessao"), "minha_sessao");
        assert_ne!(folder("Web").to_lowercase(), folder("web").to_lowercase(), "caixa diferente não divide pasta");
    }
}
