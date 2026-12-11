//! Os pares de prints de cada sessão em ~/.hangar/visual/<sessão>/<id>/: before.png, after.png, diff.png e pair.json.
//! A diferença é calculada uma vez e guardada; só volta a ser calculada quando as máscaras mudam.
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::diff::{Options, Rect, compare};

/// Os arquivos da cópia em HTML de um par.
pub const DOCS: [&str; 4] = ["before.html", "after.html", "before.tree.json", "html-diff.json"];

/// Pares guardados por sessão; o mais velho sai.
pub const KEPT: usize = 30;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub id: String,
    pub url: String,
    /// "auto" (hooks do turno), "tool" (visual_check) ou "owner" (botões do dono no navegador).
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
    /// Há `before.html` e `after.html`: a comparação em HTML abre.
    #[serde(default)]
    pub html: bool,
    /// Por que a cópia em HTML não saiu (o par fica só com os prints).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_error: Option<String>,
    /// Largura e altura da janela em que a página foi vista, em pixels CSS.
    #[serde(default)]
    pub vw: u32,
    #[serde(default)]
    pub vh: u32,
    /// Quantos elementos a comparação em HTML marcou, por tipo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_changes: Option<crate::html_diff::HtmlCounts>,
}

/// Teto de máscaras automáticas geradas na captura (o mesmo teto da rota PUT `/masks`).
const MAX_AUTO_MASKS: usize = 32;

/// Retângulos de elementos ignorados automaticamente (em pixels CSS da viewport) junto do tamanho da viewport.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewportMasks {
    pub width: f64,
    pub height: f64,
    /// Cada retângulo como `[x, y, w, h]` em pixels CSS da viewport.
    pub rects: Vec<[f64; 4]>,
}

/// Metadados da conclusão de um par já gravado em disco (`before.png` e `after.png`).
pub struct CompleteMeta<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub source: &'a str,
    pub created_at: u64,
    pub life: u64,
    pub before_masks: &'a ViewportMasks,
    pub after_masks: &'a ViewportMasks,
    pub vw: u32,
    pub vh: u32,
    pub html_error: Option<&'a str>,
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
}

pub struct Store {
    root: PathBuf,
    /// Publicar um par, fechar e trocar de nome passam por esta trava: par de uma vida encerrada não volta ao disco.
    lives: Mutex<Lives>,
}

/// A vida de cada nome de sessão. Fechar e trocar de nome a encerram; a próxima leitura abre outra.
#[derive(Default)]
struct Lives {
    next: u64,
    current: HashMap<String, u64>,
}

impl Lives {
    fn is(&self, name: &str, life: u64) -> bool { self.current.get(name) == Some(&life) }
}

fn ended() -> io::Error { io::Error::new(io::ErrorKind::NotFound, "a sessão fechou ou trocou de nome durante o print") }

