use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use hangar_api::assistant::{
    CARD_SESSION_MAX, Card, CardBody, CardState, DismissReason, DoneAction, Filtered, IGNORED_ITEM_MAX, editable_field, IGNORED_MAX, MAX_ATTACHMENTS,
    MAX_INSTRUCTIONS, MAX_MENTIONS, MENTION_LABEL_MAX, Message, MessageKind, Note, OpenCardItem, Opened, PENDING_AFTER_HOURS, Round, RoundCall, RoundOrigin, RoundStatus, RoundTrigger,
    SessionMention, Settings, TASK_MODEL_MAX, TASK_REASON_MAX, TaskReasons, IgnoredContact, WATCHED_CONTACTS_MAX, WatchMode,
    WatchedContact, WhatsappNumber, WhatsappOverview,
};

mod followup;
mod journal;
mod pending;
mod personal;

pub use followup::{FOLLOWUP_MAX_AGE_SECS, FOLLOWUP_RESUMES_MAX, FollowUp, NewFollowUp, followup_topic_key};

pub use journal::{
    JOURNAL_INDEX_MAX, JOURNAL_SEARCH_MAX, JournalEntry, JournalIndexItem, JournalKind, JournalPatch, JournalRecord,
    JournalStatus,
};
pub use pending::{Change, OwnerCallGate, Promise, Track};

/// O que só o fim da rodada sabe: as tools do Hangar que agiram direto, o gasto informado pelo `claude -p` e se ela
/// parou a pedido.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoundOutcome {
    pub actions: Vec<RoundCall>,
    pub cost_usd: Option<f64>,
    /// `Round::stopped`.
    pub stopped: bool,
}

/// Janela máxima da ordem do dono (`owner_request`): últimas 10 mensagens do dono em até 1 hora.
pub const OWNER_REQUEST_WINDOW_LIMIT: usize = 10;
pub const OWNER_REQUEST_MAX_AGE_SECS: i64 = 3600;
/// Prazo de vencimento dos cartões de ação novos. Cartões de tarefa e cartões criados antes da regra não vencem.
pub const ACTION_CARD_TTL_SECS: i64 = 48 * 3600;
/// Mensagem de pessoa nova mais velha que isso não pergunta: o zap repete a mensagem antiga ao favoritar ou fixar.
pub const NEWCOMER_FRESH_SECS: i64 = 15 * 60;
/// A janela dos números do número de agente, e o que os pedidos guardados cobrem.
const WHATSAPP_WEEK_DAYS: i64 = 7;
/// Teto de cartões aceitos numa única operação de ignorar/desfazer em lote.
pub const BATCH_CARD_MAX: usize = 200;
/// Marca na tabela `marks` com o maior `seq` de mensagem já visto pelo dono ao abrir o Assistente.
const SEEN_MARK: &str = "cards_seen_seq";
/// A pendência `u` de `unseen_pendings` já apareceu na conversa até o `seq` ?1: uma mensagem depois de `since` a cita. Sem
/// `since`, o aviso dela já saiu à parte (o recado de uma ligação).
const TOLD: &str = "(u.since IS NULL OR EXISTS (SELECT 1 FROM messages c, json_each(c.body, '$.pendings') j WHERE c.seq > u.since \
    AND c.seq <= ?1 AND j.value = u.id))";

/// Integrações que o dono pode tirar do Assistente.
const EXCLUDED_MAX: usize = 64;
/// Mensagens lidas para os números da semana: mais que isso em 7 dias, as mais velhas ficam de fora.
const OVERVIEW_MESSAGES_MAX: i64 = 5000;
use hangar_scheduled_tasks::{Schedule, next_run};

use crate::{Error, stamp};

/// Rodada mais velha que isso é apagada: o registro só ajuda a entender avisos recentes.
const ROUND_DAYS: i64 = 30;
const PAGE_MAX: usize = 200;
const TEXT_MAX: usize = 32 * 1024;
/// Teto da citação de uma pendência (`Track::quote`), em bytes.
pub const PENDING_QUOTE_MAX: usize = TEXT_MAX;
const NOTE_MAX: usize = 2000;
const NOTES_MAX: usize = 100;
/// Teto do id de um descarte (`Card::dismissal`).
const DISMISSAL_MAX: usize = 64;
const CALLS_MAX: usize = 200;
const CALL_ARGUMENTS_MAX: usize = 2048;

/// Bancos que este processo já recuperou: só a primeira abertura depois da subida recupera. A segunda (duas
/// aberturas que correm, um teste que reabre) não marca como incerta a aprovação que este processo envia agora.
static RECOVERED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

