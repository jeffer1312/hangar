// crates/hangar-server/src/search/hits.rs
//! A busca por palavra (`search.search` do Python): o índice responde quando está pronto; antes disso,
//! ou com o índice em erro, uma varredura dos transcripts no próprio processo com os tetos do antigo
//! `rg`. Os dois caminhos usam o mesmo parser e o mesmo filtro de reescrita, então devolvem os
//! mesmos trechos com os mesmos ids do histórico.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use rayon::prelude::*;

use hangar_search_hits::{Needles, by_mtime, rank, snippet, whole_in_folded};

use super::{Account, Index, Row, fold, ingest};
use crate::session_open::AgentProvider;

pub use hangar_search_hits::Hit;
pub(crate) use hangar_search_hits::{MAX_HITS, terms, whole};

const PER_FILE: usize = 3;
// Contexto injetado e saída de ferramenta casam muito mais que a conversa: a varredura de um arquivo
// para depois de tantas linhas com o termo, como o `rg -m` fazia.
const MAX_MATCHED_LINES: usize = 200;
const MAX_FILE_BYTES: i64 = 64 * 1024 * 1024;
// Arquivos lidos juntos; o lote seguinte só começa se o teto ainda não fechou.
const SCAN_BATCH: usize = 16;

// Metade dos núcleos, até 4: a passada do índice segue no seu ritmo enquanto a varredura responde.
static POOL: LazyLock<Result<rayon::ThreadPool, String>> = LazyLock::new(|| {
    let threads = std::thread::available_parallelism().map_or(1, usize::from).div_ceil(2).min(4);
    rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("busca-{i}")).build().map_err(|e| e.to_string())
});

/// O pool da varredura; sem ele a varredura segue um arquivo por vez.
pub(super) fn scan_pool<'a>(built: &'a Result<rayon::ThreadPool, String>, index: &Index) -> Option<&'a rayon::ThreadPool> {
    match built {
        Ok(pool) => Some(pool),
        Err(e) => { index.report_once("busca.pool_falhou", "pool", || format!("varredura sem paralelo: {e}")); None }
    }
}

/// Pré-filtro da linha crua: `false` só quando nenhuma mensagem dela pode ter todos os termos. A linha
/// comum não passa pelo parser; a que ele reescreve passa, sozinha. `buf` é reaproveitado entre as linhas.
pub(crate) fn may_match(raw: &[u8], agent: Option<AgentProvider>, needles: &Needles, buf: &mut Vec<u8>) -> bool {
    // Linha acima do teto não vira mensagem (`absorb_events`).
    if raw.len() > ingest::MAX_LINE_BYTES { return false; }
    if let Some(matches) = needles.prefilter(raw, buf) { return matches; }
    // Estado novo: o filtro de reescrita só tira mensagens e o cabeçalho não muda o texto delas.
    let mut st = ingest::FileState::default();
    let msgs = match agent {
        Some(provider) => ingest::absorb_agent_line(&mut st, raw, provider, &[]),
        None => ingest::absorb_line(&mut st, raw, &[]),
    };
    msgs.iter().any(|m| { let text = fold(&m.3); needles.matches(text.as_bytes()) })
}

/// Trechos de `q` em todas as contas Claude e nos outros agentes, na ordem de `order`, até `limit`. `live`:
/// realpath do transcript → nome da sessão viva. Erro: o catálogo de contas não pôde ser lido.
#[cfg(test)]
pub(crate) fn search(index: &Index, q: &str, live: &HashMap<String, String>, limit: usize) -> Result<Vec<Hit>, String> {
    search_in(index, q, live, limit, None)
}

/// O convidado com login: a pasta dele e os nomes de sessão que ele vê.
pub(crate) struct Viewer<'a> {
    pub(crate) root: &'a Path,
    pub(crate) sees: &'a dyn Fn(&str) -> bool,
    store: &'a crate::login_guests::store::Store,
}

/// Roda `run` como o convidado com login `guest` (pasta real e nomes que ele vê); `None` = o dono.
pub(crate) fn as_viewer<T>(store: &crate::login_guests::store::Store, guest: Option<&crate::login_guests::store::Guest>,
    run: impl FnOnce(Option<&Viewer>) -> T) -> T {
    let Some(guest) = guest else { return run(None) };
    let root = hangar_workspace::real(&guest.root);
    let sees = |name: &str| store.visible(Some(guest), name, None);
    run(Some(&Viewer { root: &root, sees: &sees, store }))
}

