//! Cookies que o perfil gravou com a chave do chaveiro, regravados com a chave fixa (`--password-store=basic`). O
//! Chromium com a chave fixa descarta na primeira abertura o que não consegue ler, então o banco antigo é copiado antes
//! de o processo subir e lido dessa cópia depois, fora da thread da interface.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Mutex, atomic::{AtomicBool, Ordering}},
};

use gpui_kit::BackgroundExecutor;
use serde_json::{Value, json};

use super::pipe::Browser;
use crate::browser::chrome_import::disk::{self, DiskError};

/// Marca do perfil cujos cookies já foram regravados. A cópia só sai na abertura seguinte à marca, depois de regravar de
/// novo o que faltar: os cookies regravados ficam um tempo só na memória do Chromium, e um app que cai nessa janela os
/// perderia junto com a cópia.
const CARRIED: &str = ".cookies-basic";
const COPY: &str = "Cookies.keyring";
/// Carimbo da última sincronização automática dos cookies do Ardia para o perfil do painel.
const ARDIA_SYNC: &str = ".ardia-cookies-sync";

/// Chave de i18n do aviso ao painel quando a regravação falha; mostrado uma vez.
static NOTICE: Mutex<Option<&'static str>> = Mutex::new(None);

pub fn take_notice() -> Option<&'static str> { NOTICE.lock().ok()?.take() }

/// Arquivos que o SQLite pode deixar ao lado do banco com mudanças ainda não juntadas.
const SIDES: [&str; 2] = ["-wal", "-journal"];
/// Tentativas da primeira passada que falharam por motivo passageiro (chaveiro trancado, cookie recusado). Passado
/// isto desiste, para não perguntar ao chaveiro a cada abertura para sempre.
const TRIES: u32 = 3;

/// O banco de cookies de um perfil, na pasta `Default` dele.
pub(super) fn cookies_file(dir: &Path) -> Option<PathBuf> { [dir.join("Network").join("Cookies"), dir.join("Cookies")].into_iter().find(|f| f.is_file()) }

/// Cookie de sessão o Chromium descarta ao fechar, vencido não vale mais, e sem a chave não há valor: os três ficam de fora.
fn lasting(cookies: Vec<Value>) -> Vec<Value> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    cookies.into_iter().filter(|c| c.get("__locked").is_none() && c["expires"].as_f64().is_some_and(|e| e > now)).collect()
}

/// Só os que o navegador ainda não tem: quem já logou de novo no motor novo tem o cookie mais recente, e o antigo não o sobrescreve.
async fn missing(browser: &Browser, cookies: Vec<Value>) -> Result<Vec<Value>, String> {
    let reply = browser.call(None, "Storage.getCookies", json!({})).await?;
    let present: HashSet<(String, String, String)> = reply["cookies"].as_array().into_iter().flatten().filter_map(|c| Some((
        c["name"].as_str()?.to_owned(), c["domain"].as_str()?.to_owned(), c["path"].as_str()?.to_owned()))).collect();
    Ok(cookies.into_iter().filter(|c| key(c).is_none_or(|k| !present.contains(&k))).collect())
}

/// Antes do processo subir: a cópia a regravar, ou `None` se não há nada a fazer.
pub fn prepare(profile: &Path) -> Option<PathBuf> {
    let dir = profile.join("Default");
    let copy = dir.join(COPY);
    if copy.is_file() { return Some(copy); }
    if profile.join(CARRIED).exists() { return None; }
    let Some(file) = cookies_file(&dir) else {
        mark(profile);
        return None;
    };
    // Os arquivos do lado vão antes e o banco é copiado para o lado e renomeado: uma queda no meio não deixa cópia
    // truncada passando por inteira.
    let tmp = dir.join(format!("{COPY}.tmp"));
    let copied = SIDES.iter().try_for_each(|side| match std::fs::copy(side_of(&file, side), side_of(&copy, side)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }).and_then(|_| std::fs::copy(&file, &tmp)).and_then(|_| std::fs::rename(&tmp, &copy));
    match copied {
        Ok(()) => Some(copy),
        Err(e) => { eprintln!("[nav] cookies: copia do banco antigo falhou, os logins antigos se perdem: {e}"); None }
    }
}