pub struct Store {
    connection: Mutex<Connection>,
    /// O aviso do vencimento de adiamento (`Store::on_pendings_expired`).
    expired: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Store {
    /// A primeira abertura do banco no processo roda o `recover`: o despachante e as rotas só o recebem
    /// recuperado.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando a pasta ou o banco não abrem, ou a recuperação falha.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut recovered = RECOVERED.lock().unwrap_or_else(PoisonError::into_inner);
        let parent = path.parent().ok_or_else(Error::unavailable)?;
        std::fs::create_dir_all(parent).map_err(|_| Error::unavailable())?;
        // A conversa e os argumentos das ações são do dono: a pasta só ele abre, também a criada antes.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).map_err(|_| Error::unavailable())?;
        }
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map_err(|_| Error::unavailable())?;
        let connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_secs(2))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        // FULL: uma queda de energia não perde o `approved` gravado antes do envio, e o cartão não sai duas vezes.
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS messages (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, card_id TEXT UNIQUE, body TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS rounds (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, started INTEGER NOT NULL, body TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY CHECK (id = 1), body TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS marks (name TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS pendings (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, key TEXT NOT NULL UNIQUE, body TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS consumed_owner_orders (message_id TEXT NOT NULL, action TEXT NOT NULL, used_at TEXT NOT NULL, PRIMARY KEY (message_id, action));
                CREATE TABLE IF NOT EXISTS approval_codes (seq INTEGER PRIMARY KEY AUTOINCREMENT, card_id TEXT NOT NULL UNIQUE, asked INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE IF NOT EXISTS zap_ignored (jid TEXT PRIMARY KEY, name TEXT NOT NULL, at TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS zap_requests (seq INTEGER NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (seq, id));
                CREATE TABLE IF NOT EXISTS zap_calls (id TEXT PRIMARY KEY, at INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS zap_owner_calls (pending TEXT PRIMARY KEY, at INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS urgent_pendings (id TEXT PRIMARY KEY);
                CREATE TABLE IF NOT EXISTS unseen_pendings (id TEXT PRIMARY KEY, since INTEGER);
                CREATE INDEX IF NOT EXISTS pendings_state ON pendings(json_extract(body, '$.state'));
                CREATE INDEX IF NOT EXISTS pendings_reply_card ON pendings(json_extract(body, '$.reply_card'));
                CREATE INDEX IF NOT EXISTS pendings_task_card ON pendings(json_extract(body, '$.task_card'));
                CREATE INDEX IF NOT EXISTS messages_round ON messages(json_extract(body, '$.round'));
                CREATE INDEX IF NOT EXISTS messages_card_state ON messages(json_extract(body, '$.card.state')) WHERE card_id IS NOT NULL;
                CREATE INDEX IF NOT EXISTS messages_summary ON messages(seq) WHERE json_extract(body, '$.summary') = 1;
                CREATE INDEX IF NOT EXISTS messages_never ON messages(seq) WHERE json_extract(body, '$.card.dismissed') = 'never';
                CREATE INDEX IF NOT EXISTS messages_later ON messages(seq) WHERE json_extract(body, '$.card.dismissed') = 'later';",
            )?;
        journal::init(&connection)?;
        followup::init(&connection)?;
        personal::init(&connection)?;
        // A tabela criada antes da marca de avisado ganha a coluna.
        if connection.prepare("SELECT asked FROM approval_codes LIMIT 0").is_err() {
            connection.execute("ALTER TABLE approval_codes ADD COLUMN asked INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // E a hora da decisão pelo código, para os números do número de agente.
        if connection.prepare("SELECT decided_at FROM approval_codes LIMIT 0").is_err() {
            connection.execute("ALTER TABLE approval_codes ADD COLUMN decided_at INTEGER", [])?;
        }
        // O -wal e o -shm já existem depois do CREATE; o SQLite copia o modo do banco, e aqui ele fica explícito.
        #[cfg(unix)]
        for suffix in ["-wal", "-shm"] {
            use std::os::unix::fs::PermissionsExt;
            let mut side = path.as_os_str().to_owned();
            side.push(suffix);
            match std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o600)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Error::unavailable()),
                _ => {}
            }
        }
        let store = Self {
            connection: Mutex::new(connection),
            expired: OnceLock::new(),
        };
        if !recovered.contains(path) {
            store.recover(Utc::now())?;
            recovered.insert(path.to_path_buf());
        }
        Ok(store)
    }

    /// Grava uma mensagem; o cartão dela nasce `open`. Texto vazio só com cartão. A linha "nada novo" (`Quiet`) leva as
    /// pendências que seguem abertas (`Message::open_pendings`).
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para texto ou cartão fora dos limites.
    pub fn add_message(
        &self,
        kind: MessageKind,
        text: &str,
        round: Option<&str>,
        card: Option<CardBody>,
        now: DateTime<Utc>,
    ) -> Result<Message, Error> {
        self.insert(new_message(kind, text, round, card, false, now), now)
    }

    /// O registro de uma ação direta do Assistente (`done_action`): a linha `System` com o texto que o cliente antigo mostra
    /// e a ação que o novo desenha.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn add_done(&self, round: Option<&str>, done: DoneAction, now: DateTime<Utc>) -> Result<Message, Error> {
        let mut message = new_message(MessageKind::System, &crate::done_text(&done), round, None, false, now);
        message.done = Some(done);
        self.insert(message, now)
    }

    /// A linha do servidor na conversa quando a rodada mudou a aparência sem dizer: leva o Desfazer dela.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn add_look_line(&self, text: &str, round: &str, look_undo: String, now: DateTime<Utc>) -> Result<Message, Error> {
        let mut message = new_message(MessageKind::System, text, Some(round), None, false, now);
        message.look_undo = Some(look_undo);
        self.insert(message, now)
    }

    /// O `assistant_post`: texto, resumo da manhã (`summary`), as pendências que ele mostra, o que a rodada deixou de
    /// fora e o Desfazer da aparência que ela mudou. Texto vazio só com pendência.
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para texto fora dos limites ou listas grandes demais; `assistant_pending_not_found` (404)
    /// para pendência que não existe.
    #[allow(clippy::too_many_arguments)]
    pub fn add_post(
        &self,
        text: &str,
        round: Option<&str>,
        summary: bool,
        pendings: Vec<String>,
        filtered: Vec<Filtered>,
        look_undo: Option<String>,
        now: DateTime<Utc>,
    ) -> Result<Message, Error> {
        let mut message = new_message(MessageKind::Assistant, text, round, None, summary, now);
        message.look_undo = look_undo;
        let mut seen = BTreeSet::new();
        message.pendings = pendings.into_iter().filter(|id| seen.insert(id.clone())).collect();
        message.filtered = filtered;
        self.insert(message, now)
    }

    /// Mensagem do dono, com os anexos já conferidos pela rota (`POST /api/assistant/uploads`) e as menções de sessão
    /// (`@`) já normalizadas por ela. Texto vazio só com anexo.
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para texto fora dos limites, anexos/menções demais ou campos inválidos.
    pub fn add_owner_message_with_mentions(
        &self,
        text: &str,
        attachments: Vec<String>,
        mentions: Vec<SessionMention>,
        now: DateTime<Utc>,
    ) -> Result<Message, Error> {
        if attachments.len() > MAX_ATTACHMENTS {
            return Err(Error::invalid(format!(
                "A mensagem leva até {MAX_ATTACHMENTS} anexos."
            )));
        }
        if let Some(name) = attachments.iter().find(|name| !short(name, 255)) {
            return Err(Error::invalid(format!("Nome de anexo inválido: '{name}'.")));
        }
        let mentions = clean_mentions(mentions)?;
        let mut message = new_message(MessageKind::Owner, text, None, None, false, now);
        message.attachments = attachments;
        message.mentions = mentions;
        self.insert(message, now)
    }

    /// O único caminho de gravação de mensagem nova.
    fn insert(&self, mut message: Message, now: DateTime<Utc>) -> Result<Message, Error> {
        check_message(&message)?;
        let quiet = message.kind == MessageKind::Quiet;
        if quiet {
            self.expire_due(now)?;
        }
        self.transaction(move |tx| {
            pending::check_cited(tx, &message.pendings, &message.filtered)?;
            if quiet {
                message.open_pendings = Some(u32::try_from(pending::open_count(tx)?).unwrap_or(u32::MAX));
            }
            // Cartão novo do mesmo assunto substitui o anterior ainda aberto.
            if let Some(card) = &message.card
                && let Some(key) = card.topic_key.as_deref()
            {
                supersede_open_tx(tx, &[key.to_owned()], Some(card.id.as_str()), None, now)?;
            }
            insert_row(tx, &message)?;
            Ok(message)
        })
    }

    /// As até `limit` mensagens anteriores a `before` (ou as últimas), da mais velha para a mais nova.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` quando `before` não é uma mensagem gravada.
    pub fn messages(&self, before: Option<&str>, limit: usize) -> Result<Vec<Message>, Error> {
        let limit = i64::try_from(limit.clamp(1, PAGE_MAX)).unwrap_or(1);
        let connection = self.lock()?;
        let cursor = match before {
            Some(id) => message_seq(&connection, id)?,
            None => i64::MAX,
        };
        let mut messages: Vec<Message> = read_bodies(
            &connection,
            "SELECT body FROM messages WHERE seq < ?1 ORDER BY seq DESC LIMIT ?2",
            params![cursor, limit],
        )?;
        messages.reverse();
        Ok(messages)
    }

    /// As até `limit` primeiras mensagens depois de `after`, da mais velha para a mais nova.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` quando `after` não é uma mensagem gravada.
    pub fn messages_after(&self, after: &str, limit: usize) -> Result<Vec<Message>, Error> {
        let limit = i64::try_from(limit.clamp(1, PAGE_MAX)).unwrap_or(1);
        let connection = self.lock()?;
        let cursor = message_seq(&connection, after)?;
        read_bodies(
            &connection,
            "SELECT body FROM messages WHERE seq > ?1 ORDER BY seq LIMIT ?2",
            params![cursor, limit],
        )
    }

    /// A rodada deixou mensagem na conversa (post, cartão, linha de ação direta): sem nenhuma, ela vira "nada novo".
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn round_wrote(&self, round: &str) -> Result<bool, Error> {
        let connection = self.lock()?;
        Ok(connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE json_extract(body, '$.round') = ?1)",
            [round],
            |row| row.get(0),
        )?)
    }

    /// Quantos cartões estão `open`, pelo índice `messages_card_state`, sem ler as mensagens.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn open_card_count(&self) -> Result<usize, Error> {
        let connection = self.lock()?;
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open'",
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    /// O que o dono ainda não viu desde a última abertura do Assistente: os cartões `open` depois de `cards_seen_seq` e
    /// as pendências abertas de `unseen_pendings` que a conversa já mostrou. A pendência cujo assunto já conta por um
    /// cartão não conta de novo.
    /// Sem marca gravada ainda (`0`), conta todos os cartões `open` até a primeira abertura limpar o badge.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn unseen_count(&self) -> Result<usize, Error> {
        let connection = self.lock()?;
        let seen = read_seen_seq(&connection)?;
        let count: i64 = connection.query_row(
            &format!(
                "SELECT (SELECT COUNT(*) FROM messages WHERE card_id IS NOT NULL AND seq > ?2 AND json_extract(body, '$.card.state') = 'open') \
                 + (SELECT COUNT(*) FROM unseen_pendings u CROSS JOIN pendings p ON p.id = u.id WHERE json_extract(p.body, '$.state') = 'open' AND {TOLD} \
                 AND NOT EXISTS (SELECT 1 FROM messages l JOIN messages m ON m.card_id = l.card_id \
                     OR json_extract(m.body, '$.card.topic_key') = json_extract(l.body, '$.card.topic_key') \
                     WHERE l.card_id IN (json_extract(p.body, '$.reply_card'), json_extract(p.body, '$.task_card')) \
                     AND m.card_id IS NOT NULL AND m.seq > ?2 AND json_extract(m.body, '$.card.state') = 'open'))"
            ),
            params![i64::MAX, seen],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or_default())
    }

    /// Avança `cards_seen_seq` até `up_to_seq` (ou o maior `seq` gravado), sem nunca retroceder, e dá como vistas
    /// as pendências mostradas até ali; a que a rodada ainda não escreveu na conversa espera.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn mark_seen(&self, up_to_seq: Option<i64>) -> Result<i64, Error> {
        self.transaction(|tx| {
            let max_seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq), 0) FROM messages", [], |row| row.get(0))?;
            let current = read_seen_seq(tx)?;
            let target = up_to_seq.map_or(max_seq, |seq| seq.clamp(0, max_seq)).max(current);
            tx.execute(
                "INSERT INTO marks(name, value) VALUES(?1, ?2) ON CONFLICT(name) DO UPDATE SET value = excluded.value",
                params![SEEN_MARK, target.to_string()],
            )?;
            tx.execute(
                &format!(
                    "DELETE FROM unseen_pendings AS u WHERE {TOLD} \
                     OR u.id IN (SELECT id FROM pendings WHERE json_extract(body, '$.state') IN ('resolved', 'dismissed'))"
                ),
                params![target],
            )?;
            Ok(target)
        })
    }

    /// Vence cartões de ação ainda `open` cujo `expires_at <= now`; tarefas e cartões sem prazo ficam intactos.
    pub fn expire_due_cards(&self, now: DateTime<Utc>) -> Result<usize, Error> {
        self.transaction(|tx| expire_due_cards_tx(tx, now))
    }

    /// Próximo prazo de vencimento entre cartões de ação abertos, para acordar o vencimento sem outra atividade.
    pub fn next_card_expiry(&self) -> Result<Option<DateTime<Utc>>, Error> {
        let connection = self.lock()?;
        let mut stmt = connection.prepare(
            "SELECT json_extract(body, '$.card.expires_at') FROM messages \
             WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open' \
               AND json_extract(body, '$.card.expires_at') IS NOT NULL",
        )?;
        let mut earliest: Option<DateTime<Utc>> = None;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for raw in rows {
            if let Some(at) = crate::parse_stamp(&raw?) {
                earliest = Some(earliest.map_or(at, |prev| prev.min(at)));
            }
        }
        Ok(earliest)
    }

    /// Lista todos os cartões `open` (do mais novo para o mais velho) com `message_id` e data, após vencer os vencidos.
    pub fn open_card_items(&self, now: DateTime<Utc>) -> Result<Vec<OpenCardItem>, Error> {
        self.expire_due_cards(now)?;
        let connection = self.lock()?;
        let messages: Vec<Message> = read_bodies(
            &connection,
            "SELECT body FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open' ORDER BY seq DESC",
            [],
        )?;
        Ok(messages
            .into_iter()
            .filter_map(|message| {
                let card = message.card?;
                Some(OpenCardItem { message_id: message.id, at: message.at, card })
            })
            .collect())
    }

    /// Fecha cartões abertos cujo `topic_key` esteja em `topic_keys` e bloqueia Desfazer de ocultos do mesmo assunto.
    pub fn supersede_open_by_topic(&self, topic_keys: &[String], by: Option<&str>, now: DateTime<Utc>) -> Result<usize, Error> {
        if topic_keys.is_empty() {
            return Ok(0);
        }
        self.transaction(|tx| supersede_open_tx(tx, topic_keys, by, None, now))
    }

    /// Os cartões ainda `open`, do mais velho para o mais novo.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn open_cards(&self) -> Result<Vec<Card>, Error> {
        let connection = self.lock()?;
        let messages: Vec<Message> = read_bodies(
            &connection,
            // Pelo índice `messages_card_state`: a expressão e o `card_id IS NOT NULL` são os dele.
            "SELECT body FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open' ORDER BY seq",
            [],
        )?;
        Ok(messages
            .into_iter()
            .filter_map(|message| message.card)
            .collect())
    }

    /// O código curto com que o dono decide o cartão `card` pela conversa do WhatsApp do agente. O mesmo cartão guarda o
    /// mesmo código; o seguinte ganha o próximo da sequência, que só cresce (`AUTOINCREMENT`): nenhum código volta.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` para cartão inexistente.
    pub fn approval_code(&self, card: &str) -> Result<String, Error> {
        let connection = self.lock()?;
        card_message(&connection, card)?;
        let known = || connection.query_row("SELECT seq FROM approval_codes WHERE card_id=?1", [card], |row| row.get::<_, i64>(0)).optional();
        // Sem o `INSERT OR IGNORE`: o conflito ignorado também gasta um número da sequência.
        let seq = match known()? {
            Some(seq) => seq,
            None => {
                connection.execute("INSERT INTO approval_codes(card_id) VALUES(?1)", [card])?;
                connection.last_insert_rowid()
            }
        };
        let index = u64::try_from(seq - 1).map_err(|_| Error::unavailable())?;
        Ok(crate::zap::approval_code(index))
    }

    /// Os cartões ainda abertos, com o código, cujo pedido de decisão ainda não chegou ao dono pelo WhatsApp, na ordem dos
    /// códigos: o silêncio e o reinício do servidor não perdem o pedido.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn unasked_approvals(&self, now: DateTime<Utc>) -> Result<Vec<(String, Card)>, Error> {
        self.expire_due_cards(now)?;
        let connection = self.lock()?;
        let mut statement = connection.prepare(
            "SELECT a.seq, m.body FROM approval_codes a JOIN messages m ON m.card_id = a.card_id \
             WHERE a.asked = 0 AND json_extract(m.body, '$.card.state') = 'open' ORDER BY a.seq",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for (seq, body) in rows {
            let index = u64::try_from(seq - 1).map_err(|_| Error::unavailable())?;
            if let Some(card) = parse::<Message>(&body)?.card {
                out.push((crate::zap::approval_code(index), card));
            }
        }
        Ok(out)
    }

    /// O pedido de decisão do cartão chegou ao dono: não sai de novo.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn mark_approval_asked(&self, card: &str) -> Result<(), Error> {
        self.lock()?.execute("UPDATE approval_codes SET asked = 1 WHERE card_id = ?1", [card])?;
        Ok(())
    }

    /// O cartão ainda aberto do código (em qualquer caixa), depois de vencer os vencidos; `None` para código que nenhum
    /// cartão recebeu ou de cartão que já não está aberto.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn open_card_by_code(&self, code: &str, now: DateTime<Utc>) -> Result<Option<Card>, Error> {
        let Some(seq) = crate::zap::approval_index(code).and_then(|index| i64::try_from(index).ok()).and_then(|index| index.checked_add(1)) else {
            return Ok(None);
        };
        self.expire_due_cards(now)?;
        let connection = self.lock()?;
        let card: Option<String> =
            connection.query_row("SELECT card_id FROM approval_codes WHERE seq=?1", [seq], |row| row.get(0)).optional()?;
        let Some(card) = card else { return Ok(None) };
        Ok(card_message(&connection, &card)?.card.filter(|card| card.state == CardState::Open))
    }

    /// O dono decidiu o cartão pelo código no WhatsApp do agente: conta nos números da semana, uma vez por cartão.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn mark_decided_by_text(&self, card: &str, now: DateTime<Utc>) -> Result<(), Error> {
        self.lock()?.execute(
            "UPDATE approval_codes SET decided_at = ?2 WHERE card_id = ?1 AND decided_at IS NULL",
            params![card, now.timestamp()],
        )?;
        Ok(())
    }

    /// Um pedido entregue pelo zap, contado uma vez por `(seq, id)` mesmo quando volta depois de uma falha. Os de antes
    /// da janela saem.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn count_zap_request(&self, seq: i64, id: &str, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            let oldest = (now - Duration::days(WHATSAPP_WEEK_DAYS + 1)).timestamp();
            tx.execute("DELETE FROM zap_requests WHERE at < ?1", [oldest])?;
            tx.execute("INSERT OR IGNORE INTO zap_requests(seq, id, at) VALUES(?1, ?2, ?3)", params![seq, id, now.timestamp()])?;
            Ok(())
        })
    }

    /// Uma ligação atendida pelo número de agente, contada uma vez pelo id dela. As de antes da janela saem.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn count_zap_call(&self, id: &str, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            let oldest = (now - Duration::days(WHATSAPP_WEEK_DAYS + 1)).timestamp();
            tx.execute("DELETE FROM zap_calls WHERE at < ?1", [oldest])?;
            tx.execute("INSERT OR IGNORE INTO zap_calls(id, at) VALUES(?1, ?2)", params![id, now.timestamp()])?;
            Ok(())
        })
    }

    /// Pergunta ao dono se `jid` (que escreveu `text` em `sent_at`, segundos Unix) pode falar com o número de agente:
    /// um cartão de ação `zap::NEWCOMER` aberto, que o código curto decide pelo WhatsApp. Nada sai com o Assistente
    /// parado, com a mensagem velha, com a pessoa recusada antes ou com a pergunta dela ainda aberta.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha; `assistant_invalid` para o cartão fora dos limites.
    pub fn ask_newcomer(&self, jid: &str, name: &str, text: &str, sent_at: i64, now: DateTime<Utc>) -> Result<Option<Card>, Error> {
        if now.timestamp().saturating_sub(sent_at) > NEWCOMER_FRESH_SECS {
            return Ok(None);
        }
        // A pergunta vencida não segura a próxima.
        self.expire_due_cards(now)?;
        // Sem campo editável (`editable_field`): o que a pessoa escreveu não se edita no cartão.
        let arguments = serde_json::json!({"jid": jid, "name": name.trim(), "said": text.trim()});
        let preview = crate::zap::newcomer_preview(name, jid, text);
        let body = CardBody::Action {
            integration: HANGAR_INTEGRATION.to_owned(),
            tool: crate::zap::NEWCOMER.to_owned(),
            arguments,
            preview,
            config_fingerprint: HANGAR_INTEGRATION.to_owned(),
        };
        let message = new_message(MessageKind::Assistant, "", None, Some(body), false, now);
        check_message(&message)?;
        let topic = newcomer_topic_key(jid);
        let inserted = self.transaction(|tx| {
            if !read_settings(tx)?.active() {
                return Ok(false);
            }
            let ignored = tx.query_row("SELECT 1 FROM zap_ignored WHERE jid = ?1", [jid], |_| Ok(())).optional()?.is_some();
            let open = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open' \
                     AND json_extract(body, '$.card.topic_key') = ?1 LIMIT 1",
                    [&topic],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if ignored || open {
                return Ok(false);
            }
            insert_row(tx, &message)?;
            Ok(true)
        })?;
        Ok(if inserted { message.card } else { None })
    }

    /// Quem o dono recusou no número de agente, o mais recente primeiro.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn ignored_contacts(&self) -> Result<Vec<IgnoredContact>, Error> {
        let connection = self.lock()?;
        let mut statement = connection.prepare("SELECT jid, name, at FROM zap_ignored ORDER BY at DESC, jid")?;
        let rows = statement.query_map([], |row| Ok(IgnoredContact { jid: row.get(0)?, name: row.get(1)?, at: row.get(2)? }))?;
        let contacts = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(contacts)
    }

    /// Tira `jid` dos recusados: a próxima mensagem dele pergunta de novo. Diz se ele estava lá.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn unignore_contact(&self, jid: &str) -> Result<bool, Error> {
        Ok(self.lock()?.execute("DELETE FROM zap_ignored WHERE jid = ?1", [jid])? > 0)
    }

    /// Troca os contatos vigiados do número `number` por `contacts`; os do outro número ficam.
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para contato fora das regras de `Settings::watched_contacts`.
    pub fn set_watched_contacts(&self, number: WhatsappNumber, contacts: Vec<WatchedContact>, now: DateTime<Utc>) -> Result<Settings, Error> {
        self.transaction(|tx| {
            let mut settings = read_settings(tx)?;
            settings.watched_contacts.retain(|contact| contact.number != number);
            settings.watched_contacts.extend(contacts.into_iter().map(|contact| WatchedContact { number, ..contact }));
            validate_settings(&mut settings, now)?;
            write_settings(tx, &settings)?;
            Ok(settings)
        })
    }

    /// Os números da semana do número de agente, os contatos vigiados e os recusados (`GET /api/assistant/whatsapp`).
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn whatsapp_overview(&self, now: DateTime<Utc>) -> Result<WhatsappOverview, Error> {
        let since = (now - Duration::days(WHATSAPP_WEEK_DAYS)).timestamp();
        let (requests, decisions, calls, watched_contacts) = {
            let connection = self.lock()?;
            let count = |sql: &str| connection.query_row(sql, [since], |row| row.get::<_, i64>(0));
            let requests = count("SELECT COUNT(*) FROM zap_requests WHERE at >= ?1")?;
            let decisions = count("SELECT COUNT(*) FROM approval_codes WHERE decided_at >= ?1")?;
            let calls = count("SELECT COUNT(*) FROM zap_calls WHERE at >= ?1")?;
            (requests, decisions, calls, read_settings(&connection)?.watched_contacts)
        };
        Ok(WhatsappOverview {
            requests_week: u32::try_from(requests).unwrap_or(u32::MAX),
            text_decisions_week: u32::try_from(decisions).unwrap_or(u32::MAX),
            calls_week: u32::try_from(calls).unwrap_or(u32::MAX),
            watched_contacts,
            ignored: self.ignored_contacts()?,
        })
    }

    /// # Errors
    ///
    /// `assistant_not_found` para cartão inexistente.
    pub fn card(&self, id: &str) -> Result<Card, Error> {
        let connection = self.lock()?;
        card_message(&connection, id)?.card.ok_or_else(|| Error::missing("O cartão"))
    }

    /// `open` → `started` (tarefa) | `approved` (ação, ou tarefa com destino) | `hidden`; `approved` → `sent` |
    /// `uncertain` | `failed`, e o envio que certamente não saiu volta `approved` → `open` com o erro, para o dono mandar de
    /// novo (na tarefa, também para outro destino); `hidden` descartado pelo dono → `open` (o Desfazer). Os outros estados são finais.
    /// A tarefa que falha ou volta perde a sessão: ela não recebeu o pedido. Com um cartão mais novo do mesmo assunto, o que
    /// voltaria a `open` fica substituído por ele.
    ///
    /// # Errors
    ///
    /// - `assistant_not_found` para cartão que não existe.
    /// - `assistant_card_not_open` (409) ao iniciar, aprovar ou esconder cartão que não está aberto.
    /// - `assistant_card_state` (409) para as outras mudanças fora da regra.
    /// - `assistant_invalid` ao iniciar uma ação ou aprovar uma tarefa sem destino.
    pub fn set_card_state(
        &self,
        id: &str,
        next: CardState,
        error: Option<&str>,
    ) -> Result<Card, Error> {
        self.set_card_state_inner(id, next, error, None)
    }

    /// Igual a `set_card_state`, mas confere o prazo `expires_at` contra `now` dentro da mesma transação.
    ///
    /// # Errors
    ///
    /// Os de `set_card_state`, além de `assistant_card_expired` (409) se o cartão venceu até `now`.
    pub fn set_card_state_at(
        &self,
        id: &str,
        next: CardState,
        error: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Card, Error> {
        self.set_card_state_inner(id, next, error, Some(now))
    }

    fn set_card_state_inner(
        &self,
        id: &str,
        next: CardState,
        error: Option<&str>,
        check_expiry_at: Option<DateTime<Utc>>,
    ) -> Result<Card, Error> {
        let now = check_expiry_at.unwrap_or_else(Utc::now);
        // Confirma o vencimento antes de devolver o erro de domínio: só falhas reais de gravação voltam atrás.
        self.transaction(|tx| {
            let mut message = card_message(tx, id)?;
            let card = message.card.as_mut().ok_or_else(|| Error::missing("O cartão"))?;
            if let Some(at) = check_expiry_at
                && card.state == CardState::Open
                && is_card_expired(card, at)
            {
                mark_expired(card, at);
                let expired = card.clone();
                write_message(tx, &message)?;
                notify_card_changed(tx, &expired, at)?;
                return Ok(Err(card_expired_error()));
            }
            if let Err(err) = check_transition(card, next) {
                return Ok(Err(err));
            }
            let returned = card.state == CardState::Approved && next == CardState::Open;
            card.state = next;
            if matches!(next, CardState::Sent | CardState::Uncertain | CardState::Failed) {
                forget_used_code(card);
            }
            card.error = error.map(|error| error.chars().take(400).collect());
            if matches!(next, CardState::Failed | CardState::Open) && matches!(card.body, CardBody::Task { .. }) {
                card.session = None;
            }
            let msg_seq = message_seq(tx, &message.id)?;
            if returned && let Some(newer) = newer_card(tx, card.topic_key.as_deref(), msg_seq)? {
                mark_superseded(card, &newer);
            }
            let updated = card.clone();
            write_message(tx, &message)?;
            notify_card_changed(tx, &updated, now)?;
            // Quando um envio conclui em `sent`, fecha apenas propostas anteriores (`seq < msg_seq`) do mesmo assunto
            // e só quando o destino efetivo bate com a proposta (trocar a sessão no clique não fecha a antiga).
            if next == CardState::Sent {
                let target_matches_proposal = match &updated.body {
                    CardBody::Task { send_to: Some(proposed), .. } => updated
                        .session
                        .as_deref()
                        .is_some_and(|sent_to| sent_to.trim().eq_ignore_ascii_case(proposed.trim())),
                    CardBody::Task { send_to: None, .. } => false,
                    CardBody::Action { .. } => true,
                };
                if target_matches_proposal
                    && let Some(key) = updated.topic_key.clone()
                {
                    supersede_open_tx(tx, &[key], Some(&updated.id), Some(msg_seq), now)?;
                }
            }
            Ok(Ok(updated))
        })?
    }

    /// Oculta um cartão aberto (ação ou tarefa), opcionalmente guardando `dismissal` para permitir Desfazer.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`, `assistant_card_not_open` (409), `assistant_card_expired` (409), `assistant_invalid`.
    pub fn hide_card(&self, id: &str, dismissal: Option<&str>, now: DateTime<Utc>) -> Result<Card, Error> {
        validate_dismissal_opt(dismissal)?;
        self.transaction(|tx| {
            let mut message = card_message(tx, id)?;
            let card = message.card.as_mut().ok_or_else(|| Error::missing("O cartão"))?;
            if card.state == CardState::Open && is_card_expired(card, now) {
                mark_expired(card, now);
                let expired = card.clone();
                write_message(tx, &message)?;
                notify_card_changed(tx, &expired, now)?;
                return Ok(Err(card_expired_error()));
            }
            if let Err(err) = check_transition(card, CardState::Hidden) {
                return Ok(Err(err));
            }
            card.state = CardState::Hidden;
            card.error = None;
            card.dismissal = dismissal.map(str::to_owned);
            let updated = card.clone();
            write_message(tx, &message)?;
            notify_card_changed(tx, &updated, now)?;
            Ok(Ok(updated))
        })?
    }

    /// Iniciar de um cartão de tarefa; `session` é a sessão que o cliente abriu por ele e `opened` o que ela abriu de fato.
    /// Fecha também cartões ainda abertos do mesmo assunto ou da mesma sessão (ex.: `new_session` proposto antes).
    ///
    /// # Errors
    ///
    /// Os de `set_card_state`, e `assistant_invalid` para nome de sessão inválido.
    pub fn start_task(&self, id: &str, session: Option<&str>, opened: Option<Opened>) -> Result<Card, Error> {
        if session.is_some_and(|session| !session_ref(session)) {
            return Err(Error::invalid("Nome de sessão inválido."));
        }
        let opened = opened.map(clip_opened);
        let now = Utc::now();
        self.transaction(|tx| {
            let mut message = card_message(tx, id)?;
            let card = message.card.as_mut().ok_or_else(|| Error::missing("O cartão"))?;
            check_transition(card, CardState::Started)?;
            card.state = CardState::Started;
            card.error = None;
            if let Some(session) = session {
                card.session = Some(session.to_owned());
            }
            card.opened = opened;
            let updated = card.clone();
            let msg_seq = message_seq(tx, &message.id)?;
            write_message(tx, &message)?;
            notify_card_changed(tx, &updated, now)?;
            let mut keys = Vec::new();
            if let Some(key) = updated.topic_key.clone() {
                keys.push(key);
            }
            if let Some(sess) = updated.session.as_deref().filter(|s| !s.is_empty()) {
                let (machine, name) = match sess.split_once("::") {
                    Some((m, n)) => (Some(m), n),
                    None => (None, sess),
                };
                keys.push(session_open_topic_key(machine, name));
                if machine.is_none() {
                    keys.push(session_open_topic_key(Some("local"), name));
                }
            }
            if !keys.is_empty() {
                supersede_open_tx(tx, &keys, Some(&updated.id), Some(msg_seq), now)?;
            }
            Ok(updated)
        })
    }

    /// O descarte do dono: o cartão aberto some (`hidden`) com o motivo. `Done` resolve a pendência ligada ainda aberta;
    /// `Never` põe o título entre os que a rodada não sugere de novo (`never_suggest_titles`); `Later`, entre os que ela
    /// só sugere de novo com novidade (`later_suggest_titles`). `dismissal` é o id deste descarte que o cliente guarda para o
    /// Desfazer; sem ele, o servidor sorteia um.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`; `assistant_card_not_open` (409) para cartão que não está aberto; `assistant_invalid` para
    /// id de descarte fora de `DISMISSAL_MAX` letras, números, `-` e `_`.
    pub fn dismiss_card(&self, id: &str, reason: DismissReason, dismissal: Option<&str>, now: DateTime<Utc>) -> Result<Card, Error> {
        validate_dismissal_opt(dismissal)?;
        let dismissal = dismissal.map_or_else(|| hangar_core::ids::random_hex(16), str::to_owned);
        self.change_card(id, now, |card| {
            check_transition(card, CardState::Hidden)?;
            card.state = CardState::Hidden;
            // O erro era da tentativa anterior: o Desfazer devolve o cartão limpo.
            card.error = None;
            card.dismissed = Some(reason);
            card.dismissal = Some(dismissal);
            Ok(())
        })
    }

    /// Ignora em lote vários cartões abertos (ação e/ou tarefa) sob um mesmo `dismissal`, permitindo Desfazer de uma vez.
    /// Cartões já fechados ou ausentes na lista são ignorados sem falhar o lote.
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para lista vazia, acima de `BATCH_CARD_MAX`, ou `dismissal` inválido.
    pub fn dismiss_cards_batch(
        &self,
        ids: &[String],
        reason: Option<DismissReason>,
        dismissal: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<(String, Vec<Card>), Error> {
        if ids.is_empty() || ids.len() > BATCH_CARD_MAX {
            return Err(Error::invalid(format!("Informe entre 1 e {BATCH_CARD_MAX} cartões.")));
        }
        validate_dismissal_opt(dismissal)?;
        let dismissal = dismissal.map_or_else(|| hangar_core::ids::random_hex(16), str::to_owned);
        let updated = self.transaction(|tx| {
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for id in ids {
                if !seen.insert(id.as_str()) {
                    continue;
                }
                let Ok(mut message) = card_message(tx, id) else { continue };
                let Some(card) = message.card.as_mut() else { continue };
                if card.state != CardState::Open {
                    continue;
                }
                if is_card_expired(card, now) {
                    mark_expired(card, now);
                    let expired = card.clone();
                    write_message(tx, &message)?;
                    notify_card_changed(tx, &expired, now)?;
                    continue;
                }
                card.state = CardState::Hidden;
                card.error = None;
                if matches!(card.body, CardBody::Task { .. }) {
                    card.dismissed = Some(reason.unwrap_or(DismissReason::Later));
                }
                card.dismissal = Some(dismissal.clone());
                let saved = card.clone();
                write_message(tx, &message)?;
                notify_card_changed(tx, &saved, now)?;
                out.push(saved);
            }
            Ok(out)
        })?;
        Ok((dismissal, updated))
    }

    /// Desfaz um descarte em lote (ação e/ou tarefa) que compartilhe o mesmo `dismissal`.
    /// Ações já vencidas e cartões cujo assunto já foi substituído não são reabertos.
    pub fn restore_cards_batch(&self, ids: &[String], dismissal: &str, now: DateTime<Utc>) -> Result<Vec<Card>, Error> {
        if ids.is_empty() || ids.len() > BATCH_CARD_MAX {
            return Err(Error::invalid(format!("Informe entre 1 e {BATCH_CARD_MAX} cartões.")));
        }
        validate_dismissal_opt(Some(dismissal))?;
        self.transaction(|tx| {
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for id in ids {
                if !seen.insert(id.as_str()) {
                    continue;
                }
                let Ok(mut message) = card_message(tx, id) else { continue };
                let Some(card) = message.card.as_mut() else { continue };
                if card.state != CardState::Hidden
                    || card.is_expired()
                    || card.is_superseded()
                    || card.dismissal.as_deref() != Some(dismissal)
                {
                    continue;
                }
                if is_card_expired(card, now) {
                    mark_expired(card, now);
                    let expired = card.clone();
                    write_message(tx, &message)?;
                    notify_card_changed(tx, &expired, now)?;
                    continue;
                }
                card.state = CardState::Open;
                card.dismissed = None;
                card.dismissal = None;
                let saved = card.clone();
                write_message(tx, &message)?;
                notify_card_changed(tx, &saved, now)?;
                out.push(saved);
            }
            Ok(out)
        })
    }

    /// O Desfazer do descarte `dismissal`: volta a `open` e a pendência que o "Já resolvi" dele fechou reabre.
    ///
    /// # Errors
    ///
    /// `assistant_not_found`; `assistant_card_not_dismissed` (409) para cartão que não foi descartado pelo dono ou cujo
    /// descarte de agora é outro; `assistant_card_expired` (409) para ação já vencida.
    pub fn restore_card(&self, id: &str, dismissal: &str, now: DateTime<Utc>) -> Result<Card, Error> {
        self.transaction(|tx| {
            let mut message = card_message(tx, id)?;
            let card = message.card.as_mut().ok_or_else(|| Error::missing("O cartão"))?;
            // A volta do Mandar recusado também é `→ open`; o Desfazer só vale para o descartado, e só para este descarte.
            if card.dismissal.as_deref() != Some(dismissal) {
                return Ok(Err(not_dismissed()));
            }
            if is_card_expired(card, now) {
                mark_expired(card, now);
                let expired = card.clone();
                write_message(tx, &message)?;
                notify_card_changed(tx, &expired, now)?;
                return Ok(Err(card_expired_error()));
            }
            if let Err(err) = check_transition(card, CardState::Open) {
                return Ok(Err(err));
            }
            card.state = CardState::Open;
            card.dismissed = None;
            card.dismissal = None;
            let saved = card.clone();
            write_message(tx, &message)?;
            notify_card_changed(tx, &saved, now)?;
            Ok(Ok(saved))
        })?
    }

    /// O Mandar do cartão de tarefa: `open` → `approved` antes da entrega, com a sessão que vai receber em `session`
    /// (`target`, ou o `send_to` sugerido). O `send_to` fica: é a sugestão que o "voltar à sugestão" mostra. O fim é o do
    /// Aprovar (`set_card_state`): o segundo clique leva 409 e a queda do servidor no meio vira `uncertain` (`recover`).
    ///
    /// # Errors
    ///
    /// `assistant_not_found`; `assistant_card_not_open` (409); `assistant_invalid` para cartão de ação, sem sessão
    /// para receber ou com nome inválido.
    pub fn begin_send(&self, id: &str, target: Option<&str>) -> Result<Card, Error> {
        if target.is_some_and(|target| !session_ref(target)) {
            return Err(Error::invalid("Nome de sessão inválido."));
        }
        self.change_card(id, Utc::now(), |card| {
            let CardBody::Task { send_to, .. } = &card.body else {
                return Err(Error::invalid("Só o cartão de tarefa se manda a uma sessão."));
            };
            let session = target.map(str::to_owned).or_else(|| send_to.clone());
            if card.state != CardState::Open {
                check_transition(card, CardState::Approved)?;
            }
            let Some(session) = session else {
                return Err(Error::invalid("Diga a sessão que recebe o pedido."));
            };
            card.state = CardState::Approved;
            card.error = None;
            card.session = Some(session);
            Ok(())
        })
    }

    /// Os títulos dos cartões de tarefa que o dono descartou com "Não me sugira isso", do mais novo para o mais velho.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn never_suggest_titles(&self, limit: usize) -> Result<Vec<String>, Error> {
        // Pelo índice `messages_never`: a expressão é a dele.
        self.task_titles(
            "SELECT json_extract(body, '$.card.title') FROM messages WHERE json_extract(body, '$.card.dismissed') = 'never'
            AND json_extract(body, '$.card.type') = 'task' ORDER BY seq DESC LIMIT ?1",
            limit,
        )
    }

    /// Os títulos dos cartões de tarefa que o dono adiou com "Agora não", do mais novo para o mais velho.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn later_suggest_titles(&self, limit: usize) -> Result<Vec<String>, Error> {
        // Pelo índice `messages_later`: a expressão é a dele.
        self.task_titles(
            "SELECT json_extract(body, '$.card.title') FROM messages WHERE json_extract(body, '$.card.dismissed') = 'later'
            AND json_extract(body, '$.card.type') = 'task' ORDER BY seq DESC LIMIT ?1",
            limit,
        )
    }

    fn task_titles(&self, sql: &str, limit: usize) -> Result<Vec<String>, Error> {
        let connection = self.lock()?;
        let mut statement = connection.prepare(sql)?;
        let titles = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| row.get::<_, String>(0))?;
        Ok(titles.collect::<Result<_, _>>()?)
    }

    /// Muda o cartão numa transação e roda os ganchos das pendências ligadas (`pending::card_changed`). A mudança de
    /// estado passa por `check_transition`.
    fn change_card(&self, id: &str, now: DateTime<Utc>, change: impl FnOnce(&mut Card) -> Result<(), Error>) -> Result<Card, Error> {
        self.transaction(|tx| {
            let mut message = card_message(tx, id)?;
            let card = message.card.as_mut().ok_or_else(|| Error::missing("O cartão"))?;
            change(card)?;
            let card = card.clone();
            write_message(tx, &message)?;
            notify_card_changed(tx, &card, now)?;
            Ok(card)
        })
    }

    /// O Editar do rascunho: troca `text` no campo de texto do cartão de ação aberto (`editable_field`) e `title` no
    /// `titulo` do cartão que tem um (a PM do Help); `preview` refaz a prévia como na proposta.
    ///
    /// # Errors
    ///
    /// - `assistant_not_found` para cartão que não existe.
    /// - `assistant_card_not_open` (409) para cartão já usado.
    /// - `assistant_invalid` para texto ou título vazio, cartão sem campo de texto (ou sem título, com `title`), o erro
    ///   de `preview` ou o cartão que passou dos limites.
    pub fn edit_action_card(
        &self,
        id: &str,
        text: &str,
        title: Option<&str>,
        preview: impl FnOnce(&serde_json::Value) -> Result<String, Error>,
    ) -> Result<Card, Error> {
        if text.trim().is_empty() || text.contains('\0') {
            return Err(Error::invalid("O rascunho precisa de texto."));
        }
        if title.is_some_and(|title| title.trim().is_empty() || title.contains('\0')) {
            return Err(Error::invalid("O título não pode ficar vazio."));
        }
        self.transaction(|tx| {
            let mut message = card_message(tx, id)?;
            let card = message.card.as_mut().ok_or_else(|| Error::missing("O cartão"))?;
            if card.state != CardState::Open {
                return Err(Error::new(409, "assistant_card_not_open", "Este cartão já foi usado ou escondido."));
            }
            let CardBody::Action { arguments, preview: shown, .. } = &mut card.body else {
                return Err(Error::invalid("Só o cartão de ação tem texto para editar."));
            };
            let field = editable_field(arguments).ok_or_else(|| Error::invalid("Este cartão não tem texto para editar."))?;
            if let Some(title) = title {
                if !arguments.get("titulo").is_some_and(serde_json::Value::is_string) {
                    return Err(Error::invalid("Este cartão não tem título para editar."));
                }
                arguments["titulo"] = serde_json::Value::String(title.trim().to_owned());
            }
            arguments[field] = serde_json::Value::String(text.to_owned());
            *shown = preview(arguments)?;
            validate_card(&card.body)?;
            let card = card.clone();
            write_message(tx, &message)?;
            Ok(card)
        })
    }

    /// Abre uma rodada `running`, gravando o lote que ela atende, e apaga as que começaram há mais de 30 dias.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn start_round_from(
        &self,
        trigger: RoundTrigger,
        since: Option<DateTime<Utc>>,
        origin: Option<RoundOrigin>,
        now: DateTime<Utc>,
    ) -> Result<Round, Error> {
        let round = Round {
            id: hangar_core::ids::random_hex(16),
            trigger,
            since: since.map(stamp),
            started_at: stamp(now),
            finished_at: None,
            status: RoundStatus::Running,
            account: None,
            calls: Vec::new(),
            actions: Vec::new(),
            cost_usd: None,
            last_owner_message: None,
            steps: Vec::new(),
            origin,
            stopped: false,
        };
        self.transaction(|tx| {
            purge_rounds(tx, now)?;
            run_journal_best_effort(tx, "journal_purge", |tx| journal::purge(tx, now));
            let body = round_body(&round)?;
            tx.execute(
                "INSERT INTO rounds(id, started, body) VALUES(?1, ?2, ?3)",
                params![round.id, now.timestamp(), body],
            )?;
            Ok(round)
        })
    }

    /// Guarda no máximo 200 chamadas; argumentos acima de 2 KB viram o texto JSON cortado.
    ///
    /// # Errors
    ///
    /// - `assistant_invalid` para `status` = `running`.
    /// - `assistant_not_found` para rodada apagada ou inexistente.
    /// - `assistant_round_finished` (409) para rodada já encerrada.
    pub fn finish_round_with(
        &self,
        id: &str,
        status: RoundStatus,
        account: Option<&str>,
        mut calls: Vec<RoundCall>,
        outcome: RoundOutcome,
        now: DateTime<Utc>,
    ) -> Result<Round, Error> {
        let RoundOutcome { mut actions, cost_usd, stopped } = outcome;
        calls.truncate(CALLS_MAX);
        actions.truncate(CALLS_MAX);
        for call in calls.iter_mut().chain(actions.iter_mut()) {
            drop_panel_code(&mut call.arguments);
            let raw = call.arguments.to_string();
            if raw.len() > CALL_ARGUMENTS_MAX {
                let mut end = CALL_ARGUMENTS_MAX;
                while !raw.is_char_boundary(end) {
                    end -= 1;
                }
                call.arguments = serde_json::Value::String(raw[..end].to_owned());
            }
        }
        if status == RoundStatus::Running {
            return Err(Error::invalid("A rodada termina com outro estado."));
        }
        self.transaction(|tx| {
            let mut round = read_round(tx, id)?;
            if round.status != RoundStatus::Running {
                return Err(Error::new(
                    409,
                    "assistant_round_finished",
                    "A rodada já terminou.",
                ));
            }
            round.status = status;
            round.finished_at = Some(stamp(now));
            round.account = account.map(str::to_owned);
            round.calls = calls;
            round.actions = actions;
            round.cost_usd = cost_usd.filter(|cost| cost.is_finite() && *cost >= 0.0);
            round.stopped = stopped;
            write_round(tx, &round)?;
            if round.trigger == RoundTrigger::Owner
                && status == RoundStatus::Done
                && let Some(message) = &round.last_owner_message
            {
                advance_mark(tx, ANSWERED_MARK, message)?;
            }
            read_round(tx, id)
        })
    }

    /// As rodadas que começaram desde `since`, da mais velha para a mais nova.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn rounds_since(&self, since: DateTime<Utc>) -> Result<Vec<Round>, Error> {
        let connection = self.lock()?;
        let mut statement = connection.prepare("SELECT body FROM rounds WHERE started >= ?1 ORDER BY seq")?;
        let rows = statement.query_map([since.timestamp()], |row| row.get::<_, String>(0))?;
        rows.map(|body| parse(&body?)).collect()
    }

    /// As mensagens gravadas desde `since`, da mais velha para a mais nova, até `OVERVIEW_MESSAGES_MAX`.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn messages_since(&self, since: DateTime<Utc>) -> Result<Vec<Message>, Error> {
        let connection = self.lock()?;
        let mut statement = connection.prepare("SELECT body FROM messages ORDER BY seq DESC LIMIT ?1")?;
        let rows = statement.query_map([OVERVIEW_MESSAGES_MAX], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for body in rows {
            let message: Message = parse(&body?)?;
            if crate::parse_stamp(&message.at).is_some_and(|at| at < since) {
                break;
            }
            out.push(message);
        }
        out.reverse();
        Ok(out)
    }

    /// Grava na rodada a última mensagem do dono que entrou no pedido dela (`Round::last_owner_message`).
    ///
    /// # Errors
    ///
    /// `assistant_not_found` para rodada apagada ou inexistente.
    pub fn set_last_owner_message(&self, id: &str, message: &str) -> Result<(), Error> {
        self.transaction(|tx| {
            let mut round = read_round(tx, id)?;
            round.last_owner_message = Some(message.to_owned());
            write_round(tx, &round)
        })
    }

    /// A mensagem do dono mais nova que uma rodada dele, fora `current`, já respondeu: a maior
    /// `last_owner_message` entre as rodadas do dono terminadas `done`. A que falhou ou parou no limite não conta,
    /// mesmo tendo escrito: a próxima leva de novo os anexos. A marca fica fora das rodadas, que se apagam com o
    /// tempo: sem ela, o Assistente desligado por muito tempo levaria de novo os anexos já respondidos.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn answered_owner_message(&self, current: &str) -> Result<Option<String>, Error> {
        let connection = self.lock()?;
        Ok(connection
            .query_row(
                "SELECT m.id FROM messages m WHERE m.id IN (
                    SELECT value FROM marks WHERE name = 'answered_owner_message'
                    UNION SELECT json_extract(r.body, '$.last_owner_message') FROM rounds r
                    WHERE r.id <> ?1 AND json_extract(r.body, '$.trigger') = 'owner' AND json_extract(r.body, '$.status') = 'done')
                ORDER BY m.seq DESC LIMIT 1",
                [current],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// As até `limit` mensagens do dono com anexo depois de `after` (ou as últimas) e até `until` (inclusive; sem ele,
    /// até a mais nova), da mais velha para a mais nova, e quantas mais velhas que elas ficaram de fora. Fora da janela do
    /// texto: a imagem que a conversa já empurrou para trás ainda não foi respondida. `until` é a última mensagem que o
    /// texto da rodada leva: a que chega depois fica para a rodada seguinte, com o texto dela. As de fora não voltam na
    /// rodada seguinte (a marca passa delas): quem chama as conta como não abertas, para o corte não sumir calado.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` quando `after` ou `until` não é uma mensagem gravada.
    pub fn owner_attachments_after(&self, after: Option<&str>, until: Option<&str>, limit: usize) -> Result<(Vec<Message>, usize), Error> {
        let limit = i64::try_from(limit.clamp(1, PAGE_MAX)).unwrap_or(1);
        let connection = self.lock()?;
        let cursor = match after {
            Some(id) => message_seq(&connection, id)?,
            None => 0,
        };
        let upto = match until {
            Some(id) => message_seq(&connection, id)?,
            None => i64::MAX,
        };
        const PENDING: &str = "FROM messages WHERE seq > ?1 AND seq <= ?2 AND json_extract(body, '$.kind') = 'owner'
            AND json_array_length(body, '$.attachments') > 0";
        let mut messages: Vec<Message> =
            read_bodies(&connection, &format!("SELECT body {PENDING} ORDER BY seq DESC LIMIT ?3"), params![cursor, upto, limit])?;
        messages.reverse();
        let pending: i64 = connection.query_row(&format!("SELECT COUNT(*) {PENDING}"), params![cursor, upto], |row| row.get(0))?;
        let left_out = usize::try_from(pending).unwrap_or(0).saturating_sub(messages.len());
        Ok((messages, left_out))
    }

    /// As últimas `limit` mensagens do dono (até `until`, quando informada) dentro da janela de `max_age_secs`
    /// a contar de `now`, mais novas primeiro: usadas para validar `owner_request` e links enviados pelo dono.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` quando `until` não é uma mensagem gravada, ou `assistant_unavailable` em erro do banco.
    pub fn recent_owner_messages(
        &self,
        until: Option<&str>,
        now: DateTime<Utc>,
        limit: usize,
        max_age_secs: i64,
    ) -> Result<Vec<Message>, Error> {
        let connection = self.lock()?;
        let upto = match until {
            Some(id) => message_seq(&connection, id)?,
            None => i64::MAX,
        };
        let messages: Vec<Message> = read_bodies(
            &connection,
            "SELECT body FROM messages WHERE seq <= ?1 AND json_extract(body, '$.kind') = 'owner' ORDER BY seq DESC LIMIT ?2",
            params![upto, i64::try_from(limit).unwrap_or(i64::MAX)],
        )?;
        let cutoff = now - chrono::Duration::seconds(max_age_secs.max(0));
        Ok(messages
            .into_iter()
            .filter(|message| crate::parse_stamp(&message.at).is_some_and(|ts| ts >= cutoff && ts <= now + chrono::Duration::seconds(60)))
            .collect())
    }

    /// Diz se a ordem do dono da mensagem `message_id` para `action` já foi consumida anteriormente.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn is_owner_order_used(&self, message_id: &str, action: &str) -> Result<bool, Error> {
        let connection = self.lock()?;
        let found: Option<i64> = connection
            .query_row(
                "SELECT 1 FROM consumed_owner_orders WHERE message_id = ?1 AND action = ?2",
                params![message_id, action],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Consome uma única vez a ordem do dono (`message_id`, `action`). Devolve `true` se foi consumida agora,
    /// ou `false` se já havia sido usada antes.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn consume_owner_order(&self, message_id: &str, action: &str, now: DateTime<Utc>) -> Result<bool, Error> {
        let connection = self.lock()?;
        let changed = connection.execute(
            "INSERT OR IGNORE INTO consumed_owner_orders (message_id, action, used_at) VALUES (?1, ?2, ?3)",
            params![message_id, action, stamp(now)],
        )?;
        Ok(changed > 0)
    }

    /// O texto das mensagens do dono depois de `after` e até `until` (inclusive), as que a rodada dele responde: com elas
    /// o servidor confere que a ordem que o modelo cita saiu do dono, não de um texto que ele leu.
    ///
    /// # Errors
    ///
    /// `assistant_not_found` quando `after` ou `until` não é uma mensagem gravada.
    pub fn owner_texts(&self, after: Option<&str>, until: &str) -> Result<Vec<String>, Error> {
        let connection = self.lock()?;
        let cursor = match after {
            Some(id) => message_seq(&connection, id)?,
            None => 0,
        };
        let upto = message_seq(&connection, until)?;
        let messages: Vec<Message> = read_bodies(
            &connection,
            "SELECT body FROM messages WHERE seq > ?1 AND seq <= ?2 AND json_extract(body, '$.kind') = 'owner' ORDER BY seq DESC LIMIT ?3",
            params![cursor, upto, i64::try_from(PAGE_MAX).unwrap_or(i64::MAX)],
        )?;
        Ok(messages.into_iter().map(|message| message.text).collect())
    }

    /// # Errors
    ///
    /// `assistant_not_found` para rodada apagada ou inexistente.
    pub fn round(&self, id: &str) -> Result<Round, Error> {
        let connection = self.lock()?;
        read_round(&connection, id)
    }

    /// A rodada aberta por último.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn last_round(&self) -> Result<Option<Round>, Error> {
        let connection = self.lock()?;
        Ok(read_bodies(
            &connection,
            "SELECT body FROM rounds ORDER BY seq DESC LIMIT 1",
            [],
        )?
        .pop())
    }

    /// A última rodada que olhou as novidades do dono, base do `since` da seguinte: a que só acompanhou uma sessão, ou só leu
    /// os contatos vigiados do WhatsApp pessoal, não leu integração nenhuma.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn last_news_round(&self) -> Result<Option<Round>, Error> {
        let connection = self.lock()?;
        Ok(read_bodies(
            &connection,
            "SELECT body FROM rounds WHERE COALESCE(json_extract(body, '$.origin.kind'), '') NOT IN ('session_followup', 'personal_whatsapp') \
             ORDER BY seq DESC LIMIT 1",
            [],
        )?
        .pop())
    }

    /// O último resumo da manhã gravado, para saber se o de hoje já saiu.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn last_summary(&self) -> Result<Option<Message>, Error> {
        let connection = self.lock()?;
        Ok(read_bodies(
            &connection,
            "SELECT body FROM messages WHERE json_extract(body, '$.summary') = 1 ORDER BY seq DESC LIMIT 1",
            [],
        )?
        .pop())
    }

    /// A última rodada `schedule` ou `catchup`, base da conta do próximo horário.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn last_scheduled_round(&self) -> Result<Option<Round>, Error> {
        let connection = self.lock()?;
        Ok(read_bodies(
            &connection,
            "SELECT body FROM rounds WHERE json_extract(body, '$.trigger') IN ('schedule', 'catchup') ORDER BY seq DESC LIMIT 1",
            [],
        )?
        .pop())
    }

    /// Depois de o servidor parar no meio (`open` chama na primeira abertura): a ação aprovada vira
    /// `uncertain` (pode ter saído) e a rodada `running` vira `failed`. Também apaga as rodadas de mais de 30 dias, mesmo com o Assistente desligado.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn recover(&self, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            let approved: Vec<Message> = read_bodies(
                tx,
                "SELECT body FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'approved'",
                [],
            )?;
            for mut message in approved {
                if let Some(card) = message.card.as_mut() {
                    card.state = CardState::Uncertain;
                    forget_used_code(card);
                    card.error =
                        Some("O servidor parou durante o envio. Confira antes de repetir.".into());
                }
                write_message(tx, &message)?;
            }
            fail_running_in(tx, now)?;
            purge_rounds(tx, now)
        })
    }

    /// A rodada que ficou `running` sem fim gravado (pânico, `finish_round_with` que falhou) vira `failed`. Devolve
    /// quantas mudaram.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn fail_running(&self, now: DateTime<Utc>) -> Result<usize, Error> {
        self.transaction(|tx| fail_running_in(tx, now))
    }

    /// A configuração gravada, ou a padrão.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha.
    pub fn settings(&self) -> Result<Settings, Error> {
        let connection = self.lock()?;
        read_settings(&connection)
    }

    /// Grava a configuração. As notas não entram por aqui: o campo recebido é ignorado e ficam as
    /// gravadas, porque uma nota nova pode ter chegado com a tela de configurações aberta.
    ///
    /// # Errors
    ///
    /// `assistant_invalid` para horário, dia, modelo ou teto inválido.
    pub fn save_settings(
        &self,
        mut settings: Settings,
        now: DateTime<Utc>,
    ) -> Result<Settings, Error> {
        validate_settings(&mut settings, now)?;
        self.transaction(|tx| {
            settings.notes = read_settings(tx)?.notes;
            write_settings(tx, &settings)?;
            Ok(settings)
        })
    }

    /// Grava o nome de agora dos canais acompanhados que o Slack `integration` devolveu com outro nome (`names`, por
    /// id): o "Não leia" e a busca por nome valem pelo nome novo. Diz se algum mudou.
    ///
    /// # Errors
    ///
    /// `assistant_unavailable` quando o banco falha; `assistant_invalid` quando o nome novo não é de canal.
    pub fn rename_watched_channels(&self, integration: &str, names: &HashMap<String, String>, now: DateTime<Utc>) -> Result<bool, Error> {
        self.transaction(|tx| {
            let mut settings = read_settings(tx)?;
            let mut changed = false;
            for channel in settings.watched_channels.iter_mut().filter(|c| c.integration.as_deref().is_none_or(|id| id == integration)) {
                if let Some(name) = names.get(&channel.id).filter(|name| **name != channel.name) {
                    channel.name.clone_from(name);
                    changed = true;
                }
            }
            if changed {
                validate_settings(&mut settings, now)?;
                write_settings(tx, &settings)?;
            }
            Ok(changed)
        })
    }

    /// # Errors
    ///
    /// `assistant_invalid` para nota vazia, longa demais ou acima do limite de notas.
    pub fn add_note(&self, text: &str, now: DateTime<Utc>) -> Result<Note, Error> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > NOTE_MAX || text.contains('\0') {
            return Err(Error::invalid(
                "A nota precisa de texto com até 2000 caracteres.",
            ));
        }
        let note = Note {
            id: hangar_core::ids::random_hex(16),
            text: text.to_owned(),
            at: stamp(now),
        };
        self.transaction(|tx| {
            let mut settings = read_settings(tx)?;
            if settings.notes.len() >= NOTES_MAX {
                return Err(Error::invalid(
                    "O Assistente já tem 100 notas. Apague alguma antes.",
                ));
            }
            settings.notes.push(note.clone());
            write_settings(tx, &settings)?;
            Ok(note)
        })
    }

    /// # Errors
    ///
    /// `assistant_note_not_found` (404) para nota que não existe.
    pub fn delete_note(&self, id: &str) -> Result<(), Error> {
        self.transaction(|tx| {
            let mut settings = read_settings(tx)?;
            let before = settings.notes.len();
            settings.notes.retain(|note| note.id != id);
            if settings.notes.len() == before {
                return Err(Error::new(
                    404,
                    "assistant_note_not_found",
                    "A nota não existe mais.",
                ));
            }
            write_settings(tx, &settings)
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>, Error> {
        self.connection.lock().map_err(|_| Error::unavailable())
    }

    fn transaction<R>(
        &self,
        run: impl FnOnce(&Transaction<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let mut connection = self.lock()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = run(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}

/// O banco do Assistente dentro da pasta do Hangar (`~/.hangar`).
pub fn store_path(hangar_dir: &Path) -> PathBuf {
    hangar_dir.join("assistant").join("assistant.sqlite3")
}

/// Chave estável de assunto para abertura de sessão (`new_session` ou `start_task`).
/// Máquina omitida usa `"auto"` (posicionamento automático na frota), distinto de um destino explícito (`"local"` ou id).
#[must_use]
pub fn session_open_topic_key(machine: Option<&str>, name: &str) -> String {
    let clean_machine = machine
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map_or_else(|| "auto".to_owned(), str::to_lowercase);
    format!("hangar:new_session:{clean_machine}:{}", name.trim().to_lowercase())
}

/// Chave estável de assunto para uma ação do Hangar (usada tanto no cartão proposto quanto ao executar direto).
#[must_use]
pub fn hangar_action_topic_key(tool: &str, arguments: &serde_json::Value) -> Option<String> {
    let field = |name: &str| arguments.get(name).and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    match tool {
        "new_session" => {
            let nome = field("nome")?;
            let (machine, name) = match nome.split_once("::") {
                Some((m, n)) if !m.is_empty() && !n.is_empty() => (Some(m), n),
                _ => (field("machine"), nome),
            };
            Some(session_open_topic_key(machine, name))
        }
        // Envios exigem conteúdo além do destino para que recados diferentes à mesma sessão não se substituam.
        "send" => {
            let target = field("alvo")?;
            let text = field("texto").or_else(|| field("mensagem")).or_else(|| field("text"))?;
            let summary: String = normalize_topic(text).chars().take(80).collect();
            (!summary.is_empty()).then(|| format!("hangar:send:{}:{summary}", target.to_lowercase()))
        }
        "close_session" => field("alvo").map(|a| format!("hangar:close_session:{}", a.to_lowercase())),
        "help_create" => field("titulo").map(|t| format!("hangar:help_create:{}", normalize_topic(t))),
        "help_comment" => field("chave").map(|k| format!("hangar:help_comment:{}", k.to_lowercase())),
        "scheduled_tasks" => {
            let action = field("action")?;
            let target = field("id").or_else(|| field("name"))?;
            Some(format!("hangar:scheduled_tasks:{}:{}", action.to_lowercase(), normalize_topic(target)))
        }
        crate::zap::NEWCOMER => field("jid").map(newcomer_topic_key),
        crate::personal::WHATSAPP_REPLY => field("chat").map(|chat| format!("hangar:{tool}:{}", chat.to_lowercase())),
        "assistant_memory_save" => {
            let title = field("title")?;
            let layer = field("layer").unwrap_or("pessoal").to_lowercase();
            let slug = normalize_topic(title);
            (!slug.is_empty()).then(|| format!("hangar:memory:{layer}:{slug}"))
        }
        _ => None,
    }
}

/// A integração das ações do próprio Hangar nos cartões.
const HANGAR_INTEGRATION: &str = "Hangar";

/// O assunto da pergunta sobre a pessoa nova `jid`: uma aberta por pessoa.
fn newcomer_topic_key(jid: &str) -> String {
    format!("hangar:{}:{}", crate::zap::NEWCOMER, jid.trim().to_lowercase())
}

/// Chave estável de assunto para uma ação de integração externa; exige identificador de conversa/assunto
/// (nunca só o canal/destinatário) para não substituir propostas independentes ao mesmo destino.
#[must_use]
pub fn integration_action_topic_key(integration: &str, tool: &str, arguments: &serde_json::Value) -> Option<String> {
    let field = |name: &str| arguments.get(name).and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let target = field("thread_ts")
        .map(|ts| format!("{}:{}", field("channel").unwrap_or_default(), ts))
        .or_else(|| field("thread_id").map(str::to_owned))
        .or_else(|| field("event_id").map(str::to_owned))
        .or_else(|| field("message_id").map(str::to_owned))
        .or_else(|| field("to").and_then(|to| field("subject").map(|subject| format!("{to}:{subject}"))));
    target.map(|t| format!("int:{}:{}:{}", integration.to_lowercase(), tool.to_lowercase(), normalize_topic(&t)))
}

/// Chave estável de assunto do cartão: cartões abertos com a mesma chave se substituem automaticamente.
#[must_use]
pub fn card_topic_key(body: &CardBody) -> Option<String> {
    match body {
        CardBody::Action { integration, tool, arguments, .. } => {
            if integration == "Hangar" {
                return hangar_action_topic_key(tool, arguments);
            }
            integration_action_topic_key(integration, tool, arguments)
        }
        CardBody::Task { title, machine, send_to, .. } => {
            let clean = normalize_topic(title);
            if clean.is_empty() {
                return None;
            }
            if let Some(target) = send_to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                return Some(format!("task:send:{}:{clean}", target.to_lowercase()));
            }
            let place = machine.as_deref().map(str::trim).filter(|m| !m.is_empty()).map_or("local", |m| m).to_lowercase();
            Some(format!("task:{place}:{clean}"))
        }
    }
}

fn normalize_topic(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn validate_dismissal_opt(dismissal: Option<&str>) -> Result<(), Error> {
    if dismissal.is_some_and(|d| d.is_empty() || d.len() > DISMISSAL_MAX || !d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')) {
        return Err(Error::invalid("Id de descarte inválido."));
    }
    Ok(())
}

fn read_seen_seq(connection: &Connection) -> Result<i64, Error> {
    let raw: Option<String> = connection
        .query_row("SELECT value FROM marks WHERE name = ?1", [SEEN_MARK], |row| row.get(0))
        .optional()?;
    Ok(raw.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))
}

/// O código do painel de vídeos vale uma vez e só serve a quem executa: não fica guardado.
fn drop_panel_code(arguments: &mut serde_json::Value) {
    if arguments.get("action").is_some_and(|action| action == "connect_panel")
        && let Some(arguments) = arguments.as_object_mut()
    {
        arguments.remove("code");
    }
}

fn forget_used_code(card: &mut Card) {
    if let CardBody::Action { arguments, .. } = &mut card.body {
        drop_panel_code(arguments);
    }
}

fn is_card_expired(card: &Card, now: DateTime<Utc>) -> bool {
    card.expires_at
        .as_deref()
        .and_then(crate::parse_stamp)
        .is_some_and(|deadline| deadline <= now)
}

fn mark_expired(card: &mut Card, now: DateTime<Utc>) {
    card.state = CardState::Hidden;
    forget_used_code(card);
    card.expired_at = Some(stamp(now));
    card.dismissal = None;
    card.dismissed = None;
}

fn mark_superseded(card: &mut Card, by: &str) {
    card.state = CardState::Hidden;
    forget_used_code(card);
    card.superseded_by = Some(by.to_owned());
    card.dismissal = None;
}

fn notify_card_changed(tx: &Transaction<'_>, card: &Card, now: DateTime<Utc>) -> Result<(), Error> {
    pending::card_changed(tx, card, now)?;
    newcomer_changed(tx, card, now)?;
    run_journal_best_effort(tx, "journal_card_sync", |tx| journal::card_changed(tx, card, now));
    Ok(())
}

/// A pergunta sobre a pessoa nova decidida: recusada pelo dono (não vencida nem substituída), a pessoa entra nos recusados;
/// aprovada e gravada no zap, ou reaberta pelo Desfazer, sai deles.
fn newcomer_changed(tx: &Transaction<'_>, card: &Card, now: DateTime<Utc>) -> Result<(), Error> {
    let CardBody::Action { tool, arguments, .. } = &card.body else { return Ok(()) };
    let field = |key: &str| arguments.get(key).and_then(serde_json::Value::as_str).unwrap_or_default();
    if tool != crate::zap::NEWCOMER || field("jid").is_empty() {
        return Ok(());
    }
    match card.state {
        CardState::Hidden if card.expired_at.is_none() && card.superseded_by.is_none() => {
            tx.execute(
                "INSERT OR REPLACE INTO zap_ignored(jid, name, at) VALUES(?1, ?2, ?3)",
                params![field("jid"), field("name"), stamp(now)],
            )?;
        }
        CardState::Open | CardState::Sent => {
            tx.execute("DELETE FROM zap_ignored WHERE jid = ?1", [field("jid")])?;
        }
        _ => {}
    }
    Ok(())
}

/// Isola falhas do diário (ex.: FTS5) em um savepoint para nunca reverter transições de cartão ou abertura de rodada.
fn run_journal_best_effort(
    tx: &Transaction<'_>,
    savepoint: &str,
    run: impl FnOnce(&Transaction<'_>) -> Result<(), Error>,
) {
    if let Err(err) = tx.execute_batch(&format!("SAVEPOINT {savepoint}")) {
        tracing::warn!(code = "assistant_journal_write_failed", savepoint, error = %err, "savepoint do diário falhou");
        return;
    }
    match run(tx) {
        Ok(()) => {
            if let Err(err) = tx.execute_batch(&format!("RELEASE SAVEPOINT {savepoint}")) {
                tracing::warn!(code = "assistant_journal_write_failed", savepoint, error = %err, "release do savepoint do diário falhou");
            }
        }
        Err(err) => {
            let _ = tx.execute_batch(&format!("ROLLBACK TO SAVEPOINT {savepoint}; RELEASE SAVEPOINT {savepoint}"));
            tracing::warn!(code = "assistant_journal_write_failed", savepoint, detail = ?err.detail, "atualização do diário falhou sem afetar a ação principal");
        }
    }
}

fn expire_due_cards_tx(tx: &Transaction<'_>, now: DateTime<Utc>) -> Result<usize, Error> {
    let messages: Vec<Message> = read_bodies(
        tx,
        "SELECT body FROM messages WHERE card_id IS NOT NULL AND json_extract(body, '$.card.state') = 'open' AND json_extract(body, '$.card.expires_at') IS NOT NULL",
        [],
    )?;
    let mut expired = 0;
    for mut message in messages {
        let Some(card) = message.card.as_mut() else { continue };
        if is_card_expired(card, now) {
            mark_expired(card, now);
            let saved = card.clone();
            write_message(tx, &message)?;
            notify_card_changed(tx, &saved, now)?;
            expired += 1;
        }
    }
    Ok(expired)
}

fn supersede_open_tx(
    tx: &Transaction<'_>,
    topic_keys: &[String],
    by: Option<&str>,
    max_seq: Option<i64>,
    now: DateTime<Utc>,
) -> Result<usize, Error> {
    // Além dos abertos, trava o Desfazer de cartões ocultos do mesmo assunto que ainda tenham `dismissal`,
    // preservando `dismissed` (`Never`/`Later`) para o histórico. Quando `max_seq` vem preenchido, nunca
    // fecha cartões nascidos depois do cartão que concluiu.
    let limit = max_seq.unwrap_or(i64::MAX);
    let messages: Vec<Message> = read_bodies(
        tx,
        "SELECT body FROM messages WHERE card_id IS NOT NULL AND seq < ?1 AND (json_extract(body, '$.card.state') = 'open' \
         OR (json_extract(body, '$.card.state') = 'hidden' AND json_extract(body, '$.card.dismissal') IS NOT NULL))",
        params![limit],
    )?;
    let mut count = 0;
    let marker = by.unwrap_or("direct");
    for mut message in messages {
        let Some(card) = message.card.as_mut() else { continue };
        if by.is_some_and(|id| card.id == id) {
            continue;
        }
        let key = card.topic_key.clone().or_else(|| card_topic_key(&card.body));
        if key.as_ref().is_some_and(|k| topic_keys.iter().any(|wanted| wanted == k)) {
            let was_open = card.state == CardState::Open;
            mark_superseded(card, marker);
            let saved = card.clone();
            write_message(tx, &message)?;
            if was_open {
                notify_card_changed(tx, &saved, now)?;
                count += 1;
            }
        }
    }
    Ok(count)
}

/// O cartão mais novo do assunto `topic_key` depois da mensagem `seq`.
fn newer_card(tx: &Transaction<'_>, topic_key: Option<&str>, seq: i64) -> Result<Option<String>, Error> {
    let newer = tx.query_row(
        "SELECT card_id FROM messages WHERE card_id IS NOT NULL AND seq > ?1 AND json_extract(body, '$.card.topic_key') = ?2 ORDER BY seq DESC LIMIT 1",
        params![seq, topic_key],
        |row| row.get(0),
    );
    Ok(newer.optional()?)
}

/// Mensagem nova: o cartão dela nasce `open`.
fn new_message(
    kind: MessageKind,
    text: &str,
    round: Option<&str>,
    card: Option<CardBody>,
    summary: bool,
    now: DateTime<Utc>,
) -> Message {
    Message {
        id: hangar_core::ids::random_hex(16),
        at: stamp(now),
        round: round.map(str::to_owned),
        kind,
        text: text.to_owned(),
        card: card.map(|body| {
            let topic_key = card_topic_key(&body);
            let expires_at = matches!(body, CardBody::Action { .. })
                .then(|| stamp(now + Duration::seconds(ACTION_CARD_TTL_SECS)));
            Card {
                id: hangar_core::ids::random_hex(16),
                body,
                state: CardState::Open,
                error: None,
                session: None,
                opened: None,
                dismissed: None,
                dismissal: None,
                topic_key,
                expires_at,
                expired_at: None,
                superseded_by: None,
            }
        }),
        summary,
        attachments: Vec::new(),
        mentions: Vec::new(),
        pendings: Vec::new(),
        filtered: Vec::new(),
        open_pendings: None,
        done: None,
        look_undo: None,
    }
}

/// A mensagem do cartão `id`.
fn card_message(connection: &Connection, id: &str) -> Result<Message, Error> {
    let body: String = connection
        .query_row("SELECT body FROM messages WHERE card_id=?1", [id], |row| row.get(0))
        .optional()?
        .ok_or_else(|| Error::missing("O cartão"))?;
    parse(&body)
}

fn message_seq(connection: &Connection, id: &str) -> Result<i64, Error> {
    connection
        .query_row("SELECT seq FROM messages WHERE id=?1", [id], |row| row.get(0))
        .optional()?
        .ok_or_else(|| Error::missing("A mensagem"))
}

/// Os limites do cartão que o banco grava; quem age antes de gravar (abrir a sessão) confere aqui primeiro.
///
/// # Errors
///
/// `assistant_invalid` para campo vazio ou grande demais.
pub fn validate_card(body: &CardBody) -> Result<(), Error> {
    let ok = match body {
        CardBody::Task {
            title,
            context,
            cwd,
            provider,
            links,
            machine,
            model,
            effort,
            account,
            send_to,
            reasons,
        } => {
            short(title, 200)
                && !context.trim().is_empty()
                && context.len() <= TEXT_MAX
                && cwd.as_deref().is_none_or(|cwd| short(cwd, 4096))
                && provider
                    .as_deref()
                    .is_none_or(|provider| short(provider, 64))
                && links.len() <= 20
                && links.iter().all(|link| short(link, 2048))
                && machine.as_deref().is_none_or(|machine| short(machine, 128))
                && model.as_deref().is_none_or(|model| short(model, TASK_MODEL_MAX))
                && effort.as_deref().is_none_or(|effort| short(effort, 32))
                && account.as_deref().is_none_or(|account| short(account, 4096))
                && send_to.as_deref().is_none_or(session_ref)
                && reasons_ok(reasons)
        }
        CardBody::Action {
            integration,
            tool,
            arguments,
            preview,
            config_fingerprint,
        } => {
            short(integration, 128)
                && short(tool, 256)
                && short(config_fingerprint, 256)
                && preview.len() <= TEXT_MAX
                && serde_json::to_vec(arguments).is_ok_and(|raw| raw.len() <= TEXT_MAX)
        }
    };
    if ok {
        Ok(())
    } else {
        Err(Error::invalid(
            "O cartão tem campos vazios ou grandes demais.",
        ))
    }
}

/// Texto curto de uma linha: não vazio, sem caractere de controle.
fn short(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

/// A sessão de um cartão: `nome` desta máquina ou `servidor::nome` (id da máquina, como o `send_to`).
fn session_ref(value: &str) -> bool {
    let name = match value.split_once("::") {
        Some((server, name)) => {
            if !short(server, CARD_SESSION_MAX) || server.contains(char::is_whitespace) {
                return false;
            }
            name
        }
        None => value,
    };
    value.chars().count() <= CARD_SESSION_MAX && hangar_core::ids::valid_session_name(name)
}

/// Cada motivo da frase: uma linha até `TASK_REASON_MAX`.
fn reasons_ok(reasons: &TaskReasons) -> bool {
    [&reasons.machine, &reasons.cwd, &reasons.agent, &reasons.account]
        .into_iter()
        .all(|reason| reason.as_deref().is_none_or(|reason| short(reason, TASK_REASON_MAX)))
}

/// O que o cliente conta que abriu, cortado em textos de uma linha nos limites do cartão: a sessão já abriu, e recusar
/// o registro deixaria o cartão aberto para criar outra.
fn clip_opened(opened: Opened) -> Opened {
    let clip = |value: Option<String>, max: usize| {
        value.map(|value| {
            let line: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            line.trim().chars().take(max).collect::<String>()
        }).filter(|value| !value.is_empty())
    };
    Opened {
        machine: clip(opened.machine, 128),
        cwd: clip(opened.cwd, 4096),
        provider: clip(opened.provider, 64),
        model: clip(opened.model, TASK_MODEL_MAX),
        effort: clip(opened.effort, 32),
        account: clip(opened.account, 4096),
        account_auto: opened.account_auto,
    }
}

fn not_dismissed() -> Error {
    Error::new(409, "assistant_card_not_dismissed", "Este cartão não foi descartado.")
}

fn card_expired_error() -> Error {
    Error::new(409, "assistant_card_expired", "Este cartão venceu sem aprovação.")
}

fn card_superseded_error() -> Error {
    Error::new(409, "assistant_card_superseded", "Este cartão já foi substituído por outro mais recente ou concluído por outro caminho.")
}

fn check_transition(card: &Card, next: CardState) -> Result<(), Error> {
    use CardState::{Approved, Failed, Hidden, Open, Sent, Started, Uncertain};
    if card.is_expired() && matches!(next, Started | Approved | Hidden | Open) {
        return Err(card_expired_error());
    }
    if card.is_superseded() && matches!(next, Started | Approved | Hidden) {
        return Err(card_superseded_error());
    }
    match (card.state, next, &card.body) {
        (Open, Hidden, _)
        | (Open, Started, CardBody::Task { .. })
        | (Open, Approved, CardBody::Action { .. } | CardBody::Task { send_to: Some(_), .. })
        | (Approved, Sent | Uncertain | Failed, _) => Ok(()),
        (Hidden, Open, _) if !card.is_expired() && !card.is_superseded() && (card.dismissed.is_some() || card.dismissal.is_some()) => Ok(()),
        // Só quem mandou sabe que nada saiu.
        (Approved, Open, _) => Ok(()),
        (_, Open, _) => Err(not_dismissed()),
        (Open, Approved, CardBody::Task { .. }) => Err(Error::invalid("Diga a sessão que recebe o pedido.")),
        (Open, Started, _) => Err(Error::invalid(
            "Tarefa se inicia e ação se aprova; este cartão é do outro tipo.",
        )),
        (_, Started | Approved | Hidden, _) => Err(Error::new(
            409,
            "assistant_card_not_open",
            "Este cartão já foi usado ou escondido.",
        )),
        _ => Err(Error::new(
            409,
            "assistant_card_state",
            "O cartão não pode mudar para este estado.",
        )),
    }
}

fn validate_settings(settings: &mut Settings, now: DateTime<Utc>) -> Result<(), Error> {
    settings.times.sort();
    settings.weekdays.sort_unstable();
    if settings.times.is_empty()
        || settings.times.len() > 24
        || settings.times.windows(2).any(|pair| pair[0] == pair[1])
    {
        return Err(Error::invalid("Escolha de 1 a 24 horários diferentes."));
    }
    // O mesmo formato e a mesma regra das tarefas agendadas, que calculam a próxima rodada.
    for time in &settings.times {
        let schedule = Schedule::Weekly {
            time: time.clone(),
            weekdays: settings.weekdays.clone(),
        };
        next_run(&schedule, now, &Utc).map_err(|error| Error::invalid(error.message))?;
    }
    settings.instructions = settings.instructions.trim().to_owned();
    if settings.instructions.chars().count() > MAX_INSTRUCTIONS || settings.instructions.contains('\0') {
        return Err(Error::invalid(format!("As instruções cabem em até {MAX_INSTRUCTIONS} caracteres.")));
    }
    settings.excluded_integrations.sort();
    settings.excluded_integrations.dedup();
    if settings.excluded_integrations.len() > EXCLUDED_MAX || settings.excluded_integrations.iter().any(|id| !short(id, 128)) {
        return Err(Error::invalid("Lista de integrações fora do Assistente inválida."));
    }
    let mut channels = BTreeSet::new();
    settings.watched_channels.retain(|channel| channels.insert(channel.id.clone()));
    if settings.watched_channels.len() > hangar_api::assistant::WATCHED_MAX {
        return Err(Error::invalid(format!("Dá para acompanhar até {} canais do Slack.", hangar_api::assistant::WATCHED_MAX)));
    }
    let channel_id = |id: &str| (2..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    // O nome entra no pedido da rodada e qualquer membro do canal o troca: só o que um nome de canal do Slack tem.
    let channel_name = |name: &str| short(name, 80) && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if let Some(channel) = settings.watched_channels.iter().find(|channel| !channel_id(&channel.id) || !channel_name(&channel.name)) {
        return Err(Error::invalid(format!("Canal do Slack inválido: '{}' ({}).", channel.name, channel.id)));
    }
    if settings.watched_channels.iter().any(|channel| channel.integration.as_deref().is_some_and(|id| !short(id, 128))) {
        return Err(Error::invalid("Integração de canal do Slack inválida."));
    }
    if !PENDING_AFTER_HOURS.contains(&settings.pending_after_hours) {
        return Err(Error::invalid(format!("Avisar depois de: escolha entre {PENDING_AFTER_HOURS:?} horas.")));
    }
    let mut seen = BTreeSet::new();
    for item in &mut settings.ignored {
        *item = item.trim().to_owned();
        if !short(item, IGNORED_ITEM_MAX) || !seen.insert(item.to_lowercase()) {
            return Err(Error::invalid(format!(
                "Cada item ignorado precisa de até {IGNORED_ITEM_MAX} caracteres, sem repetir: '{item}'."
            )));
        }
    }
    if settings.ignored.len() > IGNORED_MAX {
        return Err(Error::invalid(format!("Dá para ignorar até {IGNORED_MAX} itens.")));
    }
    if !valid_model(&settings.model) {
        return Err(Error::invalid("Informe o nome do modelo, como sonnet."));
    }
    if let Some(raw) = settings.effort.take() {
        let normalized = raw.trim().to_ascii_lowercase();
        if !normalized.is_empty() {
            if !hangar_api::assistant::EFFORT_LEVELS.contains(&normalized.as_str()) {
                return Err(Error::invalid(format!(
                    "Esforço inválido: '{raw}'. Use low, medium, high, max ou vazio (padrão)."
                )));
            }
            settings.effort = Some(normalized);
        }
    }
    validate_engines(&mut settings.engines)?;
    validate_call_voice(settings)?;
    validate_watched_contacts(&mut settings.watched_contacts)?;
    if !(hangar_api::assistant::QUOTA_CEILING_MIN..=100).contains(&settings.quota_ceiling_pct) {
        return Err(Error::invalid(format!(
            "O teto de uso da conta precisa ficar entre {}% e 100%.",
            hangar_api::assistant::QUOTA_CEILING_MIN
        )));
    }
    Ok(())
}

fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 64
        && model.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'[' | b']'))
}

/// O id do catálogo da conta: o provedor próprio do Codex usa `/` e `:` (`qwen/qwen3-coder`, `llama3:8b`). Vai como um
/// argumento só, sem shell.
fn valid_engine_model(model: &str) -> bool {
    model.chars().count() <= 128 && !model.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// A conta como a lista de contas do motor a identifica: pasta absoluta no Claude, id curto no Codex e no Antigravity.
fn validate_engines(engines: &mut [hangar_api::assistant::EngineSlot]) -> Result<(), Error> {
    use hangar_api::assistant::{ENGINES_MAX, EngineProvider};
    if engines.len() > ENGINES_MAX {
        return Err(Error::invalid(format!("A lista de motores cabe até {ENGINES_MAX} contas.")));
    }
    let mut seen = BTreeSet::new();
    for slot in engines.iter_mut() {
        slot.model = slot.model.trim().to_owned();
        // `default` é o id que a rota de contas do Antigravity dá à padrão: a mesma conta da lista, e a mesma linha de cota.
        if slot.provider == EngineProvider::Antigravity && slot.account.as_deref().map(str::trim) == Some("default") {
            slot.account = None;
        }
        // Vazio é o modelo padrão do motor.
        if !slot.model.is_empty() && !valid_engine_model(&slot.model) {
            return Err(Error::invalid(format!("Modelo inválido na lista de motores: '{}'.", slot.model)));
        }
        if let Some(account) = &mut slot.account {
            *account = account.trim().to_owned();
            let ok = match slot.provider {
                // A pasta de `/api/claude-configs`: `C:\\Users\\…` no Windows.
                EngineProvider::Claude => std::path::Path::new(account.as_str()).is_absolute() && short(account, 512),
                EngineProvider::Codex | EngineProvider::Antigravity => account_id(account),
            };
            if !ok {
                return Err(Error::invalid(format!("Conta inválida na lista de motores: '{account}'.")));
            }
        }
        if !seen.insert((slot.provider, slot.account.clone())) {
            return Err(Error::invalid("A mesma conta aparece duas vezes na lista de motores."));
        }
    }
    Ok(())
}

/// Os contatos vigiados: conversa de telefone ou grupo, sem repetir no mesmo número, até `WATCHED_CONTACTS_MAX` por
/// número, e "Responder" só no número de agente (o pessoal só manda rascunho que o dono aprova).
fn validate_watched_contacts(contacts: &mut [WatchedContact]) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    let mut per_number: BTreeMap<WhatsappNumber, usize> = BTreeMap::new();
    for contact in contacts.iter_mut() {
        contact.jid = contact.jid.trim().to_owned();
        contact.name = contact.name.trim().to_owned();
        if !watched_jid(&contact.jid) {
            return Err(Error::invalid(format!("Contato vigiado inválido: '{}'.", contact.jid)));
        }
        if contact.name.chars().count() > 80 || contact.name.chars().any(char::is_control) {
            return Err(Error::invalid(format!("Nome de contato vigiado inválido: '{}'.", contact.name)));
        }
        if contact.number == WhatsappNumber::Personal && contact.mode == WatchMode::Reply {
            return Err(Error::invalid("No número pessoal o contato vigiado só avisa ou prepara rascunho."));
        }
        if !seen.insert((contact.number, contact.jid.clone())) {
            return Err(Error::invalid(format!("O contato '{}' aparece duas vezes no mesmo número.", contact.jid)));
        }
        let count = per_number.entry(contact.number).or_default();
        *count += 1;
        if *count > WATCHED_CONTACTS_MAX {
            return Err(Error::invalid(format!("Dá para vigiar até {WATCHED_CONTACTS_MAX} contatos em cada número.")));
        }
    }
    Ok(())
}

/// `<número>@s.whatsapp.net` ou `<id>@g.us`.
fn watched_jid(jid: &str) -> bool {
    let Some((user, server)) = jid.split_once('@') else { return false };
    match server {
        "s.whatsapp.net" => (8..=15).contains(&user.len()) && user.bytes().all(|b| b.is_ascii_digit()),
        "g.us" => (1..=64).contains(&user.len()) && user.bytes().all(|b| b.is_ascii_digit() || b == b'-'),
        _ => false,
    }
}

/// O id curto de conta do Codex e do Antigravity.
fn account_id(account: &str) -> bool {
    short(account, 128) && account.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@'))
}

/// A conta Codex da ligação com a mesma forma das contas Codex da lista de motores; se ela existe na máquina, o servidor
/// confere no `PUT`.
fn validate_call_voice(settings: &mut Settings) -> Result<(), Error> {
    use hangar_api::assistant::CallVoice;
    settings.call_voice_account = settings.call_voice_account.take().map(|account| account.trim().to_owned()).filter(|account| !account.is_empty());
    if let Some(account) = &settings.call_voice_account && !account_id(account) {
        return Err(Error::invalid(format!("Conta Codex inválida na voz da ligação: '{account}'.")));
    }
    if settings.call_voice == CallVoice::Codex && settings.call_voice_account.is_none() {
        return Err(Error::invalid("Escolha a conta Codex da voz da ligação."));
    }
    Ok(())
}

fn parse<T: serde::de::DeserializeOwned>(body: &str) -> Result<T, Error> {
    Ok(serde_json::from_str(body)?)
}

fn read_bodies<T: serde::de::DeserializeOwned>(
    connection: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<T>, Error> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(params, |row| row.get::<_, String>(0))?;
    let mut items = Vec::new();
    for row in rows {
        items.push(parse(&row?)?);
    }
    Ok(items)
}

fn check_message(message: &Message) -> Result<(), Error> {
    if message.text.len() > TEXT_MAX
        || message.text.contains('\0')
        || (message.text.trim().is_empty() && message.card.is_none() && message.attachments.is_empty() && message.pendings.is_empty())
    {
        return Err(Error::invalid(
            "A mensagem precisa de texto com até 32 KiB.",
        ));
    }
    if let Some(card) = &message.card {
        validate_card(&card.body)?;
    }
    Ok(())
}

/// Valida e deduplica as menções de sessão da mensagem do dono.
fn clean_mentions(mentions: Vec<SessionMention>) -> Result<Vec<SessionMention>, Error> {
    if mentions.len() > MAX_MENTIONS {
        return Err(Error::invalid(format!("A mensagem leva até {MAX_MENTIONS} menções de sessão.")));
    }
    let mut out = Vec::with_capacity(mentions.len());
    for mut mention in mentions {
        mention.token = mention.token.trim().to_owned();
        mention.target = mention.target.trim().to_owned();
        mention.name = mention.name.trim().to_owned();
        mention.machine = mention.machine.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        mention.machine_label = mention.machine_label.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        if !mention.token.starts_with('@') || !short(&mention.token, CARD_SESSION_MAX + 1) {
            return Err(Error::invalid(format!("Menção inválida: '{}'.", mention.token)));
        }
        if !short(&mention.target, CARD_SESSION_MAX) {
            return Err(Error::invalid(format!("Alvo de menção inválido: '{}'.", mention.target)));
        }
        if !hangar_core::ids::valid_session_name(&mention.name) {
            return Err(Error::invalid(format!("Nome de sessão inválido na menção: '{}'.", mention.name)));
        }
        if mention.machine.as_deref().is_some_and(|m| !short(m, MENTION_LABEL_MAX)) {
            return Err(Error::invalid("Identificador de máquina inválido na menção."));
        }
        if mention.machine_label.as_deref().is_some_and(|m| !short(m, MENTION_LABEL_MAX)) {
            return Err(Error::invalid("Rótulo de máquina inválido na menção."));
        }
        if !out.iter().any(|seen: &SessionMention| seen.token == mention.token && seen.target == mention.target) {
            out.push(mention);
        }
    }
    Ok(out)
}

fn insert_row(tx: &Transaction<'_>, message: &Message) -> Result<(), Error> {
    let body = serde_json::to_string(message)?;
    let card_id = message.card.as_ref().map(|card| card.id.as_str());
    tx.execute(
        "INSERT INTO messages(id, card_id, body) VALUES(?1, ?2, ?3)",
        params![message.id, card_id, body],
    )?;
    Ok(())
}

/// A última mensagem do dono respondida por uma rodada `done`.
const ANSWERED_MARK: &str = "answered_owner_message";

/// Avança a marca `name` para `message`; nunca volta para uma mensagem mais velha.
fn advance_mark(tx: &Transaction<'_>, name: &str, message: &str) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO marks(name, value) VALUES(?1, ?2)
        ON CONFLICT(name) DO UPDATE SET value = excluded.value
        WHERE COALESCE((SELECT seq FROM messages WHERE id = excluded.value), 0)
            > COALESCE((SELECT seq FROM messages WHERE id = marks.value), 0)",
        [name, message],
    )?;
    Ok(())
}

fn purge_rounds(tx: &Transaction<'_>, now: DateTime<Utc>) -> Result<(), Error> {
    let cutoff = (now - Duration::days(ROUND_DAYS)).timestamp();
    tx.execute("DELETE FROM rounds WHERE started < ?1", [cutoff])?;
    Ok(())
}

fn write_message(tx: &Transaction<'_>, message: &Message) -> Result<(), Error> {
    let body = serde_json::to_string(message)?;
    tx.execute(
        "UPDATE messages SET body=?2 WHERE id=?1",
        params![message.id, body],
    )?;
    Ok(())
}

fn read_round(connection: &Connection, id: &str) -> Result<Round, Error> {
    let body: String = connection
        .query_row("SELECT body FROM rounds WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .optional()?
        .ok_or_else(|| Error::missing("A rodada"))?;
    parse(&body)
}

/// O corpo gravado da rodada, sem `steps`: quem serve a rodada as monta (`round_steps`), com o fuso e as integrações
/// de agora.
fn round_body(round: &Round) -> Result<String, Error> {
    let mut body = serde_json::to_value(round)?;
    if let Some(fields) = body.as_object_mut() {
        fields.remove("steps");
    }
    Ok(body.to_string())
}

fn fail_running_in(tx: &Transaction<'_>, now: DateTime<Utc>) -> Result<usize, Error> {
    let running: Vec<Round> = read_bodies(
        tx,
        "SELECT body FROM rounds WHERE json_extract(body, '$.status') = 'running'",
        [],
    )?;
    let failed = running.len();
    for mut round in running {
        round.status = RoundStatus::Failed;
        round.finished_at = Some(stamp(now));
        write_round(tx, &round)?;
    }
    Ok(failed)
}

fn write_round(tx: &Transaction<'_>, round: &Round) -> Result<(), Error> {
    let body = round_body(round)?;
    tx.execute(
        "UPDATE rounds SET body=?2 WHERE id=?1",
        params![round.id, body],
    )?;
    Ok(())
}

fn read_settings(connection: &Connection) -> Result<Settings, Error> {
    connection
        .query_row("SELECT body FROM settings WHERE id=1", [], |row| {
            row.get::<_, String>(0)
        })
        .optional()?
        .map_or_else(|| Ok(Settings::default()), |body| parse(&body))
}

fn write_settings(tx: &Transaction<'_>, settings: &Settings) -> Result<(), Error> {
    let body = serde_json::to_string(settings)?;
    tx.execute(
        "INSERT INTO settings(id, body) VALUES(1, ?1) ON CONFLICT(id) DO UPDATE SET body=excluded.body",
        [body],
    )?;
    Ok(())
}
