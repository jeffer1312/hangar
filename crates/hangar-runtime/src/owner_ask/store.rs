//! O que está gravado em `~/.hangar/owner-asks.json` e o que a lista mostra dele. A escrita pelas rotas fica em `owner_ask`.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use hangar_api::chat::{ChatEvent, ChatKind};
use hangar_api::session::{OwnerAsk, SessionRow};
use hangar_delegation::coord_marker;
use serde::{Deserialize, Serialize};

/// Mensagem que versões antigas mandavam à sessão parada; as conversas gravadas ainda a trazem.
pub const CHECK_PREFIX: &str = "[painel: parada]";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub name: String,
    pub reason: String,
    pub at: f64,
    /// A resposta que a sessão sugeriu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub replies: Vec<String>,
    /// A última vez que a sessão o declarou; repetir com ele aberto não muda `at`.
    #[serde(default)] pub declared: f64,
    /// Até que hora da conversa as mensagens de pessoas já foram conferidas, e quantas delas são dessa mesma hora.
    #[serde(default)] pub read: (f64, usize),
}

/// Escrita que não é do dono (convidado, loop, tarefa agendada), à espera da mensagem dela na conversa, que não diz o autor. Sem
/// `text` vale por qualquer mensagem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GuestMark { pub at: f64, pub text: Option<String> }

/// Por conversa; `guests`, pelo nome da sessão.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub asks: BTreeMap<String, Ask>,
    pub guests: BTreeMap<String, Vec<GuestMark>>,
    /// A hora da resposta que estava na tela quando o dono tocou no X: as opções em letras dela não voltam a marcar a sessão.
    pub dismissed: BTreeMap<String, f64>,
}

/// O que está gravado, por home: a lista consulta a cada rodada, e só este processo escreve.
pub static STORES: Mutex<BTreeMap<PathBuf, Store>> = Mutex::new(BTreeMap::new());

pub fn path(home: &Path) -> PathBuf { home.join(".hangar").join("owner-asks.json") }

/// Arquivo ausente = nenhuma pendência; ilegível é erro, para uma pendência nunca sumir calada.
pub fn load(home: &Path) -> io::Result<Store> {
    match crate::runtime::queue::read_replaced(&path(home)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(e),
    }
}

pub fn with_store<T>(home: &Path, run: impl FnOnce(&mut Store) -> io::Result<T>) -> io::Result<T> {
    let mut all = STORES.lock().unwrap_or_else(|e| e.into_inner());
    if !all.contains_key(home) { all.insert(home.to_owned(), load(home)?); }
    run(all.get_mut(home).ok_or_else(|| io::Error::other("pendências sem carga"))?)
}

/// `change` diz se mexeu; sem mudança, nada é gravado, e sem gravar nada muda na memória.
pub fn update(home: &Path, change: impl FnOnce(&mut Store) -> bool) -> io::Result<bool> {
    with_store(home, |store| {
        let mut next = store.clone();
        if !change(&mut next) { return Ok(false); }
        let file = path(home);
        std::fs::create_dir_all(file.parent().ok_or_else(|| io::Error::other("pasta ausente"))?)?;
        crate::runtime::queue::atomic_write(&file, &serde_json::to_vec(&next)?)?;
        *store = next;
        Ok(true)
    })
}

/// Com folga para o arredondamento do JSON.
pub fn same_time(a: f64, b: f64) -> bool { (a - b).abs() < 0.001 }

pub fn sid_of(row: &SessionRow) -> Option<String> { row.jsonl.as_deref().filter(|j| !j.is_empty()).map(crate::locate::session_key) }

pub const REPLY_MAX_CHARS: usize = 120;

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Só as letras das opções (`A`, `1A 2BC`): a conversa já tem os botões delas, e sozinhas elas não dizem o que será enviado.
pub fn only_letters(reply: &str) -> bool {
    reply.split_whitespace().all(|word| {
        let letters = word.trim_start_matches(|c: char| c.is_ascii_digit()).trim_end_matches(')').as_bytes();
        // Em ordem, como os botões as montam: uma palavra em maiúsculas ("FACA") não é escolha.
        !letters.is_empty() && letters.iter().all(|c| (b'A'..=b'F').contains(c)) && letters.is_sorted_by(|a, b| a < b)
    })
}

