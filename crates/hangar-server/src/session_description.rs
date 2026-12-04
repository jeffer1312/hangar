//! Descrição da sessão (`PUT /api/sessions/{name}/description`): o texto curto sob o nome no cabeçalho do
//! chat. Dono pela tela, agente pela tool `session_description` ou `hangar-send --descricao` e CLI externa
//! escrevem pela mesma rota; o texto mora no spec (`SessionSpec::description`) e chega à linha da lista.
//! O servidor não procura texto em conector: sem descrição, o cliente mostra a tarefa do grupo.
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hangar_api::session::SessionRow;
use serde::Deserialize;
use serde_json::json;

use crate::diag::DiagClient;
use crate::list::mux::Mux;
use crate::routes::{AppState, cors, gate};
use crate::session_open::{SessionSpec, record};
use crate::session_write::{detail_body, json_response, session_name};

const EVENT: &str = "session.description";
const UNREADABLE: &str = "description_index_unreadable";
/// O texto aceito tem 160 caracteres; o corpo maior que isso só traz espaço a mais.
const BODY_LIMIT: usize = 16 * 1024;

/// As descrições por casa e por chave: a lista não relê os registros a cada rodada. Lidas uma vez, na
/// primeira consulta da casa que deu certo; a rota mantém o índice. Guardado em `Arc` para a lista ler
/// a cada 1,5 s sem clonar o mapa inteiro.
static DESCRIPTIONS: LazyLock<Mutex<HashMap<PathBuf, Arc<HashMap<String, String>>>>> = LazyLock::new(Mutex::default);
const MARK: &[u8] = b"\"description\"";

/// Leitura que falhou não fica guardada: a consulta seguinte lê de novo.
fn with_index<R>(home: &Path, change: impl FnOnce(&mut HashMap<String, String>) -> R) -> io::Result<R> {
    let mut all = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let index = match all.entry(home.to_owned()) {
        std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) => slot.insert(Arc::new(scan(&record::dir(home))?)),
    };
    Ok(change(Arc::make_mut(index)))
}

/// Remove a descrição da sessão encerrada do índice em memória, se a casa já tiver sido carregada.
pub fn forget(home: &Path, key: &str) {
    let mut all = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(index) = all.get_mut(home) && index.contains_key(key) {
        Arc::make_mut(index).remove(key);
    }
}

/// Leitura compartilhada do índice: no caminho quente só clona o `Arc`, sem `spawn_blocking` nem cópia do mapa.
async fn snapshot(home: &Path) -> io::Result<Arc<HashMap<String, String>>> {
    if let Some(cached) = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner).get(home).cloned() {
        return Ok(cached);
    }
    let at = home.to_owned();
    crate::groups::link_state::blocking(move || {
        let mut all = DESCRIPTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let index = match all.entry(at.clone()) {
            std::collections::hash_map::Entry::Occupied(found) => found.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => slot.insert(Arc::new(scan(&record::dir(&at))?)),
        };
        Ok(Arc::clone(index))
    }).await
}

/// Pasta ausente: nenhuma descrição. Registro estragado fica de fora com aviso: reler não o conserta.
fn scan(dir: &Path) -> io::Result<HashMap<String, String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut found = HashMap::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|x| x != "json") { continue; }
        let bytes = match crate::runtime::queue::read_replaced(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !bytes.windows(MARK.len()).any(|w| w == MARK) { continue; }
        match serde_json::from_slice::<SessionSpec>(&bytes) {
            Ok(spec) => { if let Some(text) = spec.description { found.insert(spec.key, text); } }
            Err(error) => tracing::warn!(path = %path.display(), %error, "descrição: registro ilegível fica fora do índice"),
        }
    }
    Ok(found)
}

/// A chave de registro da linha: a da vida `k:`, ou a `CP_SESSION_KEY` do pane na sessão com terminal.
async fn row_key(mux: &Mux, row: &SessionRow) -> Option<String> {
    match crate::list::links::runtime_key(row.lifecycle_id.as_deref()) {
        Some(key) => Some(key.to_owned()),
        None if !row.headless => crate::session_visibility::fill::pane_key(mux, row).await,
        None => None,
    }
}