/// Depois do aperto de mão: lê a cópia e regrava o que o perfil ainda não tem. A primeira passada grava a marca; a
/// seguinte (`again`) só repõe o que não chegou ao disco e apaga a cópia, sem aviso.
pub async fn run(browser: Rc<Browser>, profile: PathBuf, copy: PathBuf, background: BackgroundExecutor) {
    // Um Chromium que cai e sobe de novo durante a leitura chamaria outra passada sobre a mesma cópia.
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::AcqRel) { return; }
    struct Done;
    impl Drop for Done { fn drop(&mut self) { RUNNING.store(false, Ordering::Release); } }
    let _done = Done;

    let again = profile.join(CARRIED).exists();
    // `sqlite3` e chaveiro bloqueiam (o chaveiro trancado espera a pessoa): longe da interface.
    let source = copy.clone();
    let read = background.spawn(async move { disk::read(&disk::chrome_file(source)) }).await;
    let cookies = match read {
        Ok(cookies) => cookies,
        // A primeira passada já gravou: o que falhar agora não tira login de ninguém.
        Err(e) if again => {
            eprintln!("[nav] cookies: segunda leitura do banco antigo falhou ({}), copia apagada", e.status_key());
            return remove_copy(&copy);
        }
        Err(DiskError::NoSqlite) => {
            // Instalar o sqlite3 resolve, e a falta dele não chega a perguntar ao chaveiro: tenta em toda abertura.
            eprintln!("[nav] cookies: sem sqlite3, os logins antigos esperam na copia");
            return notice("browser_cookies_carry_no_sqlite");
        }
        // Chaveiro trancado (o prazo de espera) ou sem a ferramenta: pode mudar na próxima abertura, até o limite.
        Err(e @ (DiskError::NoKey | DiskError::NoKeyTool)) => {
            eprintln!("[nav] cookies: banco antigo sem chave ({})", e.status_key());
            return retry_or_give_up(&profile, &copy, true);
        }
        Err(e) => {
            eprintln!("[nav] cookies: banco antigo ilegivel ({} {}), logins antigos perdidos", e.status_key(), e.detail());
            give_up(&profile, &copy, true);
            return;
        }
    };
    let cookies_len = cookies.len();
    let locked = cookies.iter().filter(|c| c.get("__locked").is_some()).count();
    let lasting = lasting(cookies);
    let fleeting = cookies_len - locked - lasting.len();
    let missing = match missing(&browser, lasting).await {
        Ok(missing) => missing,
        Err(e) => { eprintln!("[nav] cookies: o perfil novo nao respondeu ({e}), tenta na proxima abertura"); return; }
    };
    let existing = cookies_len - locked - fleeting - missing.len();
    let (total, written) = (missing.len(), set(&browser, &missing).await);
    // Recusa e Chromium que morreu no meio dão o mesmo `written`: sem processo vivo nada é concluído.
    if !browser.alive() {
        eprintln!("[nav] cookies: o Chromium fechou durante a regravacao, tenta na proxima abertura");
        return;
    }
    eprintln!("[nav] cookies do perfil antigo: {written} de {total} regravados, {existing} ja existiam, {fleeting} de sessao ou vencidos, {locked} sem chave");
    if again { return remove_copy(&copy); }
    if total > 0 && written == 0 { return retry_or_give_up(&profile, &copy, false); }
    mark(&profile);
}

/// Quando o Ardia Beta está ligado e o banco `Cookies` dele mudou desde a última sincronização, devolve o caminho e o
/// carimbo novo para sincronizar logo após o aperto de mão (sem tocar nem travar o banco vivo do Ardia).
pub fn prepare_ardia(profile: &Path) -> Option<(PathBuf, String)> {
    if !crate::appearance::get().ardia_browser { return None; }
    let db = crate::browser::chrome_import::ardia_cookies_file()?;
    prepare_ardia_from(profile, &db)
}

fn prepare_ardia_from(profile: &Path, db: &Path) -> Option<(PathBuf, String)> {
    let stamp = ardia_stamp(db)?;
    if std::fs::read_to_string(profile.join(ARDIA_SYNC)).ok().as_deref() == Some(stamp.as_str()) {
        return None;
    }
    Some((db.to_path_buf(), stamp))
}

/// Assinatura leve (mtime + tamanho do `Cookies` e do `-wal`) para só reler quando o Ardia gravou logins novos.
fn ardia_stamp(db: &Path) -> Option<String> {
    let meta = |path: &Path| -> Option<(u64, u32, u64)> {
        let m = std::fs::metadata(path).ok()?;
        let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some((t.as_secs(), t.subsec_nanos(), m.len()))
    };
    let (s, ns, len) = meta(db)?;
    let wal = meta(&side_of(db, "-wal")).map_or_else(String::new, |(ws, wns, wl)| format!("|{ws}:{wns}:{wl}"));
    Some(format!("{s}:{ns}:{len}{wal}"))
}