impl Viewer<'_> {
    fn names(&self, names: &HashMap<String, String>) -> HashMap<String, String> {
        names.iter().filter(|(_, name)| (self.sees)(name)).map(|(k, v)| (k.clone(), v.clone())).collect()
    }
}

/// `search` só com as conversas de pasta dentro da do convidado, sem as contas do dono.
pub(crate) fn search_in(index: &Index, q: &str, live: &HashMap<String, String>, limit: usize, viewer: Option<&Viewer>) -> Result<Vec<Hit>, String> {
    found(index, q, live, limit, false, viewer).map(|(hits, _)| hits)
}

/// `search` e quantas conversas foram consideradas: os transcripts não internos, do índice ou, antes
/// dele, os achados pela varredura (lidos ou não). Casa também o nome da sessão.
#[cfg(test)]
pub(crate) fn search_counted(index: &Index, q: &str, live: &HashMap<String, String>, limit: usize)
    -> Result<(Vec<Hit>, usize), String> {
    search_counted_in(index, q, live, limit, None)
}

/// `search_counted` do convidado; a contagem segue sendo a de todas as conversas.
pub(crate) fn search_counted_in(index: &Index, q: &str, live: &HashMap<String, String>, limit: usize, viewer: Option<&Viewer>)
    -> Result<(Vec<Hit>, usize), String> {
    found(index, q, live, limit, true, viewer)
}

/// `screen`: a busca da tela conta as conversas consideradas e casa o nome; o Perguntar não paga a
/// contagem por termo nem leva ao modelo a mensagem de uma conversa que só o nome trouxe.
fn found(index: &Index, q: &str, live: &HashMap<String, String>, limit: usize, screen: bool, viewer: Option<&Viewer>)
    -> Result<(Vec<Hit>, usize), String> {
    let terms = terms(q);
    if terms.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let seen_live = viewer.map(|v| v.names(live));
    let live = seen_live.as_ref().unwrap_or(live);
    let root = viewer.map(|v| v.root);
    let indexed = index.search_in(&terms, limit, root)
        .and_then(|rows| rows.map(|rows| Ok((rows, if screen { index.conversations()? } else { 0 }))).transpose());
    if indexed.is_ok() { index.recovered("busca.indice_falhou", ""); }
    let mut first = HashSet::new();
    let (hits, considered) = match indexed {
        Ok(Some((mut rows, considered))) => {
            let closed = closed_names(index, viewer);
            if screen {
                let folded: Vec<String> = terms.iter().map(|t| fold(t)).collect();
                first = by_name(index, &mut rows, &folded, live, &closed);
                if let Some(root) = root { rows.retain(|r| inside(root, r.cwd.as_deref())); }
            }
            if let Some(viewer) = viewer { rows.retain(|row| !viewer.store.private_conversation(&row.session_id)); }
            (from_rows(rows, &terms, live, &closed), considered)
        }
        // shortcut: antes do índice pronto a varredura casa só o texto; o nome entra quando ele fica pronto.
        Ok(None) => scan(index, &index.accounts()?, &terms, live, limit, viewer),
        Err(e) => {
            index.report_once("busca.indice_falhou", "", || e.to_string());
            scan(index, &index.accounts()?, &terms, live, limit, viewer)
        }
    };
    let mut hits = rank(hits, &first, limit);
    // A conta e os caminhos das contas são do dono.
    if let Some(viewer) = viewer {
        hits.retain(|hit| !viewer.store.private_conversation(&hit.session_id));
        for hit in &mut hits { hit.conta.clear(); hit.config_dir = None; hit.codex_account = None; }
    }
    Ok((hits, considered))
}

pub(super) fn inside(root: &Path, cwd: Option<&str>) -> bool { cwd.is_some_and(|cwd| crate::archive_list::inside_root(root, cwd)) }

/// Quantas conversas o nome põe à frente: termo comum a muitos nomes ("hangar") não tira os trechos de texto.
const NAMED_FIRST: usize = 10;

/// Todos os termos como palavra inteira no nome, a regra do texto (D28): "tour" não casa "estoura".
fn name_matches(name: &str, folded: &[String]) -> bool { whole(name, folded) }