/// A descrição de cada linha, pelo spec. A sessão com terminal sem vida `k:` só pergunta a chave ao pane
/// quando alguma sessão tem descrição. Índice que não se lê deixa as linhas sem descrição e vai ao diário.
pub async fn fill_rows(home: &Path, mux: &Mux, rows: &mut [SessionRow], diag: &DiagClient) {
    for row in rows.iter_mut() { row.description = None; }
    let index = match snapshot(home).await {
        Ok(index) => index,
        Err(error) => {
            // A lista roda a cada 1,5 s: o log e o diário recebem uma por minuto.
            if crate::warn_limit::allow(Some(EVENT), UNREADABLE) {
                tracing::warn!(code = UNREADABLE, %error, "descrição: o índice não se leu");
                diag.report(EVENT, "", UNREADABLE, "descricao: o indice nao se leu");
            }
            return;
        }
    };
    if index.is_empty() { return; }
    for row in rows.iter_mut() {
        row.description = row_key(mux, row).await.and_then(|key| index.get(&key).cloned());
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Body { text: String }

/// O corpo lido vira a descrição normalizada (`None` apaga) ou a recusa `(status, código, frase)`.
fn parse(bytes: &[u8]) -> Result<Option<String>, (StatusCode, &'static str, String)> {
    let body: Body = serde_json::from_slice(bytes).map_err(|_| {
        (StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "o corpo precisa ser {\"text\": \"<texto>\"}".to_owned())
    })?;
    hangar_session_open_policy::normalize_description(&body.text).map_err(|_| (StatusCode::UNPROCESSABLE_ENTITY, "description_too_long",
        format!("a descrição passa de {} caracteres", hangar_session_open_policy::DESCRIPTION_MAX_CHARS)))
}

fn refuse(status: StatusCode, code: &str, msg: &str) -> Response { json_response(status, detail_body(code, msg, json!({}))) }

/// Só o dono, como a sugestão de nome; o convidado nunca escreve aqui e nada vai ao Python.
pub async fn route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let mut response = match gate(&st, peer, &req).await {
        Err(e) => crate::auth::unavailable(e),
        Ok((_, false)) => refuse(StatusCode::FORBIDDEN, "description_owner_only", "só o dono escreve a descrição da sessão"),
        Ok((_, true)) => match session_name(req.uri().path()) {
            None => StatusCode::NOT_FOUND.into_response(),
            Some(name) => match axum::body::to_bytes(req.into_body(), BODY_LIMIT).await {
                Err(_) => refuse(StatusCode::UNPROCESSABLE_ENTITY, "description_too_long", "o corpo da descrição é grande demais"),
                Ok(bytes) => match parse(&bytes) {
                    Err((status, code, msg)) => refuse(status, code, &msg),
                    Ok(description) => save(&st, &name, description).await,
                },
            },
        },
    };
    cors(&headers, response.headers_mut());
    response
}

async fn save(st: &AppState, name: &str, description: Option<String>) -> Response {
    let Some(home) = st.list.env().dirs.as_ref().map(|dirs| dirs.home.clone()) else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "list_dirs_missing", "as pastas das sessões não foram configuradas");
    };
    let rows = match st.list.discover(Some(crate::state::monitor::wall_now())).await {
        Ok(rows) => rows,
        Err(e) => return refuse(StatusCode::SERVICE_UNAVAILABLE, e.code, e.detail),
    };
    let Some(row) = rows.iter().find(|row| row.name == name) else {
        return refuse(StatusCode::NOT_FOUND, "erro_sessao_inexistente", "a sessão não existe");
    };
    let no_spec = || refuse(StatusCode::CONFLICT, "description_no_spec", "esta sessão não tem registro onde guardar a descrição");
    let Some(key) = crate::dictation::rename_suggestion::key_of(st, name, row.lifecycle_id.as_deref()).await else { return no_spec() };
    let stored = description.clone();
    match crate::groups::link_state::blocking(move || store(&home, &key, stored.as_deref())).await {
        Ok(true) => {
            // A ausência de chave guardada do pane não pode atrasar a linha em 60 s.
            crate::session_visibility::fill::forget(name);
            st.list.invalidate();
            json_response(StatusCode::OK, json!({"description": description}))
        }
        Ok(false) => no_spec(),
        Err(error) => {
            tracing::warn!(session = %name, %error, "descrição da sessão não gravada");
            st.diag.report(EVENT, name, "description_store_failed", "descricao da sessao nao gravada");
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "description_store_failed", "não foi possível guardar a descrição")
        }
    }
}