fn remove_tree(path: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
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
    pub fn new(root: PathBuf) -> Self { Self { root, lives: Mutex::default() } }

    fn lives(&self) -> MutexGuard<'_, Lives> { self.lives.lock().unwrap_or_else(PoisonError::into_inner) }

    /// A vida atual do nome; quem começa um print guarda a dele e só publica se ela ainda valer.
    pub fn life(&self, name: &str) -> u64 {
        let mut lives = self.lives();
        let Lives { next, current } = &mut *lives;
        *current.entry(name.to_owned()).or_insert_with(|| { *next += 1; *next })
    }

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

    /// Caminho de um dos arquivos da cópia em HTML do par (lista fechada: nunca um caminho vindo de fora).
    pub fn doc(&self, name: &str, id: &str, kind: &str) -> io::Result<PathBuf> {
        if !DOCS.contains(&kind) { return Err(invalid("arquivo invalido")) }
        Ok(self.dir(name, id)?.join(kind))
    }

    pub fn save_doc(&self, name: &str, id: &str, kind: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.doc(name, id, kind)?;
        std::fs::create_dir_all(path.parent().unwrap_or(&self.root))?;
        hangar_core::fs::atomic_write(&path, bytes)
    }

    pub fn drop_doc(&self, name: &str, id: &str, kind: &str) {
        if let Ok(path) = self.doc(name, id, kind) { let _ = std::fs::remove_file(path); }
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

    /// O antes de um par vira o antes de outro id, para comparar de novo contra ele.
    pub fn copy_before(&self, name: &str, from: &str, to: &str) -> io::Result<()> {
        let target = self.file(name, to, "before")?;
        std::fs::create_dir_all(target.parent().unwrap_or(&self.root))?;
        link_or_copy(&self.file(name, from, "before")?, &target)?;
        for kind in DOCS.iter().filter(|kind| kind.starts_with("before.")) {
            let source = self.doc(name, from, kind)?;
            if source.exists() { link_or_copy(&source, &self.doc(name, to, kind)?)?; }
        }
        Ok(())
    }

    /// Descarta um par começado (turno interrompido, depois que falhou).
    pub fn discard(&self, name: &str, id: &str) -> io::Result<()> { remove_tree(&self.dir(name, id)?) }

    /// A pasta da sessão que ficou vazia sai: o print de uma captura descartada não deixa a pasta recriada.
    pub fn drop_empty(&self, name: &str) { let _ = std::fs::remove_dir(self.session(name)); }

    /// Com antes e depois gravados, calcula a diferença e registra o par; os mais velhos que KEPT saem. `life`: a
    /// vida do nome quando o print começou; encerrada, nada é publicado.
    pub fn complete(&self, name: &str, id: &str, url: &str, source: &str, created_at: u64, life: u64) -> io::Result<Pair> {
        let none = ViewportMasks::default();
        self.complete_captured(name, CompleteMeta { id, url, source, created_at, life, before_masks: &none, after_masks: &none, vw: 0, vh: 0, html_error: None }, true)?
            .ok_or_else(|| io::Error::other("par inesperado descartado"))
    }

    /// Como `complete`, mas quando a diferença dá 0% (sem regiões mudadas) descarta o par sem publicar nem podar e
    /// devolve `Ok(None)`.
    pub fn complete_if_changed(&self, name: &str, id: &str, url: &str, source: &str, created_at: u64, life: u64) -> io::Result<Option<Pair>> {
        let none = ViewportMasks::default();
        self.complete_captured(name, CompleteMeta { id, url, source, created_at, life, before_masks: &none, after_masks: &none, vw: 0, vh: 0, html_error: None }, false)
    }

    /// Conclui um par com máscaras automáticas medidas na viewport (ex.: selo de dev do Next.js) e controle sobre manter
    /// ou descartar comparações de 0%.
    pub fn complete_captured(&self, name: &str, meta: CompleteMeta<'_>, keep_unchanged: bool) -> io::Result<Option<Pair>> {
        let mut pair = Pair { id: meta.id.to_owned(), url: meta.url.to_owned(), source: meta.source.to_owned(), created_at: meta.created_at,
            width: 0, height: 0, before_bytes: size(&self.file(name, meta.id, "before")?), after_bytes: size(&self.file(name, meta.id, "after")?),
            changed: 0.0, regions: Vec::new(), masks: Vec::new(),
            html: meta.html_error.is_none() && self.doc(name, meta.id, "before.html")?.exists() && self.doc(name, meta.id, "after.html")?.exists(),
            html_error: meta.html_error.map(str::to_owned), vw: meta.vw, vh: meta.vh, html_changes: None };
        if pair.html {
            pair.html_changes = read::<crate::html_diff::HtmlDiff>(&self.doc(name, meta.id, "html-diff.json")?).map(|d| d.counts());
        }
        let png = self.analyze(name, &mut pair, Some((meta.before_masks, meta.after_masks)), keep_unchanged)?;
        let lives = self.lives();
        if !lives.is(name, meta.life) { return Err(ended()) }
        let Some(png) = png else {
            self.discard(name, meta.id)?;
            self.drop_empty(name);
            return Ok(None)
        };
        self.publish(&lives, name, &pair, &png)?;
        self.prune(name)?;
        Ok(Some(pair))
    }

    /// Troca as máscaras e refaz a diferença (o cache de diff.png vale para as máscaras gravadas). Cada máscara é
    /// recortada ao print; a que fica fora dele sai.
    pub fn set_masks(&self, name: &str, id: &str, masks: Vec<Rect>) -> io::Result<Pair> {
        let life = self.life(name);
        let mut pair = self.pair(name, id)?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "par nao encontrado"))?;
        let (w, h) = (pair.width, pair.height);
        pair.masks = masks.into_iter().filter_map(|m| {
            let (x, y) = (m.x.min(w), m.y.min(h));
            let r = Rect { x, y, w: m.x.saturating_add(m.w).min(w) - x, h: m.y.saturating_add(m.h).min(h) - y };
            (r.w > 0 && r.h > 0).then_some(r)
        }).collect();
        let png = self.analyze(name, &mut pair, None, true)?.ok_or_else(|| io::Error::other("diferença ausente"))?;
        let lives = self.lives();
        if !lives.is(name, life) { return Err(ended()) }
        self.publish(&lives, name, &pair, &png)?;
        Ok(pair)
    }

    /// Calcula a diferença e preenche o par; devolve o diff.png, ainda sem gravar (`None` quando `keep_unchanged` é
    /// falso e a tela não mudou). Quando `auto_masks` vem preenchido, converte os retângulos da viewport para pixels do
    /// print e preenche `pair.masks` antes de comparar.
    fn analyze(&self, name: &str, pair: &mut Pair, auto_masks: Option<(&ViewportMasks, &ViewportMasks)>, keep_unchanged: bool)
        -> io::Result<Option<Vec<u8>>> {
        let before = decode(&self.file(name, &pair.id, "before")?)?;
        let after = decode(&self.file(name, &pair.id, "after")?)?;
        if let Some((bm, am)) = auto_masks {
            let bounds = (before.width().max(after.width()), before.height().max(after.height()));
            pair.masks = scale_masks(bm, (before.width(), before.height()), am, (after.width(), after.height()), bounds);
        }
        let c = compare(&before, &after, &pair.masks, &Options::default());
        (pair.width, pair.height, pair.changed, pair.regions) = (c.width, c.height, c.changed, c.regions);
        if !keep_unchanged && pair.changed == 0.0 && pair.regions.is_empty() { return Ok(None) }
        let mut png = Vec::new();
        c.image.write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(io::Error::other)?;
        Ok(Some(png))
    }

    /// diff.png e pair.json como uma revisão só: os dois ficam prontos ao lado antes de trocar qualquer um, e a
    /// falha no preparo deixa a revisão anterior inteira. Só com a trava das vidas (`_held`).
    fn publish(&self, _held: &Lives, name: &str, pair: &Pair, png: &[u8]) -> io::Result<()> {
        let dir = self.dir(name, &pair.id)?;
        let json = serde_json::to_vec(pair).map_err(io::Error::other)?;
        let files = [(dir.join(".diff.png.next"), dir.join("diff.png"), png), (dir.join(".pair.json.next"), dir.join("pair.json"), &json[..])];
        for (next, _, bytes) in &files {
            if let Err(e) = hangar_core::fs::atomic_write(next, bytes) {
                for (next, _, _) in &files { let _ = std::fs::remove_file(next); }
                return Err(e)
            }
        }
        // A segunda troca que falha devolve o diff.png anterior: imagem e json ficam da mesma revisão.
        let ([(diff_next, diff, _), (json_next, json_path, _)], backup) = (&files, dir.join(".diff.png.prev"));
        let _ = std::fs::remove_file(&backup);
        let saved = std::fs::hard_link(diff, &backup).is_ok();
        let swapped = hangar_core::fs::replace(diff_next, diff).and_then(|()| hangar_core::fs::replace(json_next, json_path).inspect_err(|_| {
            if saved { let _ = hangar_core::fs::replace(&backup, diff); }
        }));
        for path in [diff_next, json_next, &backup] { let _ = std::fs::remove_file(path); }
        swapped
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

    /// A sessão trocou de nome: os pares e o interruptor vão junto, e as vidas dos dois nomes acabam. `Ok(false)`: não
    /// havia o que mover. A pasta que sobrou no nome novo é de sessão que já acabou (o nome está sendo tomado agora) e
    /// sai, haja ou não o que mover.
    pub fn rename(&self, old: &str, new: &str) -> io::Result<bool> {
        let (from, to) = (self.session(old), self.session(new));
        if from == to { return Ok(false) }
        let mut lives = self.lives();
        lives.current.remove(old);
        lives.current.remove(new);
        remove_tree(&to)?;
        if !from.exists() { return Ok(false) }
        std::fs::rename(from, to)?;
        Ok(true)
    }

    /// A sessão fechou: os prints dela saem, e o print que ainda estava em voo não é publicado.
    pub fn forget(&self, name: &str) -> io::Result<()> {
        let mut lives = self.lives();
        lives.current.remove(name);
        remove_tree(&self.session(name))
    }
}

