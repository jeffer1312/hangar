//! Pasta por sessão em `~/.hangar/paginas/<chave>/`: `<id>.html`, `<id>.json`, prints e o `jsonl` do dono.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::Theme;
use super::presentation::Presentation;

const GONE_AFTER: Duration = Duration::from_secs(60);
const DRAFT_TTL: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PageMeta {
    pub title: String, pub height: Option<u32>, pub heights: BTreeMap<u32, u32>, pub created: u64, pub draft: bool,
    // Página gravada antes do campo segue o tema do app.
    #[serde(default)]
    pub own_theme: bool,
    // Site de verdade (modo URL): sem `<id>.html`, o app abre o endereço.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    // `<id>.html` é a página como o agente escreveu, e o tema e a ponte entram na leitura (`theme::served`). Página
    // gravada antes do campo já traz os dois no arquivo.
    #[serde(default)]
    pub original: bool,
    // Arquivo que o agente abriu no navegador (`save_file`): abrir de novo troca a página dele.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<Presentation>,
    // Apresentação guardada: a sessão de onde veio e a página original, para salvar de novo trocar a cópia.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_from: Option<KeptFrom>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct KeptFrom { pub session: String, pub page: String }

/// Chave das apresentações que a pessoa guardou. A pasta delas é vizinha da das páginas: a varredura de uma versão anterior do
/// Hangar apagaria dali qualquer pasta sem sessão.
pub const KEPT: &str = "guardadas";
/// As anteriores que ficam. Cada uma pode ter até 25 MiB de imagens.
const KEPT_MAX: usize = 50;

pub struct NewPage { pub html: String, pub title: String, pub height: Option<u32>, pub heights: BTreeMap<u32, u32>, pub draft: bool, pub own_theme: bool, pub url: Option<String>, pub presentation: Option<Presentation> }

pub struct Store {
    root: PathBuf,
    absent_since: Mutex<HashMap<String, SystemTime>>,
    /// Uma abertura de arquivo por vez: a troca lê a pasta e apaga dela.
    files: Mutex<()>,
}

fn valid(part: &str) -> bool { !part.is_empty() && part.len() <= 128 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') }

fn new_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut b).expect("gerador do sistema");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Store {
    pub fn new(root: PathBuf) -> Store { Store { root, absent_since: Mutex::new(HashMap::new()), files: Mutex::default() } }

    pub fn default_root() -> PathBuf {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
        home.join(".hangar").join("paginas")
    }

    fn dir(&self, key: &str) -> Option<PathBuf> { valid(key).then(|| if key == KEPT { self.kept_dir() } else { self.root.join(key) }) }

    fn kept_dir(&self) -> PathBuf { self.root.with_file_name("apresentacoes") }

    pub fn save(&self, key: &str, jsonl: &str, page: &NewPage) -> io::Result<String> { self.write(key, jsonl, page, None) }

    fn write(&self, key: &str, jsonl: &str, page: &NewPage, file: Option<PathBuf>) -> io::Result<String> {
        let dir = self.dir(key).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "chave inválida"))?;
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?; }
        std::fs::write(dir.join("jsonl"), jsonl)?;
        let id = new_id();
        let created = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let meta = PageMeta { title: page.title.clone(), height: page.height, heights: page.heights.clone(), created, draft: page.draft, own_theme: page.own_theme, url: page.url.clone(), original: true, file, presentation: page.presentation.clone(), kept_from: None };
        if page.url.is_none() { write_atomic(&dir.join(format!("{id}.html")), page.html.as_bytes())?; }
        write_atomic(&dir.join(format!("{id}.json")), &serde_json::to_vec(&meta)?)?;
        Ok(id)
    }

    /// Página de um arquivo. Das que o mesmo caminho tinha nesta sessão fica só a última: o navegador ainda a mostra
    /// se não chegar a abrir a nova.
    pub fn save_file(&self, key: &str, jsonl: &str, path: &std::path::Path, page: &NewPage) -> io::Result<String> {
        let _turn = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let dir = self.dir(key).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "chave inválida"))?;
        let mut old: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|entry| {
            let meta = entry.path();
            if meta.extension()? != "json" { return None; }
            let read: PageMeta = serde_json::from_slice(&std::fs::read(&meta).ok()?).ok()?;
            (read.file.as_deref() == Some(path)).then_some((entry.metadata().ok()?.modified().ok()?, meta))
        }).collect();
        let id = self.write(key, jsonl, page, Some(path.to_owned()))?;
        old.sort();
        old.pop();
        for (_, meta) in old {
            for gone in [meta.with_extension("html"), meta] {
                if let Err(e) = std::fs::remove_file(&gone) { tracing::warn!(file = %gone.display(), "página antiga do arquivo não apagada: {e}"); }
            }
        }
        Ok(id)
    }

    /// `None` só quando o arquivo não existe (página expirada); qualquer outra falha é erro.
    pub fn html(&self, key: &str, id: &str) -> io::Result<Option<String>> {
        let Some(dir) = self.dir(key).filter(|_| valid(id)) else { return Ok(None) };
        absent_is_none(std::fs::read_to_string(dir.join(format!("{id}.html"))))
    }

    pub fn meta(&self, key: &str, id: &str) -> io::Result<Option<PageMeta>> {
        let Some(dir) = self.dir(key).filter(|_| valid(id)) else { return Ok(None) };
        let Some(bytes) = absent_is_none(std::fs::read(dir.join(format!("{id}.json"))))? else { return Ok(None) };
        serde_json::from_slice(&bytes).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn set_heights(&self, key: &str, id: &str, heights: BTreeMap<u32, u32>) -> io::Result<()> {
        let mut meta = self.meta(key, id)?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        meta.heights = heights;
        write_atomic(&self.root.join(key).join(format!("{id}.json")), &serde_json::to_vec(&meta)?)
    }

    /// O que a pessoa escolheu na apresentação, como a página mandou.
    pub fn state(&self, key: &str, id: &str) -> io::Result<Option<String>> {
        let Some(dir) = self.dir(key).filter(|_| valid(id)) else { return Ok(None) };
        absent_is_none(std::fs::read_to_string(dir.join(format!("{id}.state"))))
    }

    /// `false`: a página não existe mais. O que chega se junta ao gravado (`combined`).
    pub fn set_state(&self, key: &str, id: &str, state: &str) -> io::Result<bool> {
        // Dois salvamentos ao mesmo tempo escreveriam no mesmo temporário, e apagar no meio deixaria só as escolhas.
        let _turn = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let Some(dir) = self.dir(key).filter(|_| valid(id)) else { return Ok(false) };
        let Some(mut meta) = self.meta(key, id)? else { return Ok(false) };
        let state = combined(self.state(key, id)?.as_deref(), state);
        write_atomic(&dir.join(format!("{id}.state")), state.as_bytes())?;
        if key == KEPT {
            // Em uso, ela não é a mais antiga que sai.
            meta.created = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            write_atomic(&dir.join(format!("{id}.json")), &serde_json::to_vec(&meta)?)?;
        }
        Ok(true)
    }

    /// Copia a apresentação para as guardadas, no lugar da cópia anterior da mesma página. `None`: ela não existe mais.
    pub fn keep(&self, key: &str, id: &str, session: &str, state: Option<&str>) -> io::Result<Option<String>> {
        let Some(mut meta) = self.meta(key, id)? else { return Ok(None) };
        let _turn = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let saved = self.state(key, id)?;
        let dir = self.kept_dir();
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?; }
        // O id da própria página: a cópia que parou no meio é refeita no mesmo lugar.
        let copy = self.kept_copy(id)?.unwrap_or_else(|| id.to_owned());
        // A cópia pode ter sido aberta e respondida em "Anteriores": o que chega se junta às escolhas dela.
        let base = self.state(KEPT, &copy)?.or(saved);
        let state = match state { Some(s) => Some(combined(base.as_deref(), s)), None => base };
        meta.created = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        meta.kept_from = Some(KeptFrom { session: session.to_owned(), page: id.to_owned() });
        // O documento de uma página publicada não muda: só a primeira escolha paga a cópia.
        let document = dir.join(format!("{copy}.html"));
        if !document.is_file() {
            let Some(html) = self.html(key, id)? else { return Ok(None) };
            write_atomic(&document, html.as_bytes())?;
        }
        if let Some(state) = state { write_atomic(&dir.join(format!("{copy}.state")), state.as_bytes())?; }
        // Por último: a lista lê os `.json`, e cópia pela metade não aparece.
        write_atomic(&dir.join(format!("{copy}.json")), &serde_json::to_vec(&meta)?)?;
        for (old, _) in self.kept()?.into_iter().skip(KEPT_MAX) { self.remove_kept(&old)?; }
        Ok(Some(copy))
    }

    /// A cópia guardada de uma página publicada.
    pub fn kept_copy(&self, page: &str) -> io::Result<Option<String>> {
        Ok(self.kept()?.into_iter().find(|(_, m)| m.kept_from.as_ref().is_some_and(|k| k.page == page)).map(|(copy, _)| copy))
    }

    /// As guardadas, da mais nova para a mais antiga.
    pub fn kept(&self) -> io::Result<Vec<(String, PageMeta)>> {
        let Some(entries) = absent_is_none(std::fs::read_dir(self.kept_dir()))? else { return Ok(Vec::new()) };
        let mut out: Vec<(String, PageMeta)> = entries.flatten().filter_map(|e| {
            let path = e.path();
            if path.extension()? != "json" { return None; }
            let id = path.file_stem()?.to_str()?.to_owned();
            match std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                Some(meta) => Some((id, meta)),
                None => { tracing::warn!(file = %path.display(), "apresentação guardada ilegível, fora da lista"); None }
            }
        }).collect();
        out.sort_by(|a, b| b.1.created.cmp(&a.1.created).then_with(|| a.0.cmp(&b.0)));
        Ok(out)
    }

    pub fn forget(&self, id: &str) -> io::Result<()> {
        if !valid(id) { return Ok(()); }
        // `keep` no meio deixaria a cópia na lista sem o documento.
        let _turn = self.files.lock().unwrap_or_else(|e| e.into_inner());
        self.remove_kept(id)
    }

    fn remove_kept(&self, id: &str) -> io::Result<()> {
        for kind in ["json", "html", "state"] { absent_is_none(std::fs::remove_file(self.kept_dir().join(format!("{id}.{kind}"))))?; }
        Ok(())
    }

    pub fn shot_path(&self, key: &str, id: &str, theme: Theme, width: u32) -> PathBuf {
        self.root.join(key).join(format!("{id}.{}.{width}.png", theme.as_str()))
    }

    /// Print do rascunho, um por id, fora do cache que os clientes leem.
    pub fn draft_shot_path(&self, key: &str, id: &str) -> PathBuf { self.root.join(key).join(format!("{id}.draft.png")) }

    /// Apaga a pasta cujo transcript não está vivo há `GONE_AFTER`, e rascunhos com mais de `DRAFT_TTL`.
    /// Os dois lados são comparados canonicalizados: `~/.claude-<conta>` é link do `~/.claude`.
    pub fn sweep(&self, live_jsonl: &HashSet<String>, now: SystemTime) {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return };
        let live: HashSet<String> = live_jsonl.iter().map(|p| canonical(p)).collect();
        let mut absent = self.absent_since.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen = HashSet::new();
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) { continue; }
            let key = entry.file_name().to_string_lossy().into_owned();
            let dir = entry.path();
            seen.insert(key.clone());
            // Dono ilegível não é dono ausente: apagaria as páginas de uma sessão viva.
            let owner = match absent_is_none(std::fs::read_to_string(dir.join("jsonl"))) {
                Ok(o) => o.unwrap_or_default(),
                Err(e) => { tracing::warn!(key = %key, "dono das páginas ilegível, pasta mantida: {e}"); continue; }
            };
            if live.contains(&canonical(owner.trim())) { absent.remove(&key); self.drop_old_drafts(&dir, now); continue; }
            let since = *absent.entry(key.clone()).or_insert(now);
            if now.duration_since(since).unwrap_or_default() >= GONE_AFTER {
                if let Err(e) = std::fs::remove_dir_all(&dir) { tracing::warn!(key = %key, "páginas da sessão não apagadas: {e}"); }
                absent.remove(&key);
            }
        }
        absent.retain(|k, _| seen.contains(k));
    }

    /// Rodada pulada (lista incerta) zera a contagem: a ausência só vale medida em rodadas certas seguidas.
    pub fn forget_absences(&self) { self.absent_since.lock().unwrap_or_else(|e| e.into_inner()).clear(); }

    fn drop_old_drafts(&self, dir: &std::path::Path, now: SystemTime) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") { continue; }
            let Some(meta) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<PageMeta>(&b).ok()) else { continue };
            let age = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs().saturating_sub(meta.created);
            if meta.draft && age >= DRAFT_TTL.as_secs() {
                let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_owned();
                for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    if f.file_name().to_string_lossy().starts_with(&format!("{id}."))
                        && let Err(e) = std::fs::remove_file(f.path()) {
                        tracing::warn!(file = %f.path().display(), "rascunho velho não apagado: {e}");
                    }
                }
            }
        }
    }
}