/// As conversas mais novas cujo nome (o da sessão viva, senão o de fechada) tem os termos vão à frente;
/// as que o texto não trouxe entram pela última mensagem. Devolve as `session_id` delas.
fn by_name(index: &Index, rows: &mut Vec<Row>, folded: &[String], live: &HashMap<String, String>, closed: &HashMap<String, String>)
    -> HashSet<String> {
    let paths: HashSet<&String> = live.keys().chain(closed.keys()).collect();
    let mut named: Vec<(f64, &String)> = paths.into_iter()
        .filter(|p| live.get(*p).or_else(|| closed.get(*p)).is_some_and(|n| name_matches(n, folded)))
        .filter_map(|p| Some((mtime_of(p)?, p))).collect();
    named.sort_by(|a, b| b.0.total_cmp(&a.0));
    let top: HashSet<&String> = named.into_iter().take(NAMED_FIRST).map(|(_, p)| p).collect();
    let reals: Vec<String> = rows.iter().map(|r| crate::list::discover::real(&r.path)).collect();
    let mut first: HashSet<String> = rows.iter().zip(&reals).filter(|(_, p)| top.contains(p)).map(|(r, _)| r.session_id.clone()).collect();
    let missing: HashSet<String> = top.into_iter().filter(|p| !reals.contains(*p)).cloned().collect();
    match index.last_messages(&missing) {
        Ok(new) => {
            index.recovered("busca.nome_falhou", "");
            first.extend(new.iter().map(|r| r.session_id.clone()));
            rows.extend(new);
        }
        Err(e) => index.report_once("busca.nome_falhou", "", || e.to_string()),
    }
    first
}

/// Nomes das sessões fechadas, pelo mesmo leitor do Arquivo; índice sem ambiente não tem nenhum.
fn closed_names(index: &Index, viewer: Option<&Viewer>) -> HashMap<String, String> {
    let closed = index.agents().map(|env| crate::archive_list::closed_names(&env.claude_base)).unwrap_or_default();
    match viewer { Some(viewer) => viewer.names(&closed), None => closed }
}

/// `os.path.getmtime`; `None` = o arquivo sumiu desde que foi visto.
fn mtime_of(path: &str) -> Option<f64> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    Some(match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9,
        Err(e) => -(e.duration().as_secs() as f64 + f64::from(e.duration().subsec_nanos()) * 1e-9),
    })
}

struct Source<'a> { path: &'a str, project: &'a str, session_id: &'a str, cwd: Option<String>, mtime: f64,
    provider: &'a str, config_dir: Option<String>, account: String, codex_account: Option<String>, preview: &'a str }

/// Sessões vivas e fechadas, pelo realpath do transcript.
struct Names<'a> { live: &'a HashMap<String, String>, closed: &'a HashMap<String, String> }

fn hit(src: &Source, names: &Names, terms: &[String], (event_id, role, ts, text): ingest::Message) -> Hit {
    let real = crate::list::discover::real(src.path);
    let session_name = names.live.get(&real).cloned();
    let folded: Vec<String> = terms.iter().map(|t| fold(t)).collect();
    Hit {
        project: src.project.to_owned(), session_id: src.session_id.to_owned(), live: session_name.is_some(), session_name,
        cwd: src.cwd.clone(), line: snippet(&text, terms), mtime: src.mtime, role: Some(role.to_owned()),
        event_id: Some(event_id), ts, provider: src.provider.to_owned(), conta: src.account.clone(),
        config_dir: src.config_dir.clone(), codex_account: src.codex_account.clone(), whole: whole(&text, &folded),
        name: names.closed.get(&real).cloned(), preview: Some(src.preview.to_owned()).filter(|p| !p.is_empty()),
    }
}

fn from_rows(rows: Vec<Row>, terms: &[String], live: &HashMap<String, String>, closed: &HashMap<String, String>) -> Vec<Hit> {
    let names = Names { live, closed };
    let mut mtimes: HashMap<String, Option<f64>> = HashMap::new();
    let mut hits = Vec::new();
    for row in rows {
        let Some(mtime) = *mtimes.entry(row.path.clone()).or_insert_with(|| mtime_of(&row.path)) else { continue };
        let src = Source { path: &row.path, project: &row.project, session_id: &row.session_id, cwd: row.cwd.clone(), mtime,
            provider: &row.provider, config_dir: row.config_dir.clone(), account: row.account.clone(), codex_account: row.codex_account.clone(),
            preview: &row.preview };
        let role: &'static str = if row.role == "user" { "user" } else { "assistant" };
        hits.push(hit(&src, &names, terms, (row.event_id, role, row.ts, row.text)));
    }
    by_mtime(&mut hits);
    hits
}