/// Converte retângulos de viewport (pixels CSS) de antes e depois para pixels do print e funde caixas sobrepostas ou
/// encostadas (ex.: selo do Next.js que muda de largura entre "N" e "N 2 Issues").
fn scale_masks(before: &ViewportMasks, before_px: (u32, u32), after: &ViewportMasks, after_px: (u32, u32), (max_w, max_h): (u32, u32)) -> Vec<Rect> {
    let mut rects = Vec::new();
    for (vm, (pw, ph)) in [(before, before_px), (after, after_px)] {
        if !(vm.width.is_finite() && vm.height.is_finite() && vm.width > 0.0 && vm.height > 0.0) || pw == 0 || ph == 0 { continue }
        let (sx, sy) = (f64::from(pw) / vm.width, f64::from(ph) / vm.height);
        if !(sx.is_finite() && sy.is_finite()) { continue }
        for &[x, y, w, h] in &vm.rects {
            if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) { continue }
            let x0 = (x * sx).floor().clamp(0.0, f64::from(max_w)) as u32;
            let y0 = (y * sy).floor().clamp(0.0, f64::from(max_h)) as u32;
            let x1 = ((x + w) * sx).ceil().clamp(0.0, f64::from(max_w)) as u32;
            let y1 = ((y + h) * sy).ceil().clamp(0.0, f64::from(max_h)) as u32;
            if x1 > x0 && y1 > y0 { rects.push(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }); }
        }
    }
    loop {
        let mut merged = false;
        'outer: for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                if rects[i].near(&rects[j], 2) {
                    let other = rects.swap_remove(j);
                    rects[i] = rects[i].union(&other);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged { break }
    }
    rects.sort_by_key(|r| (r.y, r.x));
    rects.truncate(MAX_AUTO_MASKS);
    rects
}