/// Se a pessoa fez algo na apresentação: mudar de cena e o texto padrão de uma peça não contam.
pub fn answered(state: &Value) -> bool {
    state["touched"].as_array().is_some_and(|touched| touched.iter().any(|path| path[1].is_string() && path[2] != true))
}

fn overtaken(saved: &Value, new: &Value) -> bool {
    saved["turn"]["doc"].is_string() && saved["turn"]["doc"] == new["turn"]["doc"] && saved["turn"]["n"].as_u64() > new["turn"]["n"].as_u64()
}

/// As escolhas que ficam. `turn` é o documento aberto e o número do pedido: do mesmo documento, o pedido mais velho que chega
/// depois não vale. `touched` é o que mudou neste documento, `[seção, chave]`: o resto pode ter sido respondido em outro
/// aparelho com a apresentação aberta, e fica. O terceiro valor marca o texto padrão de uma peça que ninguém respondeu, que
/// só entra onde não há nada.
fn combined(saved: Option<&str>, incoming: &str) -> String {
    let Ok(mut new) = serde_json::from_str::<Value>(incoming) else { return incoming.to_owned() };
    let touched = new.as_object_mut().and_then(|state| state.remove("touched"));
    let Some(mut out) = saved.and_then(|s| serde_json::from_str::<Value>(s).ok()).filter(Value::is_object) else { return new.to_string() };
    if overtaken(&out, &new) { return out.to_string(); }
    let Some(Value::Array(touched)) = touched else { return new.to_string() };
    for path in touched {
        let Some(section) = path[0].as_str() else { continue };
        let Some(key) = path[1].as_str() else { out[section] = new[section].clone(); continue };
        if !out[section].is_object() { out[section] = json!({}); }
        let slot = out[section].as_object_mut().expect("objeto");
        if path[2] == true && slot.contains_key(key) { continue; }
        match new[section].get(key) {
            Some(value) => { slot.insert(key.to_owned(), value.clone()); }
            None => { slot.remove(key); }
        }
    }
    out["turn"] = new["turn"].clone();
    out.to_string()
}