/// A varredura de antes do índice pronto: arquivo mais novo primeiro, até 3 por arquivo; para quando
/// as conversas com palavra inteira já enchem `limit`. Devolve também quantas conversas não internas achou.
fn scan(index: &Index, accounts: &[Account], terms: &[String], live: &HashMap<String, String>, limit: usize, viewer: Option<&Viewer>) -> (Vec<Hit>, usize) {
    scan_with(index, accounts, terms, live, limit, true, viewer)
}

/// `fast`: pré-filtro da linha crua e lotes de arquivos em paralelo; sem ele, um arquivo por vez com o
/// parser em toda linha (a referência dos testes de equivalência).
pub(super) fn scan_with(index: &Index, accounts: &[Account], terms: &[String], live: &HashMap<String, String>, limit: usize, fast: bool,
    viewer: Option<&Viewer>) -> (Vec<Hit>, usize) {
    let closed = closed_names(index, viewer);
    let names = Names { live, closed: &closed };
    let agents = index.agents();
    let (files, _, _) = ingest::discover(accounts, agents, index, &|_| None);
    // shortcut: o rollout transferido do Claude só entra pelo índice (fronteira e ids do composto); antes
    // dele pronto, a varredura não o lê.
    let mut order: Vec<_> = files.iter().filter(|(_, f)| f.transfer.is_none() && viewer.is_none_or(|v| !v.store.private_conversation(&f.sid))).filter(|(path, f)| f.stat.size <= MAX_FILE_BYTES || {
        index.report_once("busca.arquivo_grande", path, || format!("{path}: {} bytes, fora da varredura", f.stat.size));
        false
    }).collect();
    order.sort_by(|a, b| b.1.stat.mtime_ns.cmp(&a.1.stat.mtime_ns).then(a.0.cmp(b.0)));
    let folded: Vec<String> = terms.iter().map(|t| fold(t)).collect();
    // O primeiro dos mais longos, como o `max(t, key=len)` que escolhia o termo do `rg`.
    let longest = (1..terms.len()).fold(0, |best, k| if terms[k].chars().count() > terms[best].chars().count() { k } else { best });
    let longest = &folded[longest];
    let prefixes = ingest::internal_prefixes();
    let needles = fast.then(|| Needles::new(&folded));
    let read = |&(path, found): &(&String, &ingest::Found)| {
        let agent = AgentProvider::parse(found.provider).filter(|p| *p != AgentProvider::Claude);
        (agent, scan_file(path, agent, found.cwd.clone(), &folded, longest, &prefixes, needles.as_ref()))
    };
    let mut hits = Vec::new();
    // Trechos de conversas com palavra inteira: só eles param a leitura (D28).
    let mut led = 0;
    // Interna ou não, pelo que esta varredura leu; o resto pelo que o índice já sabe.
    let mut internal: HashMap<&str, bool> = HashMap::new();
    for batch in order.chunks(if fast { SCAN_BATCH } else { 1 }) {
        if led >= limit { break; }
        let read: Vec<_> = match fast.then(|| scan_pool(&POOL, index)).flatten() {
            Some(pool) => pool.install(|| batch.par_iter().map(read).collect()),
            None => batch.iter().map(read).collect(),
        };
        for (&(path, found), (agent, scanned)) in batch.iter().zip(read) {
            if led >= limit { break; }
            if let Ok((is_internal, _)) = &scanned {
                internal.insert(path.as_str(), *is_internal);
                // Voltou a abrir: a próxima falha dele vai ao diário de novo.
                index.recovered("busca.transcript_ilegivel", path);
            }
            let scanned = match scanned {
                Ok((_, Some(scanned))) => scanned,
                Ok((_, None)) => continue,
                Err(e) => { index.report_once("busca.transcript_ilegivel", path, || format!("{path}: {e}")); continue }
            };
            // Conversa fora da pasta do convidado não ocupa vaga do teto dele.
            if viewer.is_some_and(|v| !inside(v.root, scanned.cwd.as_deref())) { continue; }
            let Some(mtime) = mtime_of(path) else { continue };
            // Pi e omp: a credencial do modelo lido até aqui, como a passada do índice faz.
            let account = match (agent, &scanned.model, agents) {
                (Some(AgentProvider::Pi | AgentProvider::Omp), Some(model), Some(env)) =>
                    crate::provider_accounts::pi_account(env, Some(model.as_str())).unwrap_or_default(),
                _ => found.account.clone(),
            };
            let src = Source { path, project: &found.project, session_id: &found.sid, cwd: scanned.cwd, mtime,
                provider: found.provider, config_dir: found.config_dir.clone(), account, codex_account: found.codex_account.clone(),
                preview: &scanned.preview };
            let new: Vec<Hit> = scanned.messages.into_iter().map(|m| hit(&src, &names, terms, m)).collect();
            if new.iter().any(|h| h.whole) { led += new.len(); }
            hits.extend(new);
        }
    }
    by_mtime(&mut hits);
    // Pelo critério do índice: toda conversa não interna, lida ou não antes de a leitura parar.
    let known_internal = index.internal_paths();
    let considered = files.keys().filter(|path| match internal.get(path.as_str()) {
        Some(is_internal) => !is_internal,
        None => !known_internal.contains(path.as_str()),
    }).count();
    (hits, considered)
}