/// Os arquivos de um par nunca mudam no mesmo id: o link basta, e a cópia fica para disco que não aceita link.
fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::hard_link(from, to).or_else(|_| std::fs::copy(from, to).map(|_| ()))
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
        let pair = store.complete("minha sessão", "1-0", "http://localhost:5173/", "auto", 10, store.life("minha sessão")).unwrap();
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
        store.complete("s", "1-0", "u", "auto", 1, store.life("s")).unwrap();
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
            store.complete("s", &id, "u", "auto", i, store.life("s")).unwrap();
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
        store.complete("s", "1-0", "u", "auto", 1, store.life("s")).unwrap();
        let pair = store.set_masks("s", "1-0", vec![Rect { x: 90, y: 40, w: u32::MAX, h: 100 }, Rect { x: 4_000_000_000, y: 0, w: 10, h: 10 }]).unwrap();
        assert_eq!(pair.masks, vec![Rect { x: 90, y: 40, w: 10, h: 10 }]);
    }

    #[test]
    fn renaming_moves_the_pairs_and_forgetting_removes_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("a", "1-0", "before", &png([1, 1, 1, 255])).unwrap();
        store.save("a", "1-0", "after", &png([1, 1, 1, 255])).unwrap();
        store.complete("a", "1-0", "u", "auto", 1, store.life("a")).unwrap();
        store.save("b", "9-0", "before", &png([1, 1, 1, 255])).unwrap();
        assert!(store.rename("a", "b").unwrap(), "a sobra no nome novo sai");
        assert!(store.list("a").is_empty());
        assert_eq!(store.list("b").len(), 1);
        assert!(!store.rename("b", "b").unwrap());
        store.forget("b").unwrap();
        assert!(store.list("b").is_empty());
    }

    #[test]
    fn renaming_from_a_name_without_prints_still_clears_the_new_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("b", "9-0", "before", &png([1, 1, 1, 255])).unwrap();
        assert!(!store.rename("a", "b").unwrap(), "não havia o que mover");
        assert!(!dir.path().join(folder("b")).exists(), "a sobra do nome novo saiu");
    }

    #[test]
    fn a_pair_of_an_ended_life_is_not_published() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        let life = store.life("s");
        store.forget("s").unwrap();
        store.save("s", "1-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("s", "1-0", "after", &png([0, 0, 0, 255])).unwrap();
        let error = store.complete("s", "1-0", "u", "auto", 1, life).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(store.list("s").is_empty());
        assert!(!store.file("s", "1-0", "diff").unwrap().exists());
        // A vida nova, depois do fechar, publica normalmente.
        store.complete("s", "1-0", "u", "auto", 1, store.life("s")).unwrap();
        let life = store.life("s");
        store.rename("s", "t").unwrap();
        assert_eq!(store.set_masks("t", "1-0", Vec::new()).unwrap().id, "1-0");
        assert_ne!(store.life("s"), life, "trocar de nome encerra a vida do nome velho");
    }

    #[test]
    fn a_failed_preparation_keeps_the_previous_revision() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        store.save("s", "1-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("s", "1-0", "after", &png([0, 0, 0, 255])).unwrap();
        store.complete("s", "1-0", "u", "auto", 1, store.life("s")).unwrap();
        let diff = std::fs::read(store.file("s", "1-0", "diff").unwrap()).unwrap();
        // O pair.json novo não fica pronto: nem ele nem o diff.png trocam.
        std::fs::create_dir(store.dir("s", "1-0").unwrap().join(".pair.json.next")).unwrap();
        assert!(store.set_masks("s", "1-0", vec![Rect { x: 0, y: 0, w: 100, h: 50 }]).is_err());
        assert_eq!(std::fs::read(store.file("s", "1-0", "diff").unwrap()).unwrap(), diff);
        assert!(store.pair("s", "1-0").unwrap().unwrap().masks.is_empty());
        assert!(!store.dir("s", "1-0").unwrap().join(".diff.png.next").exists());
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
    fn an_unchanged_pair_is_discarded_when_only_changes_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        let life = store.life("s");
        store.save("s", "1-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("s", "1-0", "after", &png([255, 255, 255, 255])).unwrap();
        assert_eq!(store.complete_if_changed("s", "1-0", "u", "auto", 1, life).unwrap(), None);
        assert!(store.list("s").is_empty());
        assert!(!dir.path().join(folder("s")).exists(), "par de 0% descartado não deixa pasta vazia");

        // Com um par anterior real, o de 0% sai sem mexer nele.
        store.save("s", "2-0", "before", &png([255, 255, 255, 255])).unwrap();
        store.save("s", "2-0", "after", &png([0, 0, 0, 255])).unwrap();
        let kept = store.complete_if_changed("s", "2-0", "u", "auto", 2, store.life("s")).unwrap().unwrap();
        store.save("s", "3-0", "before", &png([0, 0, 0, 255])).unwrap();
        store.save("s", "3-0", "after", &png([0, 0, 0, 255])).unwrap();
        assert_eq!(store.complete_if_changed("s", "3-0", "u", "auto", 3, store.life("s")).unwrap(), None);
        assert_eq!(store.list("s"), vec![kept]);
        assert!(!store.dir("s", "3-0").unwrap().exists());

        // Vida encerrada antes de terminar: devolve erro e não apaga nada da vida nova.
        let ended_life = store.life("s");
        store.forget("s").unwrap();
        store.save("s", "4-0", "before", &png([10, 10, 10, 255])).unwrap();
        store.save("s", "4-0", "after", &png([10, 10, 10, 255])).unwrap();
        assert_eq!(store.complete_if_changed("s", "4-0", "u", "auto", 4, ended_life).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(store.dir("s", "4-0").unwrap().exists(), "vida encerrada não apaga pasta da nova vida");
    }

    #[test]
    fn automatic_viewport_masks_ignore_only_the_badge_and_merge_across_shots() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        // Só o selo no canto inferior esquerdo mudou ("N 2 Issues" -> "N").
        let mut before_img = RgbaImage::from_pixel(200, 100, Rgba([255, 255, 255, 255]));
        let mut after_img = RgbaImage::from_pixel(200, 100, Rgba([255, 255, 255, 255]));
        for y in 76..96 { for x in 8..68 { before_img.put_pixel(x, y, Rgba([220, 40, 40, 255])); } }
        for y in 76..96 { for x in 8..28 { after_img.put_pixel(x, y, Rgba([30, 30, 30, 255])); } }
        let encode = |img: &RgbaImage| {
            let mut out = Vec::new();
            img.write_to(&mut io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        store.save("s", "1-0", "before", &encode(&before_img)).unwrap();
        store.save("s", "1-0", "after", &encode(&after_img)).unwrap();
        let before_masks = ViewportMasks { width: 100.0, height: 50.0, rects: vec![[4.0, 38.0, 30.0, 10.0]] };
        let after_masks = ViewportMasks { width: 100.0, height: 50.0, rects: vec![[4.0, 38.0, 10.0, 10.0]] };
        let meta = CompleteMeta { id: "1-0", url: "u", source: "auto", created_at: 1, life: store.life("s"),
            before_masks: &before_masks, after_masks: &after_masks, vw: 100, vh: 50, html_error: None };
        assert_eq!(store.complete_captured("s", meta, false).unwrap(), None, "só o selo mudou: descarta como 0%");
        assert!(store.list("s").is_empty());

        // Se outra área também mudou, o par fica gravado com a máscara única fundida do selo e só a área real conta.
        for y in 10..30 { for x in 100..140 { after_img.put_pixel(x, y, Rgba([0, 0, 0, 255])); } }
        store.save("s", "2-0", "before", &encode(&before_img)).unwrap();
        store.save("s", "2-0", "after", &encode(&after_img)).unwrap();
        let meta = CompleteMeta { id: "2-0", url: "u", source: "auto", created_at: 2, life: store.life("s"),
            before_masks: &before_masks, after_masks: &after_masks, vw: 100, vh: 50, html_error: None };
        let kept = store.complete_captured("s", meta, false).unwrap().unwrap();
        assert_eq!(kept.masks, vec![Rect { x: 8, y: 76, w: 60, h: 20 }]);
        assert_eq!(kept.regions, vec![Rect { x: 100, y: 10, w: 40, h: 20 }]);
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

    #[test]
    fn a_pair_saved_before_the_html_copy_is_still_listed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        let pair_dir = store.dir("s", "1-0").unwrap();
        std::fs::create_dir_all(&pair_dir).unwrap();
        std::fs::write(pair_dir.join("pair.json"), r#"{"id":"1-0","url":"u","source":"auto","created_at":1,"width":10,"height":10,
            "before_bytes":1,"after_bytes":1,"changed":0.5,"regions":[],"masks":[]}"#).unwrap();
        let listed = store.list("s");
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].html);
    }

    #[test]
    fn the_pair_opens_as_html_only_with_both_copies() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_owned());
        let (red, blue) = (png([200, 0, 0, 255]), png([0, 0, 200, 255]));
        let none = ViewportMasks::default();
        for (id, docs) in [("1-0", &["before.html", "after.html"][..]), ("2-0", &["before.html"][..])] {
            store.save("s", id, "before", &red).unwrap();
            store.save("s", id, "after", &blue).unwrap();
            for kind in docs { store.save_doc("s", id, kind, b"<p>x</p>").unwrap(); }
            let meta = CompleteMeta { id, url: "u", source: "tool", created_at: 1, life: store.life("s"), before_masks: &none,
                after_masks: &none, vw: 1280, vh: 800, html_error: None };
            let pair = store.complete_captured("s", meta, true).unwrap().unwrap();
            assert_eq!(pair.html, docs.len() == 2, "{id}");
            assert_eq!((pair.vw, pair.vh), (1280, 800));
        }
        assert!(store.doc("s", "1-0", "../pair.json").is_err(), "lista fechada de arquivos");
    }
}