fn absent_is_none<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r { Ok(v) => Ok(Some(v)), Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None), Err(e) => Err(e) }
}

/// Transcript que ainda não existe resolve pela pasta; nada resolvível fica com o texto cru.
fn canonical(path: &str) -> String {
    let p = std::path::Path::new(path);
    std::fs::canonicalize(p).ok()
        .or_else(|| Some(std::fs::canonicalize(p.parent()?).ok()?.join(p.file_name()?)))
        .map_or_else(|| path.to_owned(), |c| c.to_string_lossy().into_owned())
}

pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    // A extensão inteira no nome: `.html`, `.json` e `.state` do mesmo id não dividem o temporário.
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopening_a_file_replaces_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into());
        // Cada abertura num armazenamento novo, como depois de reiniciar o servidor.
        let mut age = 0;
        let mut open = |path: &str| {
            let id = Store::new(dir.path().into()).save_file("k", "/t.jsonl", std::path::Path::new(path), &page()).unwrap();
            age += 1;
            let meta = std::fs::File::options().append(true).open(dir.path().join(format!("k/{id}.json"))).unwrap();
            meta.set_modified(UNIX_EPOCH + Duration::from_secs(age)).unwrap();
            id
        };
        let (first, other, second, third) = (open("/a.html"), open("/b.html"), open("/a.html"), open("/a.html"));
        assert!(store.html("k", &first).unwrap().is_none() && store.meta("k", &first).unwrap().is_none());
        for kept in [other, second, third] { assert!(store.html("k", &kept).unwrap().is_some(), "{kept}"); }
    }

    fn page() -> NewPage { NewPage { html: "<p>x</p>".into(), title: "t".into(), height: None, heights: BTreeMap::new(), draft: false, own_theme: false, url: None, presentation: None } }

    #[test]
    fn a_kept_presentation_outlives_its_session_with_the_choices() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("paginas"));
        let id = s.save("k", "/t.jsonl", &page()).unwrap();
        assert!(s.set_state("k", &id, "{\"scene\":1}").unwrap());
        let copy = s.keep("k", &id, "plink", None).unwrap().unwrap();
        assert_eq!(s.keep("k", &id, "plink", Some("{\"scene\":2}")).unwrap().as_deref(), Some(copy.as_str()), "salvar de novo troca a mesma cópia");
        let seen = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        s.sweep(&HashSet::new(), seen);
        s.sweep(&HashSet::new(), seen + GONE_AFTER);
        assert!(s.html("k", &id).unwrap().is_none());
        assert_eq!(s.kept().unwrap().len(), 1);
        assert_eq!((s.html(KEPT, &copy).unwrap().unwrap(), s.state(KEPT, &copy).unwrap().unwrap()), ("<p>x</p>".into(), "{\"scene\":2}".into()));
        assert_eq!(s.kept_copy(&id).unwrap().as_deref(), Some(copy.as_str()), "a página que sumiu leva à cópia dela");
        s.forget(&copy).unwrap();
        assert!(!s.set_state(KEPT, &copy, "{}").unwrap());
        assert!(s.kept().unwrap().is_empty() && s.html(KEPT, &copy).unwrap().is_none());
    }

    #[test]
    fn a_late_save_does_not_undo_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("paginas"));
        let id = s.save("k", "/t.jsonl", &page()).unwrap();
        let state = |doc: &str, n: u64| format!("{{\"turn\":{{\"doc\":\"{doc}\",\"n\":{n}}}}}");
        for (sent, kept) in [(state("a", 2), state("a", 2)), (state("a", 1), state("a", 2)), (state("b", 1), state("b", 1))] {
            assert!(s.set_state("k", &id, &sent).unwrap());
            assert_eq!(s.state("k", &id).unwrap(), Some(kept));
        }
        let copy = s.keep("k", &id, "s", Some(&state("a", 2))).unwrap().unwrap();
        assert_eq!(s.keep("k", &id, "s", Some(&state("a", 1))).unwrap().as_deref(), Some(copy.as_str()));
        assert_eq!(s.state(KEPT, &copy).unwrap(), Some(state("a", 2)));
    }

    #[test]
    fn answers_given_in_the_copy_survive_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("paginas"));
        let id = s.save("k", "/t.jsonl", &page()).unwrap();
        let state = |doc: &str, key: &str| json!({"values": {key: 1}, "turn": {"doc": doc, "n": 1}, "touched": [["values", key]]}).to_string();
        let copy = s.keep("k", &id, "s", Some(&state("a", "x"))).unwrap().unwrap();
        assert!(s.set_state(KEPT, &copy, &state("b", "y")).unwrap());
        s.keep("k", &id, "s", Some(&state("c", "z"))).unwrap().unwrap();
        let out: Value = serde_json::from_str(&s.state(KEPT, &copy).unwrap().unwrap()).unwrap();
        assert_eq!(out["values"], json!({"x": 1, "y": 1, "z": 1}));
    }

    #[test]
    fn a_copy_that_stopped_half_way_is_redone_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("paginas"));
        let id = s.save("k", "/t.jsonl", &page()).unwrap();
        let kept = dir.path().join("apresentacoes");
        let blocked = kept.join(format!("{id}.json.tmp"));
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(s.keep("k", &id, "s", Some("{}")).is_err() && s.keep("k", &id, "s", Some("{}")).is_err());
        std::fs::rename(&blocked, kept.join("solto")).unwrap();
        s.keep("k", &id, "s", Some("{}")).unwrap().unwrap();
        let documents = std::fs::read_dir(&kept).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "html")).count();
        assert_eq!((documents, s.kept().unwrap().len()), (1, 1));
    }

    #[test]
    fn only_an_answer_counts_and_the_oldest_copies_leave() {
        assert!(!answered(&json!({"touched": [["scene"], ["more", "p", true]]})) && answered(&json!({"touched": [["scene"], ["ok", "0"]]})));
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("paginas"));
        for _ in 0..KEPT_MAX + 2 {
            let id = s.save("k", "/t.jsonl", &page()).unwrap();
            s.keep("k", &id, "s", Some("{}")).unwrap().unwrap();
        }
        let kept = s.kept().unwrap();
        assert_eq!(kept.len(), KEPT_MAX);
        assert!(kept.iter().all(|(id, _)| s.html(KEPT, id).unwrap().is_some()));
    }

    #[test]
    fn two_devices_keep_what_each_one_answered() {
        let phone = json!({"scene": 3, "values": {"a": 9, "b": 1}, "more": {"p": ["padrão"], "q": ["padrão"]}, "turn": {"doc": "celular", "n": 1},
            "touched": [["scene"], ["values", "b"], ["values", "gone"], ["more", "p", true], ["more", "q", true]]});
        let desktop = json!({"scene": 1, "values": {"a": 2, "gone": 1}, "more": {"p": ["respondida"]}, "turn": {"doc": "desktop", "n": 5}});
        let out: Value = serde_json::from_str(&combined(Some(&desktop.to_string()), &phone.to_string())).unwrap();
        assert_eq!(out, json!({"scene": 3, "values": {"a": 2, "b": 1}, "more": {"p": ["respondida"], "q": ["padrão"]}, "turn": {"doc": "celular", "n": 1}}));
        let first: Value = serde_json::from_str(&combined(None, &phone.to_string())).unwrap();
        assert_eq!((first["values"].clone(), first.get("touched")), (json!({"a": 9, "b": 1}), None));
    }

    #[test]
    fn save_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        let id = s.save("abc-1", "/t/abc-1.jsonl", &page()).unwrap();
        assert_eq!(s.html("abc-1", &id).unwrap().unwrap(), "<p>x</p>");
        assert_eq!(s.meta("abc-1", &id).unwrap().unwrap().title, "t");
        let id = s.save("abc-1", "/t/abc-1.jsonl", &NewPage { own_theme: true, ..page() }).unwrap();
        assert!(s.meta("abc-1", &id).unwrap().unwrap().own_theme);
    }

    #[test]
    fn only_a_missing_file_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        let id = s.save("k", "/t/k.jsonl", &page()).unwrap();
        assert!(s.meta("k", "0123abcd").unwrap().is_none());
        assert!(s.html("k", "0123abcd").unwrap().is_none());
        std::fs::write(dir.path().join(format!("k/{id}.json")), "{corrompido").unwrap();
        assert_eq!(s.meta("k", &id).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(s.set_heights("k", &id, BTreeMap::new()).is_err());
        std::fs::remove_file(dir.path().join(format!("k/{id}.html"))).unwrap();
        std::fs::create_dir(dir.path().join(format!("k/{id}.html"))).unwrap();
        assert!(s.html("k", &id).is_err(), "html ilegível não é página expirada");
    }

    #[test]
    fn unreadable_owner_keeps_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        s.save("k", "/t/k.jsonl", &page()).unwrap();
        std::fs::remove_file(dir.path().join("k/jsonl")).unwrap();
        std::fs::create_dir(dir.path().join("k/jsonl")).unwrap();
        let t0 = SystemTime::now();
        s.sweep(&HashSet::new(), t0);
        s.sweep(&HashSet::new(), t0 + GONE_AFTER * 2);
        assert!(dir.path().join("k").exists());
    }

    #[test]
    fn url_page_keeps_only_meta() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        let url = Some("http://localhost:3000/cidades".to_owned());
        let id = s.save("k", "/t/k.jsonl", &NewPage { html: String::new(), url: url.clone(), ..page() }).unwrap();
        assert!(s.html("k", &id).unwrap().is_none());
        assert_eq!(s.meta("k", &id).unwrap().unwrap().url, url);
    }

    #[test]
    fn old_meta_follows_app_theme() {
        let m: PageMeta = serde_json::from_str(r#"{"title":"t","height":null,"heights":{},"created":1,"draft":false}"#).unwrap();
        assert!(!m.own_theme && m.url.is_none());
    }

    #[test]
    fn rejects_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        assert!(s.save("../x", "/t", &page()).is_err());
        assert!(s.html("abc", "../../etc/passwd").unwrap().is_none());
    }

    #[test]
    fn sweep_waits_before_deleting() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        s.save("k", "/t/k.jsonl", &page()).unwrap();
        let t0 = SystemTime::now();
        s.sweep(&HashSet::new(), t0);
        assert!(dir.path().join("k").exists());
        s.sweep(&HashSet::new(), t0 + GONE_AFTER + Duration::from_secs(1));
        assert!(!dir.path().join("k").exists());
    }

    #[test]
    fn skipped_round_restarts_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        s.save("k", "/t/k.jsonl", &page()).unwrap();
        let t0 = SystemTime::now();
        s.sweep(&HashSet::new(), t0);
        s.forget_absences();
        s.sweep(&HashSet::new(), t0 + GONE_AFTER + Duration::from_secs(1));
        assert!(dir.path().join("k").exists(), "primeira rodada certa depois da pausa só começa a contar");
    }

    #[test]
    fn sweep_ignores_loose_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("solto"), "").unwrap();
        let s = Store::new(dir.path().into());
        let t0 = SystemTime::now();
        s.sweep(&HashSet::new(), t0);
        s.sweep(&HashSet::new(), t0 + GONE_AFTER * 2);
        assert!(dir.path().join("solto").exists());
    }

    #[test]
    fn sweep_keeps_live_session() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().into());
        s.save("k", "/t/k.jsonl", &page()).unwrap();
        let live: HashSet<String> = ["/t/k.jsonl".to_owned()].into();
        let t0 = SystemTime::now();
        s.sweep(&live, t0);
        s.sweep(&live, t0 + GONE_AFTER * 2);
        assert!(dir.path().join("k").exists());
    }

    #[cfg(unix)]
    #[test]
    fn sweep_matches_owner_through_symlinked_account_dir() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("claude");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("k.jsonl"), "").unwrap();
        std::os::unix::fs::symlink(&real, dir.path().join("claude-conta")).unwrap();
        let s = Store::new(dir.path().join("paginas"));
        s.save("k", dir.path().join("claude-conta/k.jsonl").to_str().unwrap(), &page()).unwrap();
        let live: HashSet<String> = [real.join("k.jsonl").to_string_lossy().into_owned()].into();
        let t0 = SystemTime::now();
        s.sweep(&live, t0);
        s.sweep(&live, t0 + GONE_AFTER * 2);
        assert!(dir.path().join("paginas/k").exists());
    }
}