/// Lê os cookies do perfil do Ardia em disco (funciona com o Ardia fechado ou aberto) e grava no perfil do painel.
pub async fn sync_ardia(browser: Rc<Browser>, profile: PathBuf, ardia_db: PathBuf, stamp: String, background: BackgroundExecutor) {
    static SYNCING: AtomicBool = AtomicBool::new(false);
    if SYNCING.swap(true, Ordering::AcqRel) { return; }
    struct Done;
    impl Drop for Done { fn drop(&mut self) { SYNCING.store(false, Ordering::Release); } }
    let _done = Done;

    let source = ardia_db.clone();
    let read = background.spawn(async move { disk::read(&disk::chrome_file(source)) }).await;
    let cookies = match read {
        Ok(cookies) => cookies,
        Err(e) => {
            eprintln!("[nav] cookies do Ardia nao sincronizados ({}): {}", e.status_key(), e.detail());
            return;
        }
    };
    let total_raw = cookies.len();
    let locked = cookies.iter().filter(|c| c.get("__locked").is_some()).count();
    let lasting = lasting(cookies);
    let fleeting = total_raw - locked - lasting.len();
    let (total, written) = (lasting.len(), set(&browser, &lasting).await);
    if !browser.alive() {
        eprintln!("[nav] cookies do Ardia: o Chromium fechou durante a sincronizacao");
        return;
    }
    if written > 0 {
        super::pipe::ARDIA_WRITES.fetch_add(1, Ordering::AcqRel);
        browser.seed_resolved_proxied(&lasting).await;
    }
    eprintln!("[nav] cookies do Ardia: {written} de {total} sincronizados, {fleeting} de sessao ou vencidos, {locked} sem chave");
    // Se algum cookie veio trancado pelo chaveiro (`locked > 0`), não grava o carimbo para tentar de novo depois que
    // o chaveiro destrancar.
    if locked == 0 && (total == 0 || written > 0) {
        if let Err(e) = std::fs::create_dir_all(&profile).and_then(|_| std::fs::write(profile.join(ARDIA_SYNC), &stamp)) {
            eprintln!("[nav] cookies do Ardia: carimbo nao gravado: {e}");
        }
    }
}

/// Os logins que o assistente próprio tinha no Chromium, no navegador que entrou no lugar dele. `false` quando vale tentar
/// de novo na próxima abertura (chaveiro trancado, sem `sqlite3`).
pub(super) async fn bring(browser: &Browser, cookies: PathBuf, background: &BackgroundExecutor) -> bool {
    let read = background.spawn(async move { disk::read(&disk::chrome_file(cookies)) }).await;
    let cookies = match read {
        Ok(cookies) => cookies,
        Err(e) => {
            crate::log_line(&format!("assistant: logins not brought from Chromium: {} {}", e.status_key(), e.detail()));
            return !matches!(e, DiskError::NoSqlite | DiskError::NoKey | DiskError::NoKeyTool);
        }
    };
    let locked = cookies.iter().any(|c| c.get("__locked").is_some());
    let missing = match missing(browser, lasting(cookies)).await {
        Ok(missing) => missing,
        Err(e) => { crate::log_line(&format!("assistant: logins not brought from Chromium: {e}")); return false; }
    };
    let written = set(browser, &missing).await;
    crate::log_line(&format!("assistant: {written} of {} cookies brought from Chromium", missing.len()));
    // Navegador que caiu no meio também recusa os que faltavam.
    browser.alive() && !locked && (written > 0 || missing.is_empty())
}