/// Gravação e índice sob a mesma trava: duas gravações seguidas não deixam o índice diferente do disco.
/// `false`: a sessão não tem registro.
fn store(home: &Path, key: &str, description: Option<&str>) -> io::Result<bool> {
    with_index(home, |index| {
        if !record::write_description(home, key, description)? { return Ok(false) }
        match description {
            Some(text) => { index.insert(key.to_owned(), text.to_owned()); }
            None => { index.remove(key); }
        }
        Ok(true)
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn spec(key: &str) -> SessionSpec {
        serde_json::from_value(json!({"version": 1, "key": key, "name": "s", "cwd": "/w", "provider": "claude",
            "surface": "headless", "account": {"kind": "default"}, "account_source": "default", "model": null, "effort": null,
            "service_tier": null, "permission_mode": null, "subagent_model": null, "customizations": null, "jev": false,
            "read_only": false, "worktree": null, "creator": null, "created_at": 1.0})).unwrap()
    }

    #[test]
    fn the_body_is_normalized_or_refused() {
        assert_eq!(parse(br#"{"text": "  Tela de\n login  "}"#), Ok(Some("Tela de login".into())));
        assert_eq!(parse(br#"{"text": " \n "}"#), Ok(None), "vazio apaga");
        let code = |bytes: &[u8]| parse(bytes).unwrap_err().1;
        assert_eq!(code(br#"{"text": "x", "extra": 1}"#), "erro_corpo_invalido", "campo desconhecido");
        assert_eq!(code(br#"{"texto": "x"}"#), "erro_corpo_invalido");
        assert_eq!(code(br#"{"text": 3}"#), "erro_corpo_invalido");
        assert_eq!(code(b"nada"), "erro_corpo_invalido");
        let long = serde_json::to_vec(&json!({"text": "a".repeat(161)})).unwrap();
        assert_eq!(parse(&long).unwrap_err(), (StatusCode::UNPROCESSABLE_ENTITY, "description_too_long",
            "a descrição passa de 160 caracteres".to_owned()));
    }

    #[tokio::test]
    async fn the_row_gets_the_description_of_its_spec_and_the_index_follows_the_route() {
        let home = tempfile::tempdir().unwrap();
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        let mut written = spec(&a);
        written.description = Some("Tela de login".into());
        record::write(home.path(), &written).unwrap();
        record::write(home.path(), &spec(&b)).unwrap();
        let mut rows: Vec<SessionRow> = [&a, &b].iter().map(|key| serde_json::from_value(json!({"name": key,
            "lifecycle_id": format!("k:{key}"), "headless": true, "description": "velha"})).unwrap()).collect();
        let mux = Mux::with_program("missing-test-mux", Duration::from_secs(1));
        let diag = DiagClient::new();
        fill_rows(home.path(), &mux, &mut rows, &diag).await;
        assert_eq!(rows.iter().map(|r| r.description.as_deref()).collect::<Vec<_>>(), [Some("Tela de login"), None]);
        assert!(store(home.path(), &b, Some("Revisão do PR")).unwrap());
        assert!(store(home.path(), &a, None).unwrap());
        fill_rows(home.path(), &mux, &mut rows, &diag).await;
        assert_eq!(rows.iter().map(|r| r.description.as_deref()).collect::<Vec<_>>(), [None, Some("Revisão do PR")]);
        assert_eq!(record::read(home.path(), &b).unwrap().unwrap().description.as_deref(), Some("Revisão do PR"));
        assert!(!store(home.path(), &"c".repeat(32), Some("x")).unwrap(), "sem registro não grava");
        // Leitura quente compartilha o mesmo Arc e `forget` remove a entrada da sessão encerrada.
        let s1 = snapshot(home.path()).await.unwrap();
        let s2 = snapshot(home.path()).await.unwrap();
        assert!(Arc::ptr_eq(&s1, &s2));
        forget(home.path(), &b);
        fill_rows(home.path(), &mux, &mut rows, &diag).await;
        assert_eq!(rows.iter().map(|r| r.description.as_deref()).collect::<Vec<_>>(), [None, None]);
    }
}