/// A última, que é a recomendada: a tela mostra uma só. `None` quando ela passa do limite, porque cortada diria outra coisa.
pub fn clean_replies(raw: &[String]) -> Option<Vec<String>> {
    let last = raw.iter().map(|reply| reply.split_whitespace().collect::<Vec<_>>().join(" ")).rfind(|reply| !reply.is_empty());
    match last {
        Some(reply) if reply.chars().count() > REPLY_MAX_CHARS => None,
        Some(reply) if !only_letters(&reply) => Some(vec![reply]),
        _ => Some(Vec::new()),
    }
}

/// Põe a pendência na linha: quem espera o dono fica marcado, com o pedido no lugar da última resposta. A linha que
/// trabalha leva o pedido sem a sugestão, que só aparece na parada.
pub fn fill_rows(home: &Path, rows: &mut [SessionRow], diag: &crate::diag::DiagClient) {
    let current = with_store(home, |store| {
        // Renomeada fora do Hangar, a sessão ainda é a do pedido: o X e a mensagem do dono o procuram pelo nome.
        if !store.asks.is_empty() {
            for row in rows.iter() {
                if let Some(ask) = sid_of(row).and_then(|sid| store.asks.get_mut(&sid)) && ask.name != row.name { ask.name.clone_from(&row.name); }
            }
        }
        Ok((store.asks.clone(), store.dismissed.clone()))
    });
    let (asks, dismissed) = match current {
        Ok(current) => current,
        Err(e) => {
            if crate::warn_limit::allow(None, "owner_ask_unreadable") {
                tracing::warn!(code = "owner_ask_unreadable", kind = ?e.kind(), "pendências do dono ilegíveis");
                diag.report("rust.owner_ask", "list", "owner_ask_unreadable", "pendências do dono ilegíveis");
            }
            return;
        }
    };
    if asks.is_empty() && dismissed.is_empty() { return; }
    for row in rows {
        let Some(sid) = sid_of(row) else { continue };
        if dismissed.get(&sid).zip(row.last_reply_at).is_some_and(|(seen, at)| same_time(*seen, at)) { row.awaiting_reply = false; }
        let Some(ask) = asks.get(&sid) else { continue };
        // A sugestão só entra com a resposta final escrita, e sem opções em letras nela, que já têm botões na conversa. A gravada por
        // versão anterior ainda não passou pelo filtro.
        let replies = if row.state == "idle" && !row.lettered_options { clean_replies(&ask.replies).unwrap_or_default() } else { Vec::new() };
        row.owner_ask = Some(OwnerAsk { reason: ask.reason.clone(), at: ask.at, replies, behind: (row.last_reply.clone(), row.awaiting_reply) });
        if row.state == "idle" {
            row.awaiting_reply = true;
            row.last_reply = Some(one_line(&ask.reason));
        }
    }
}

/// A sessão espera o dono: opções em letras ou pedido aberto.
pub fn waits_owner(row: &SessionRow) -> bool { row.awaiting_reply || row.owner_ask.is_some() }

/// A conferência, quando é o último pedido da conversa.
pub fn check_at(events: &[(f64, ChatEvent)]) -> Option<usize> {
    let last_user = events.iter().rposition(|(_, ev)| ev.kind == ChatKind::UserMsg);
    last_user.filter(|&i| events[i].1.text.as_deref().is_some_and(|t| t.trim_start().starts_with(CHECK_PREFIX)))
}

/// A resposta interna à conferência não é a última da conversa: a lista mostra a que veio antes dela. Resposta de verdade
/// depois da conferência vale como qualquer outra.
pub fn before_check(events: &[(f64, ChatEvent)]) -> usize {
    let internal = |from: usize| events[from..].iter().rev().filter(|(_, ev)| ev.kind == ChatKind::AssistantMsg)
        .find_map(|(_, ev)| ev.text.as_deref().filter(|t| !t.trim().is_empty())).is_none_or(coord_marker::is_coord_only_reply);
    check_at(events).filter(|&i| internal(i)).unwrap_or(events.len())
}