/// Conta a tentativa que falhou; no limite, desiste.
fn retry_or_give_up(profile: &Path, copy: &Path, lost: bool) {
    let tries = side_of(copy, ".tries");
    let n = std::fs::read_to_string(&tries).ok().and_then(|t| t.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
    if n >= TRIES { return give_up(profile, copy, lost); }
    let _ = std::fs::write(&tries, n.to_string());
}

fn give_up(profile: &Path, copy: &Path, lost: bool) {
    eprintln!("[nav] cookies: desisti de trazer os logins antigos");
    mark(profile);
    remove_copy(copy);
    if lost { notice("browser_cookies_carry_lost"); }
}

fn side_of(file: &Path, suffix: &str) -> PathBuf { PathBuf::from(format!("{}{suffix}", file.display())) }

fn remove_copy(copy: &Path) {
    for side in SIDES.into_iter().chain([".tries"]) { let _ = std::fs::remove_file(side_of(copy, side)); }
    let _ = std::fs::remove_file(copy);
}

/// O Chromium recusa o lote inteiro por um cookie inválido: aí vai um por um e só os recusados ficam de fora.
async fn set(browser: &Browser, cookies: &[Value]) -> usize {
    if cookies.is_empty() { return 0; }
    if browser.call(None, "Storage.setCookies", json!({"cookies": cookies})).await.is_ok() { return cookies.len(); }
    let mut written = 0;
    for cookie in cookies {
        if browser.call(None, "Storage.setCookies", json!({"cookies": [cookie]})).await.is_ok() { written += 1; }
    }
    written
}

/// (nome, domínio como o `Storage.getCookies` devolve, caminho).
fn key(cookie: &Value) -> Option<(String, String, String)> {
    let domain = match cookie["domain"].as_str() {
        Some(d) => d.to_owned(),
        None => cookie["url"].as_str()?.split_once("://")?.1.split(['/', ':']).next()?.to_owned(),
    };
    Some((cookie["name"].as_str()?.to_owned(), domain, cookie["path"].as_str().unwrap_or("/").to_owned()))
}

fn mark(profile: &Path) {
    if let Err(e) = std::fs::create_dir_all(profile).and_then(|_| std::fs::write(profile.join(CARRIED), "")) {
        eprintln!("[nav] cookies: marca nao gravada, a conversao se repete: {e}");
    }
}

fn notice(key: &'static str) {
    if let Ok(mut n) = NOTICE.lock() { *n = Some(key); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_waits_one_launch_after_the_mark_and_an_empty_profile_is_marked() {
        let profile = std::env::temp_dir().join(format!("hangar-carry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        assert!(prepare(&profile).is_none());
        assert!(profile.join(CARRIED).exists());
        std::fs::remove_file(profile.join(CARRIED)).unwrap();
        std::fs::create_dir_all(profile.join("Default/Network")).unwrap();
        std::fs::write(profile.join("Default/Network/Cookies"), "banco").unwrap();
        std::fs::write(profile.join("Default/Network/Cookies-wal"), "wal").unwrap();
        let copy = prepare(&profile).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"banco");
        assert_eq!(std::fs::read(side_of(&copy, "-wal")).unwrap(), b"wal");
        // Segunda abertura sem marca: a mesma cópia, sem recopiar o banco que o Chromium já reescreveu.
        std::fs::write(profile.join("Default/Network/Cookies"), "novo").unwrap();
        assert_eq!(std::fs::read(prepare(&profile).unwrap()).unwrap(), b"banco");
        // Falha passageira conta tentativas; no limite desiste, marca e apaga a cópia com os arquivos do lado.
        retry_or_give_up(&profile, &copy, false);
        retry_or_give_up(&profile, &copy, false);
        assert!(copy.exists() && !profile.join(CARRIED).exists());
        retry_or_give_up(&profile, &copy, false);
        assert!(!copy.exists() && !side_of(&copy, ".tries").exists() && !side_of(&copy, "-wal").exists());
        assert!(profile.join(CARRIED).exists());
        // Com a marca e sem cópia, nada mais a fazer.
        assert!(prepare(&profile).is_none());
        std::fs::remove_dir_all(&profile).unwrap();
    }

    #[test]
    fn key_matches_what_get_cookies_returns() {
        let host_only = json!({"name": "s", "url": "https://a.com:8443/x", "path": "/x"});
        assert_eq!(key(&host_only), Some(("s".into(), "a.com".into(), "/x".into())));
        let domain = json!({"name": "s", "domain": ".a.com", "path": "/"});
        assert_eq!(key(&domain), Some(("s".into(), ".a.com".into(), "/".into())));
    }

    #[test]
    fn ardia_sync_detects_new_or_changed_db_and_skips_unchanged() {
        let base = std::env::temp_dir().join(format!("hangar-ardia-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let profile = base.join("profile");
        let ardia_db = base.join("ardia/Default/Cookies");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::create_dir_all(ardia_db.parent().unwrap()).unwrap();
        std::fs::write(&ardia_db, "v1").unwrap();

        let (db, stamp) = prepare_ardia_from(&profile, &ardia_db).expect("primeira passada deve sincronizar");
        assert_eq!(db, ardia_db);
        std::fs::write(profile.join(ARDIA_SYNC), &stamp).unwrap();
        assert!(prepare_ardia_from(&profile, &ardia_db).is_none(), "carimbo igual deve pular");

        // Atualização no WAL ou no banco muda o carimbo e agenda nova sincronização.
        std::fs::write(side_of(&ardia_db, "-wal"), "novos-logins").unwrap();
        let (_, stamp2) = prepare_ardia_from(&profile, &ardia_db).expect("WAL novo deve resincronizar");
        assert_ne!(stamp, stamp2);
        let _ = std::fs::remove_dir_all(&base);
    }
}