/// `messages`: os de palavra inteira antes, até 3. `preview`: a do cabeçalho, como o índice guarda.
struct Scanned { messages: Vec<ingest::Message>, cwd: Option<String>, model: Option<String>, preview: String }

/// Se a conversa é interna do Hangar e as mensagens dela com todos os termos (`None` = interna ou
/// sem achado). `agent`: outro agente, lido pelo parser dele, com o `cwd` da descoberta. `needles`:
/// arquivo sem nenhuma linha que passe no pré-filtro só tem o cabeçalho lido pelo parser.
#[allow(clippy::too_many_arguments)]
fn scan_file(path: &str, agent: Option<AgentProvider>, cwd: Option<String>, terms: &[String], longest: &str, prefixes: &[String],
    needles: Option<&Needles>) -> std::io::Result<(bool, Option<Scanned>)> {
    let absorb = |st: &mut ingest::FileState, raw: &[u8]| match agent {
        Some(provider) => ingest::absorb_agent_line(st, raw, provider, prefixes),
        None => ingest::absorb_line(st, raw, prefixes),
    };
    let mut rd = BufReader::new(File::open(path)?);
    if let Some(needles) = needles {
        let (mut raw, mut buf) = (Vec::new(), Vec::new());
        // Só até saber se é interna: a contagem de conversas consideradas não leva as internas.
        let mut head = ingest::FileState { cwd: cwd.clone(), ..Default::default() };
        loop {
            raw.clear();
            if rd.read_until(b'\n', &mut raw)? == 0 { return Ok((head.internal == Some(true), None)); }
            if head.internal.is_none() { absorb(&mut head, &raw); }
            if may_match(&raw, agent, needles, &mut buf) { break; }
        }
        // O parser precisa de todas as linhas: o filtro de reescrita e o cabeçalho têm estado.
        rd.seek(SeekFrom::Start(0))?;
    }
    let mut st = ingest::FileState { cwd, ..Default::default() };
    // Os de palavra inteira e, enquanto eles não enchem o teto, os de pedaço (D28).
    let mut messages: Vec<ingest::Message> = Vec::new();
    let mut pieces: Vec<ingest::Message> = Vec::new();
    let mut held = HashSet::new();
    let mut matched_lines = 0;
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if rd.read_until(b'\n', &mut raw)? == 0 { break; }
        let open = matched_lines < MAX_MATCHED_LINES;
        if raw.len() <= ingest::MAX_LINE_BYTES && fold(&String::from_utf8_lossy(&raw)).contains(longest) {
            matched_lines += 1;
        }
        for msg in absorb(&mut st, &raw) {
            // Cada reenvio de prompt barrado repete o `held:`; o histórico leva um só.
            if (msg.0.starts_with("held:") || msg.0.starts_with("delivery:")) && !held.insert(msg.0.clone()) { continue; }
            if open && messages.len() < PER_FILE {
                let text = fold(&msg.3);
                if terms.iter().all(|t| text.contains(t.as_str())) {
                    if whole_in_folded(&text, terms) { messages.push(msg); } else if pieces.len() < PER_FILE { pieces.push(msg); }
                }
            }
        }
        let collected = messages.len() >= PER_FILE || matched_lines >= MAX_MATCHED_LINES;
        // O cwd é o do cabeçalho, como o índice guarda: a leitura segue até ele fechar.
        if collected && ((messages.is_empty() && pieces.is_empty()) || (st.internal.is_some() && st.head_done)) { break; }
    }
    messages.extend(pieces);
    messages.truncate(PER_FILE);
    let internal = st.internal == Some(true);
    if messages.is_empty() || internal {
        return Ok((internal, None));
    }
    Ok((false, Some(Scanned { messages, cwd: st.cwd, model: st.model, preview: st.preview })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn privacy_guest_cannot_find_a_private_transcript_in_scans_or_index() {
        use crate::login_guests::store::{Guest, Store};
        use std::sync::Arc;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let hangar = home.join(".hangar");
        let dir = home.join(".claude");
        let projects = dir.join("projects");
        let folder = projects.join("-proj");
        std::fs::create_dir_all(&folder).unwrap();
        let catalog = Account {dir, projects, config_dir:None};
        let index = Index::new(&home.join("idx"), Arc::new(move || Ok(vec![catalog.clone()])), Arc::new(|_,_|{}), Default::default());
        let guest = Guest { id:"ana".into(), name:"ana".into(), root:home.clone(), sees_owner:false, owner_sees:false, asks_approval:false };
        let store = Store::new(home.join("guests.json"));
        store.bind_memory(hangar.clone());
        let sid = "00000000-0000-4000-8000-000000000003";
        let message = serde_json::json!({"type":"user", "uuid":"u1","sessionId":sid,"cwd":home,"message":{"role":"user","content":"privadoteste"}});
        std::fs::write(folder.join(format!("{sid}.jsonl")),format!("{message}\n")).unwrap();
        let search = |viewer| as_viewer(&store, viewer, |v| search_in(&index, "privadoteste", &HashMap::new(), 10, v).unwrap());
        assert_eq!(search(Some(&guest)).len(), 1);
        hangar_memory::settings::set(&hangar, true).unwrap();
        hangar_memory::privacy::disclose(&hangar, hangar_memory::privacy::Identity {
            name:"chat",life:"k:one",key:None,sid:Some(sid)
        }).unwrap();
        assert!(search(Some(&guest)).is_empty());
        index.pass(&mut None).unwrap();
        assert!(search(Some(&guest)).is_empty());
        assert_eq!(search(None).len(), 1);
    }

    /// As linhas que cada parser lê, com os dois textos nos campos de mensagem.
    fn shapes(t1: &str, t2: &str) -> Vec<(Option<AgentProvider>, Value)> {
        use serde_json::json;
        let blocks = |kind: &str| json!([{"type": kind, "text": t1}, {"type": kind, "text": t2}]);
        vec![
            (None, json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": t1}})),
            (None, json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": blocks("text")}})),
            (None, json!({"type": "assistant", "uuid": "a1", "message": {"role": "assistant", "content": blocks("text")}})),
            (None, json!({"type": "user", "uuid": "u1", "origin": {"kind": "peer", "body": t1, "name": t2}, "message": {"role": "user", "content": t1}})),
            (None, json!({"type": "queue-operation", "operation": "remove", "content": t1})),
            (None, json!({"type": "system", "content": format!("UserPromptSubmit operation blocked by hook: x Original prompt: {t1}")})),
            (None, json!({"type": "attachment", "uuid": "q1", "attachment": {"type": "queued_command", "prompt": blocks("text")}})),
            (Some(AgentProvider::Codex), json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": blocks("input_text")}})),
            (Some(AgentProvider::Codex), json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": blocks("output_text")}})),
            (Some(AgentProvider::Pi), json!({"type": "message", "id": "n1", "message": {"role": "user", "content": blocks("text")}})),
            (Some(AgentProvider::Kimi), json!({"type": "context.append_message", "message": {"role": "user", "origin": {"kind": "user"}, "id": "m1", "content": blocks("text")}})),
        ]
    }

    /// A regra da varredura numa linha: alguma mensagem dela tem todos os termos dobrados.
    fn accepted(agent: Option<AgentProvider>, raw: &[u8], folded: &[String]) -> bool {
        let prefixes = ingest::internal_prefixes();
        let mut st = ingest::FileState::default();
        let msgs = match agent {
            Some(provider) => ingest::absorb_agent_line(&mut st, raw, provider, &prefixes),
            None => ingest::absorb_line(&mut st, raw, &prefixes),
        };
        msgs.iter().any(|m| { let text = fold(&m.3); folded.iter().all(|t| text.contains(t.as_str())) })
    }

    fn may(raw: &[u8], q: &str) -> bool {
        let folded: Vec<String> = terms(q).iter().map(|t| fold(t)).collect();
        may_match(raw, None, &Needles::new(&folded), &mut Vec::new())
    }

    #[test]
    fn prefilter_reads_case_accents_and_json_escapes() {
        let line = |text: &str, ascii: bool| {
            let v = serde_json::json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": text}});
            format!("{}\n", if ascii { crate::transcript::pyjson::dumps(&v, false) } else { v.to_string() }).into_bytes()
        };
        for ascii in [false, true] {
            assert!(may(&line("Configuração do Login", ascii), "configuracao login"), "ascii={ascii}");
            assert!(may(&line("configuracao", ascii), "CONFIGURAÇÃO"), "ascii={ascii}");
            assert!(may(&line("diga \"olá\" a/b", ascii), "\"ola\" a/b"), "ascii={ascii}");
            assert!(may(&line("emoji 😀 fim", ascii), "😀"), "ascii={ascii}");
            assert!(!may(&line("Configuração", ascii), "login-claude-navegador"), "ascii={ascii}");
            assert!(!may(&line("só um dos termos: login", ascii), "login navegador"), "ascii={ascii}");
        }
        // `#` no lugar da barra do escape: o JSON cru com o `\uXXXX` que o `ensure_ascii` grava.
        let esc = |s: &str| s.replace('#', "\\").into_bytes();
        assert!(may(&esc(r##"{"message":{"content":"a#u00e7#u00e3o"}}"##), "ação"), "escape do JSON");
        assert!(may(&esc(r##"{"message":{"content":"#ud83d#ude00"}}"##), "😀"), "par de surrogates");
        let big = format!("{{\"message\":{{\"content\":\"agulha {}\"}}}}\n", "x".repeat(ingest::MAX_LINE_BYTES));
        assert!(!may(big.as_bytes(), "agulha"), "linha acima do teto não vira mensagem");
        // A deleção do `<system-reminder>` junta os pedaços: o termo só existe depois do parser.
        assert!(may(&line("log<system-reminder>x</system-reminder>in", false), "login"));
    }

    proptest::proptest! {
        #[test]
        fn prefilter_never_drops_a_line_the_rule_accepts(
            parts in proptest::collection::vec(proptest::sample::select(vec![
                "a", "B", "o", "ç", "Ç", "ã", "É", "\u{301}", "\u{212A}", "İ", "ß", "1", "-", "\"", "\\", "/", "_", "😀", " ", "\n",
                "<system-reminder>r</system-reminder>", "[Image #2] ", "<pasted_content id=\"1\">", "</pasted_content id=\"1\">",
                "\u{1b}[31m", "\u{1b}[0m", "<teammate-message teammate_id=\"t\">", "</teammate-message>", "<cross-session-message from-name=\"p\">",
            ]), 0..14),
            split in 0usize..14, start in 0usize..40, len in 1usize..12, ascii: bool,
        ) {
            let cut = split.min(parts.len());
            let (t1, t2) = (parts[..cut].concat(), parts[cut..].concat());
            let whole: Vec<char> = fold(&format!("{t1}{t2}")).chars().collect();
            let q: String = whole.iter().skip(start.min(whole.len())).take(len).collect();
            let folded: Vec<String> = terms(&q).iter().map(|t| fold(t)).collect();
            proptest::prop_assume!(!folded.is_empty());
            for (agent, v) in shapes(&t1, &t2) {
                let text = if ascii { crate::transcript::pyjson::dumps(&v, false) } else { v.to_string() };
                let raw = format!("{text}\n").into_bytes();
                if accepted(agent, &raw, &folded) {
                    proptest::prop_assert!(may_match(&raw, agent, &Needles::new(&folded), &mut Vec::new()), "linha {text} q={q:?}");
                }
            }
        }
    }
}
