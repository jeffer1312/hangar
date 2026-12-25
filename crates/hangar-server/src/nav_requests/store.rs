//! Os pedidos de navegador à espera do app e os bilhetes de página, guardados pela lista de sessões.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use subtle::ConstantTimeEq;
use tokio::sync::Notify;

/// Prazo do pedido que ninguém confirmou: não reabre a aba esquecida depois.
pub const TTL_SECS: f64 = 600.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker { pub url: String, pub ts: f64 }

/// Abre uma página só, com vida de `TTL_SECS`. O link sai no SSE da conversa e fica no marcador: nem a
/// senha nem o token de um aparelho entram nele. A chave nasce com o processo, porque tirada da senha
/// deixaria quem recebe o link testar palpites fora da máquina.
pub struct PageTickets(ring::hmac::Key);

impl PageTickets {
    pub fn random() -> Self {
        Self(ring::hmac::Key::new(ring::hmac::HMAC_SHA256, hangar_core::credentials::token().as_bytes()))
    }

    fn sign(&self, until: u64, name: &str, id: &str) -> String {
        ring::hmac::sign(&self.0, format!("{until}|{name}|{id}").as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn issue(&self, name: &str, id: &str, at: u64) -> String {
        let until = at + TTL_SECS as u64;
        format!("{until}.{}", self.sign(until, name, id))
    }

    pub fn opens(&self, ticket: &str, name: &str, id: &str, at: u64) -> bool {
        let Some((until, tag)) = ticket.split_once('.') else { return false };
        let Ok(until) = until.parse::<u64>() else { return false };
        until > at && bool::from(self.sign(until, name, id).as_bytes().ct_eq(tag.as_bytes()))
    }
}

pub struct NavStore {
    /// `None`: só em memória (bridge de teste sem pastas).
    file: Option<PathBuf>,
    map: Mutex<BTreeMap<String, Marker>>,
    /// Uma gravação por vez, sempre do mapa mais novo.
    writing: Mutex<()>,
    /// Acorda a lista do dono para publicar já, sem esperar o tique.
    pub changed: Notify,
    pub tickets: PageTickets,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub fn file_in(home: &Path) -> PathBuf { home.join(".hangar").join("nav").join("_pendentes.json") }

/// Entradas válidas do arquivo (`_nav_carregar`): `url` texto e `ts` número; o resto some calado.
pub fn parse(raw: &[u8]) -> BTreeMap<String, Marker> {
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(raw) else { return BTreeMap::new() };
    map.into_iter().filter_map(|(name, m)| {
        let url = m.get("url")?.as_str()?.to_owned();
        // `bool` também é `int` no Python: `true` vale 1.
        let ts = m.get("ts").and_then(|t| t.as_f64().or_else(|| t.as_bool().map(f64::from)))?;
        Some((name, Marker { url, ts }))
    }).collect()
}

impl NavStore {
    pub fn load(home: Option<&Path>) -> Self {
        let file = home.map(file_in);
        let mut map = file.as_deref().and_then(|f| std::fs::read(f).ok()).map(|raw| parse(&raw)).unwrap_or_default();
        // A chave do link morreu com o processo anterior, e versão antiga gravava a senha aqui.
        map.retain(|_, m: &mut Marker| !SIGNED_PAGE.is_match(&m.url));
        Self { file, map: Mutex::new(map), writing: Mutex::new(()), changed: Notify::new(), tickets: PageTickets::random() }
    }

    /// Dentro do prazo, por nome; vencer só filtra (a leitura não grava).
    pub fn live(&self, at: f64) -> Vec<(String, Marker)> {
        lock(&self.map).iter().filter(|(_, m)| at - m.ts <= TTL_SECS).map(|(n, m)| (n.clone(), m.clone())).collect()
    }

    pub fn get(&self, name: &str, at: f64) -> Option<Marker> {
        lock(&self.map).get(name).filter(|m| at - m.ts <= TTL_SECS).cloned()
    }

    pub fn put(self: &Arc<Self>, name: &str, url: String, at: f64) -> Marker {
        let marker = Marker { url, ts: at };
        lock(&self.map).insert(name.to_owned(), marker.clone());
        self.saved();
        marker
    }

    /// `true` se havia marcador.
    pub fn confirm(self: &Arc<Self>, name: &str) -> bool {
        let had = lock(&self.map).remove(name).is_some();
        if had { self.saved(); }
        had
    }

    /// Sessão que acabou (fechada, ou outra nasce no nome): a nova não herda o pedido.
    pub fn forget(self: &Arc<Self>, name: &str) { self.confirm(name); }

    pub fn rename(self: &Arc<Self>, old: &str, new: &str) {
        let mut map = lock(&self.map);
        let Some(m) = map.remove(old) else { return };
        map.insert(new.to_owned(), m);
        drop(map);
        self.saved();
    }

    /// Mudou: avisa a lista e grava fora das threads do runtime (sem runtime, aqui mesmo).
    fn saved(self: &Arc<Self>) {
        self.changed.notify_waiters();
        if self.file.is_none() { return; }
        let me = self.clone();
        match tokio::runtime::Handle::try_current() {
            Ok(h) => { h.spawn_blocking(move || me.write()); }
            Err(_) => me.write(),
        }
    }

    fn write(&self) {
        let Some(file) = &self.file else { return };
        let _one = lock(&self.writing);
        let at = now();
        // O vencido sai do arquivo na próxima gravação.
        let body = {
            let mut map = lock(&self.map);
            map.retain(|_, m| at - m.ts <= TTL_SECS);
            serde_json::to_vec(&*map)
        };
        let Ok(body) = body else { return };
        if let Err(e) = write_private(file, &body) {
            tracing::warn!(code = "nav_persist_failed", kind = ?e.kind(), "navegador: pedido não gravado em disco");
        }
    }
}

/// Troca atômica com permissão 600: a url da página de rascunho leva o bilhete dela.
fn write_private(file: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)?; }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let mut f = options.open(&tmp)?;
    f.write_all(body)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, file)
}

pub(super) static SIGNED_PAGE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^http://[^/]+/api/sessions/[^/?#]+/(pages/[A-Za-z0-9_-]{1,128}|visual/[0-9-]{1,40}/compare)\?").unwrap());

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_keeps_only_url_text_and_numeric_ts() {
        let got = parse(br#"{"a":{"url":"u","ts":5},"b":{"url":1,"ts":5},"c":{"url":"u"},"d":{"url":"u","ts":true},"e":"x"}"#);
        assert_eq!(got.keys().collect::<Vec<_>>(), ["a", "d"]);
        assert_eq!(got["d"].ts, 1.0);
        assert!(parse(b"[1]").is_empty());
        assert!(parse(b"nao json").is_empty());
    }

    #[test]
    fn pending_files_keep_only_valid_recent_entries() {
        let cases: [(&str, &[&str]); 5] = [
            (r#"{"a": {"url": "u", "ts": 4000000000.0}, "b": {"url": 1, "ts": 4000000000.0}, "c": {"url": "u"}, "d": {"url": "u", "ts": "1"}, "e": "x", "f": {"url": "u", "ts": 1.0}}"#, &["a"]),
            ("[1]", &[]),
            ("nao json", &[]),
            ("{}", &[]),
            (r#"{"g": {"url": "u", "ts": 4000000000.0, "extra": true}}"#, &["g"]),
        ];
        for (raw, expected) in cases {
            let mut live: Vec<String> = parse(raw.as_bytes()).into_iter()
                .filter(|(_, m)| now() - m.ts <= TTL_SECS).map(|(n, _)| n).collect();
            live.sort();
            assert_eq!(live, expected, "{raw}");
        }
    }

    #[test]
    fn ticket_opens_only_its_page_until_it_expires() {
        let tickets = PageTickets::random();
        let ticket = tickets.issue("s", "a", 1_000);
        let life = TTL_SECS as u64;
        assert!(tickets.opens(&ticket, "s", "a", 1_000));
        assert!(tickets.opens(&ticket, "s", "a", 1_000 + life - 1));
        assert!(!tickets.opens(&ticket, "s", "a", 1_000 + life), "vencido");
        assert!(!tickets.opens(&ticket, "s", "b", 1_000), "outra página");
        assert!(!tickets.opens(&ticket, "t", "a", 1_000), "outra sessão");
        assert!(!PageTickets::random().opens(&ticket, "s", "a", 1_000), "outro processo");
        let (_, tag) = ticket.split_once('.').unwrap();
        assert!(!tickets.opens(&format!("{}.{tag}", 1_000 + 10 * life), "s", "a", 1_000), "prazo trocado à mão");
        for bad in ["", "abc", "1.2.3", "."] {
            assert!(!tickets.opens(bad, "s", "a", 1_000), "{bad:?}");
        }
    }

    #[test]
    fn pending_page_links_do_not_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = file_in(dir.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let url = |tail: &str| format!("http://127.0.0.1:8765/api/sessions/s/pages/a{tail}");
        std::fs::write(&file, json!({
            "senha": {"url": url("?token=senha-antiga"), "ts": now()},
            "bilhete": {"url": url("?page_ticket=1.a"), "ts": now()},
            "site": {"url": "http://localhost:3000/pages/a?b=1", "ts": now()},
        }).to_string()).unwrap();
        let store = NavStore::load(Some(dir.path()));
        assert_eq!(store.live(now()).into_iter().map(|(name, _)| name).collect::<Vec<_>>(), ["site"]);
    }

    #[test]
    fn expired_marker_is_hidden_without_rewriting() {
        let store = Arc::new(NavStore::load(None));
        store.put("a", "http://x".into(), 1000.0);
        assert!(store.get("a", 1000.0 + TTL_SECS).is_some());
        assert!(store.get("a", 1000.0 + TTL_SECS + 0.5).is_none());
        assert!(store.live(1000.0 + TTL_SECS + 0.5).is_empty());
    }

    #[test]
    fn forget_and_rename_follow_the_session() {
        let store = Arc::new(NavStore::load(None));
        store.put("a", "http://x".into(), now());
        store.rename("a", "b");
        assert!(store.get("a", now()).is_none());
        assert_eq!(store.get("b", now()).unwrap().url, "http://x");
        store.forget("b");
        assert!(store.live(now()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private_and_reloads() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(NavStore::load(Some(dir.path())));
        store.put("a", "http://127.0.0.1:1/p?token=s".into(), now());
        let file = file_in(dir.path());
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let again = NavStore::load(Some(dir.path()));
        assert_eq!(again.get("a", now()).unwrap().url, "http://127.0.0.1:1/p?token=s");
    }
}
