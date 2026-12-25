use hangar_codex::proto::RequestId;
use hangar_core::{clock::ClockSample, ids::sha256_hex as sha256};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

mod batch;
pub const BATCH_TOO_LARGE: &str = "queue_batch_too_large";
pub const BATCH_SIZE_MESSAGE: &str = "texto do lote ultrapassa o limite do transporte";

const CALL_PREFIX: &str = "call::";
pub const CAP: usize = 1000;
const VERSION: u32 = 2;
/// Janela de chamadas recentes que nunca sai: cobre a repetição da mesma chamada e o ACK atrasado
/// de uma fase. Mesmo valor de `_RECENT_CALLS` em runtime_queue.py.
const RECENT_CALLS: u64 = 256;
/// Limite de tentativas antigas retidas em `op.wire_attempts` quando não há envio em voo.
const MAX_WIRE_ATTEMPTS: usize = 8;
/// Acima deste tamanho serializado, o recibo de `Prepare` guarda só o hash da intenção.
const PREPARE_RECEIPT_INLINE_LIMIT: usize = 4096;
const RECEIPT_METADATA: &[&str] = &["native", "message_id", "native_status", "cleanup", "code", "stage", "batch_id",
    "preserve_binding", "queued", "already_confirmed", "disposition", "draft",
    // A repetição da reabertura em bypass só se reconhece por estes campos (`reopen_claude`).
    "reopened", "mode", "current", "previous_non_plan"];
/// Ações cujo resultado é a operação inteira. Mesmo conjunto de `_OPERATION_RECEIPTS` em runtime_queue.py.
const OPERATION_RECEIPTS: &[&str] = &["prepare", "bind_dispatch", "bind_dispatch_if_prepared", "begin_dispatch", "mark_writing", "finish", "late_rpc_resolution"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status { Prepared, Dispatching, Accepted, Deferred, Rejected, Unknown, Confirmed }

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: String,
    pub payload: Value,
    pub entry_id: Option<String>,
    pub status: Status,
    pub result: Value,
    pub dispatch_cursor: Value,
    pub wire_attempts: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub terminal_finalized: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub entry_materialized: bool,
    /// Última chamada que tocou a operação; ausente na v1 = antiga.
    #[serde(default)]
    pub seq: u64,
}

impl Operation {
    fn new(id: &str, payload: Value, entry_id: Option<String>) -> Self {
        Self { id:id.into(), payload, entry_id, status:Status::Prepared,
            result:Value::Null, dispatch_cursor:Value::Null, wire_attempts:BTreeMap::new(), seq:0, terminal_finalized:false, entry_materialized:false }
    }
    fn slim(&mut self) -> bool {
        let mut changed = false;
        let slimmed = slim(&self.result);
        if slimmed != self.result {
            self.result = slimmed;
            changed = true;
        }
        for attempt in self.wire_attempts.values_mut() {
            if let Some(result) = attempt.get("result") {
                let slimmed = slim(result);
                if slimmed != *result {
                    attempt["result"] = slimmed;
                    changed = true;
                }
            }
        }
        changed
    }
    fn group<'a>(&'a self, key: &'a str) -> &'a str { self.payload["logical_id"].as_str().unwrap_or(key) }
    /// A ocorrência ainda pode confirmar esta operação? Na dúvida, sim.
    fn may_confirm(&self, record: &Value) -> bool {
        if self.entry_id.is_none() || self.status == Status::Confirmed { return false; }
        // Preparada ainda pode ligar cursor. Todo bind captura depois de a operação existir, então
        // quem nasce depois da poda nasce com cursor depois da ocorrência.
        if self.status == Status::Prepared { return true; }
        let cursor = &self.dispatch_cursor;
        if !cursor.is_object() { return false; }
        let (Some(offset),Some(cursor_offset)) = (record["offset"].as_i64(),cursor["offset"].as_i64()) else { return true };
        // O recibo compacto não guarda o timestamp; um cursor anterior ao arquivo ainda pode casar.
        if cursor["file_identity"].is_null() && cursor["absent_since"].as_f64().is_some() {
            return cursor["conversation"]==record["conversation"] && offset>=cursor_offset;
        }
        let same_file = cursor["file_identity"] == record["file_identity"] || cursor["file_identity"].is_null() && cursor_offset == 0;
        cursor["conversation"] == record["conversation"] && same_file && offset >= cursor_offset
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub version: u32,
    pub owner_key: String,
    pub generation: u64,
    pub name: String,
    pub rows: Vec<Value>,
    pub operations: BTreeMap<String, Operation>,
    pub used_occurrences: BTreeMap<String, Value>,
    pub runtime_state: Value,
    #[serde(default)]
    pub next_seq: u64,
}

/// Os recibos terminal ainda conferem transporte e limpeza; o conteúdo da resposta sai.
fn slim(result: &Value) -> Value {
    let mut result = result.clone();
    if let Some(payload) = result.as_object_mut().and_then(|object| object.get_mut("payload")) {
        let small:serde_json::Map<String,Value> = payload.as_object().into_iter().flat_map(|body|body.iter())
            .filter(|(key,value)|RECEIPT_METADATA.contains(&key.as_str()) && (value.is_boolean()
                || value.as_str().is_some_and(|text|text.chars().count()<=200)))
            .map(|(key,value)|(key.clone(),value.clone())).collect();
        *payload=if small.is_empty(){Value::Null}else{Value::Object(small)};
    }
    result
}

/// O recibo guarda a ação sem o volume: basta para detectar reuso do mesmo identificador.
fn receipt_payload(mut action: Value) -> Value {
    shrink_receipt_payload(&mut action);
    action
}

struct LimitCounter { written: usize, limit: usize }
impl io::Write for LimitCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.written = self.written.saturating_add(buf.len());
        if self.written > self.limit { return Err(io::Error::other("limit")); }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn exceeds_json_limit(value: &Value, limit: usize) -> bool {
    let mut counter = LimitCounter { written: 0, limit };
    serde_json::to_writer(&mut counter, value).is_err() && counter.written > limit
}

fn shrink_receipt_payload(action: &mut Value) -> bool {
    if action["kind"] == "set_runtime_state" {
        let changed = !action["state"].is_null();
        action["state"] = Value::Null;
        return changed;
    }
    // A repetição do avanço ainda precisa distinguir outro estado; a vista inteira (comandos incluídos) não.
    if action["kind"] == "advance_lifecycle" && !action["state"].is_string() {
        action["state"] = Value::String(fingerprint(&action["state"]));
        return true;
    }
    // Intenção grande (ex.: frame com imagem em base64) já mora na operação; no recibo basta o hash.
    if action["kind"] == "prepare" && !action["payload"].is_string()
        && exceeds_json_limit(&action["payload"], PREPARE_RECEIPT_INLINE_LIMIT) {
        action["payload"] = Value::String(fingerprint(&action["payload"]));
        return true;
    }
    if action.get("result").is_some() {
        let slimmed = slim(&action["result"]);
        if slimmed != action["result"] {
            action["result"] = slimmed;
            return true;
        }
    }
    false
}

fn wire_attempt_order(wire_id: &str) -> (u64, &str) {
    let tail = wire_id.rsplit(':').next().and_then(|part| part.parse::<u64>().ok()).unwrap_or(0);
    (tail, wire_id)
}

/// Mantém `op.wire_attempts` limitado quando não há tentativa em voo, preservando os predicados
/// lidos pela recuperação (`!is_empty()`, `terminal:<gen>:`, `terminal:` e tentativa != `not_written`).
/// Só tentativas do terminal: as de fase e de RPC são lidas uma a uma (`maybe_written`, `LateRpcResolution`).
fn prune_wire_attempts(op: &mut Operation, generation: u64) -> bool {
    if matches!(op.status, Status::Dispatching | Status::Unknown) || op.wire_attempts.len() <= MAX_WIRE_ATTEMPTS
        || !op.wire_attempts.keys().all(|key| key.starts_with("terminal:")) {
        return false;
    }
    let current_prefix = format!("terminal:{generation}:");
    let mut ranked: Vec<String> = op.wire_attempts.keys().cloned().collect();
    ranked.sort_by(|a, b| wire_attempt_order(b).cmp(&wire_attempt_order(a)));
    let mut keep = BTreeSet::new();
    if let Some(key) = ranked.iter().find(|key| key.starts_with(&current_prefix)) {
        keep.insert(key.clone());
    }
    if let Some(key) = ranked.iter().find(|key| key.starts_with("terminal:")) {
        keep.insert(key.clone());
    }
    if let Some(key) = ranked.iter().find(|key| op.wire_attempts[key.as_str()]["status"] != "not_written") {
        keep.insert(key.clone());
    }
    for key in ranked {
        if keep.len() >= MAX_WIRE_ATTEMPTS { break; }
        keep.insert(key);
    }
    let before = op.wire_attempts.len();
    op.wire_attempts.retain(|key, _| keep.contains(key));
    op.wire_attempts.len() < before
}

/// sha256 do JSON com as chaves ordenadas, como a igualdade de `Value`, que ignora a ordem.
fn fingerprint(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                Value::Object(entries.into_iter().map(|(key, value)| (key.clone(), sorted(value))).collect())
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sha256(&serde_json::to_vec(&sorted(value)).expect("Value tem chaves String e números finitos"))
}

/// Formato que guardava o catálogo de comandos num arquivo irmão: o principal levava o sha256 dele aqui e
/// `commands: null` na vista. Só é lido; a gravação volta a embutir o catálogo e apaga o irmão.
const COMMANDS_REF: &str = "commands_ref";

fn commands_path(state_path: &Path) -> PathBuf { state_path.with_extension("commands") }

/// Devolve à vista lida do principal o catálogo do arquivo irmão e diz o sha256 conferido. Irmão ausente,
/// ilegível ou de outro conteúdo deixa a vista sem catálogo, e a fila abre igual: a sessão só o pede de novo
/// quando um processo novo dela sobe. `kept` é o catálogo que a memória ainda tem: se é o que o principal
/// aponta, volta à vista.
fn decode(state: &mut State, state_path: &Path, kept: Option<&Value>) -> Option<String> {
    let reference = state.runtime_state.as_object_mut()?.shift_remove(COMMANDS_REF)?;
    // Havia referência: o irmão, se ainda existir, sai na gravação seguinte, leia-se ele ou não.
    let hash = reference.as_str().unwrap_or_default().to_owned();
    let view = state.runtime_state.get_mut("view")?.as_object_mut()?;
    // Catálogo embutido ao lado da referência: gravado pelo binário anterior, que não conhece o irmão.
    if view.get("commands").is_some_and(|commands| !commands.is_null()) { return Some(hash); }
    let commands = read_replaced(&commands_path(state_path)).ok().filter(|bytes| sha256(bytes) == hash)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    if let Some(commands) = commands {
        view.insert("commands".into(), commands);
        return Some(hash);
    }
    // O principal que falhou depois de o irmão trocar ainda aponta o catálogo anterior.
    if let Some(kept) = kept.filter(|kept| serde_json::to_vec(kept).is_ok_and(|bytes| sha256(&bytes) == hash)) {
        view.insert("commands".into(), kept.clone());
        return Some(hash);
    }
    tracing::warn!(code = "queue_commands_unreadable", key = %state.owner_key, "catálogo de comandos da fila ausente ou de outro conteúdo; a vista fica sem ele");
    Some(hash)
}

/// Apaga o arquivo legado (`state.json`) e o catálogo irmão (`.commands`) após a migração para o SQLite WAL.
fn cleanup_legacy_files(state_path: &Path, had_commands: bool) {
    if had_commands
        && let Err(error) = std::fs::remove_file(commands_path(state_path))
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(code = "queue_commands_left", io_kind = ?error.kind(), "catálogo de comandos antigo ficou no disco");
    }
    if let Err(error) = std::fs::remove_file(state_path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(code = "queue_commands_left", io_kind = ?error.kind(), "estado legado da fila ficou no disco após migração");
    }
}

/// Normaliza um estado já carregado (migra v1->v2, enxuga recibos e confirma comandos locais antigos).
fn normalize_state(mut state: State) -> io::Result<(State, bool)> {
    let mut migrated = state.version == 1;
    if migrated {
        state.version = VERSION;
        state.next_seq = RECENT_CALLS + 1;
    }
    if state.version != VERSION
        || state.next_seq == 0
        || !state.rows.iter().all(Value::is_object)
        || !state.runtime_state.is_object()
    {
        return Err(invalid("estado da fila incompatível"));
    }
    for (_, receipt) in state.operations.iter_mut().filter(|(key, _)| key.starts_with(CALL_PREFIX)) {
        migrated |= shrink_receipt_payload(&mut receipt.payload);
    }
    if !needs_terminal_recovery(&state) {
        migrated |= confirm_answered_commands(&mut state);
        migrated |= confirm_side_questions(&mut state);
        migrated |= state.compact_inner();
    }
    Ok((state, migrated))
}

impl State {
    pub fn terminal_write_blocked(&self,conversation:&str)->bool {
        let barrier=&self.runtime_state["terminal_write_barrier"];
        if barrier.is_object() && (barrier["conversation"].is_null() || barrier["conversation"]==conversation) {return true;}
        // A trava gravada é uma só: a incerta de outra conversa também segura a escrita na dela.
        let conversation=Value::from(conversation);
        self.operations.iter().any(|(key,op)|!key.starts_with(CALL_PREFIX) && holds_terminal_write(op,&conversation))
    }
    /// Alguma entrega sem prova ainda: trocar o servidor agora perderia o que decide se ela chegou.
    pub fn delivery_uncertain(&self)->bool {
        self.runtime_state["terminal_write_barrier"].is_object() || !uncertain_entries(self).is_empty()
            || self.operations.iter().any(|(key,op)|!key.starts_with(CALL_PREFIX) && (holds_terminal_write(op,&Value::Null)
                || op.status==Status::Dispatching && op.entry_id.is_some() && op.payload["kind"]=="input"))
    }
    /// O `GiveUpUnproved` desistiria de alguma entrada agora? Toda ação grava a fila, até a que não muda nada.
    pub fn unproved_due(&self,now:f64,grace:f64)->bool {
        let uncertain=uncertain_entries(self);
        self.rows.iter().any(|row|unproved_since(&self.operations,&uncertain,row).is_some_and(|since|since+grace<=now))
    }
    /// Linha mais antiga que a drenagem ainda entregaria (mesmo filtro do `Claim`): a nova espera atrás dela.
    pub fn pending_ahead(&self,min_ts:f64)->bool {
        self.rows.iter().any(|r|r["delivered"]==false && current(r,min_ts) && !self.protected(row_id(r)))
    }
    pub fn new(key: &str, generation: u64, name: &str, rows: Vec<Value>) -> Self {
        Self { version:VERSION, owner_key:key.into(), generation, name:name.into(), rows,
            operations:BTreeMap::new(), used_occurrences:BTreeMap::new(), runtime_state:json!({}), next_seq:1 }
    }

    /// Lê v1 ou v2 já podado; devolve se precisa regravar (veio da v1 ou confirmou comando
    /// local antigo). Sem ordem gravada, tudo o que veio da v1 conta como antigo: fora da janela já na leitura.
    pub fn load(bytes: &[u8]) -> io::Result<(Self, bool)> {
        let state: State = serde_json::from_slice(bytes).map_err(|_| invalid("estado da fila inválido"))?;
        normalize_state(state)
    }

    /// Poda o que nada mais lê; mesma regra do `compact` em runtime_queue.py.
    /// Fica: as últimas RECENT_CALLS chamadas (recibo e operação tocada), operação não final,
    /// operação de entrada ainda não confirmada e o grupo inteiro (raiz + fases por `logical_id`)
    /// de quem ficou. Operação final que fica perde o conteúdo da resposta (`slim`). Ocorrência
    /// usada só sai quando nenhuma operação restante pode casá-la.
    pub fn compact(&mut self) {
        self.compact_inner();
    }

    fn compact_inner(&mut self) -> bool {
        let mut shrunk = false;
        let cutoff = self.next_seq.saturating_sub(RECENT_CALLS);
        let open_rows: BTreeSet<&str> = self.rows.iter().filter(|r| r["confirmed"] != true)
            .flat_map(|row|std::iter::once(row_id(row)).chain(row["batch_entries"].as_array().into_iter().flatten().map(row_id))).collect();
        let held = |key: &str, op: &Operation| op.seq >= cutoff || !key.starts_with(CALL_PREFIX)
            && (!matches!(op.status, Status::Accepted | Status::Rejected | Status::Confirmed)
                || op.entry_id.as_deref().is_some_and(|id| open_rows.contains(id)));
        let groups: BTreeSet<String> = self.operations.iter().filter(|(key, op)| !key.starts_with(CALL_PREFIX) && held(key, op))
            .map(|(key, op)| op.group(key).to_owned()).collect();
        let keep: BTreeSet<String> = self.operations.iter().filter(|(key, op)| held(key, op)
            || !key.starts_with(CALL_PREFIX) && groups.contains(op.group(key))).map(|(key, _)| key.clone()).collect();
        self.operations.retain(|key, _| keep.contains(key));
        let generation = self.generation;
        for (_, op) in self.operations.iter_mut().filter(|(key, _)| !key.starts_with(CALL_PREFIX)) {
            if matches!(op.status, Status::Accepted | Status::Rejected | Status::Confirmed) { shrunk |= op.slim(); }
            shrunk |= prune_wire_attempts(op, generation);
        }
        // A intenção e o histórico de tentativas já moram na operação; quem repete a chamada só lê
        // `status` e `result`. Sem isto cada fase copiava a intenção inteira e todas as `wire_attempts`.
        for (_, receipt) in self.operations.iter_mut().filter(|(key, receipt)| key.starts_with(CALL_PREFIX)
            && OPERATION_RECEIPTS.contains(&receipt.payload["kind"].as_str().unwrap_or(""))) {
            if let Some(intent) = receipt.result.get_mut("payload") && !intent.is_null() {
                *intent = Value::Null;
                shrunk = true;
            }
            if let Some(attempts) = receipt.result.get_mut("wire_attempts").and_then(Value::as_object_mut)
                && !attempts.is_empty() {
                attempts.clear();
                shrunk = true;
            }
        }
        // O conteúdo selado mora na linha; recibo de reserva só precisa lembrar quais IDs escolheu.
        for receipt in self.operations.values_mut().filter(|receipt|receipt.payload["kind"]=="claim_batch") {
            if let Some(rows)=receipt.result.as_array_mut() {for row in rows {*row=json!({"id":row["id"]});}}
        }
        // Linha confirmada não volta a confirmar (ConfirmOccurrence recusa), mesmo que a resposta
        // tardia tenha devolvido a operação para `accepted`.
        let confirmed_rows: BTreeSet<&str> = self.rows.iter().filter(|r| r["confirmed"] == true).filter_map(|r| r["id"].as_str()).collect();
        let candidates: Vec<&Operation> = self.operations.iter().filter(|(key, op)| !key.starts_with(CALL_PREFIX)
            && !op.entry_id.as_deref().is_some_and(|id| confirmed_rows.contains(id))).map(|(_, op)| op).collect();
        self.used_occurrences.retain(|_, record| !record.is_object() || candidates.iter().any(|op| op.may_confirm(record)));
        shrunk
    }

    fn protected(&self, entry_id: &str) -> bool {
        self.operations.iter().any(|(key, op)| !key.starts_with(CALL_PREFIX)
            && op.entry_id.as_deref() == Some(entry_id) && matches!(op.status, Status::Dispatching | Status::Unknown))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Load,
    Append { text:String, delivered:bool, ts:Option<f64>, pre_transcript:bool, entry_id:Option<String> },
    /// Mensagem mandada "Na conversa": espera como a do `Append`, mas a marca a tira do painel da fila e a
    /// deixa como bolha na conversa.
    AppendConversation { text:String, pre_transcript:bool, entry_id:Option<String> },
    /// `confirms`: o comando que a CLI respondeu sozinha, sem linha no transcript.
    AppendLocal { text:String, entry_id:Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")] confirms:Option<String>,
        /// Aviso de hook: `notice` é o código do aviso (`hook_failed`, `hook_prompt`) e `hook_error` o detalhe.
        #[serde(default, skip_serializing_if = "Option::is_none")] hook_error:Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")] notice:Option<String>,
        /// O mapa `notice_meta` do evento: chave de ignorar, hook e total.
        #[serde(default, skip_serializing_if = "Option::is_none")] meta:Option<Value> },
    Claim { min_ts:f64, limit:Option<usize>, entry_id:Option<String> },
    ClaimBatch { min_ts:f64 },
    SetDelivered { entry_id:String, value:bool, steered:bool },
    /// A entrada entregue que o agente não chegou a ler volta a esperar a vez, para a drenagem levá-la de novo.
    Requeue { entry_id:String },
    Abandon { entry_id:String },
    GiveUp { entry_id:String },
    /// Entregue há mais de `grace` s e sem prova vira desistida; o prazo conta do despacho (`dispatched_ts`) ou da
    /// reivindicação (`claimed_ts`), campos só do Rust na linha.
    GiveUpUnproved { now:f64, grace:f64 },
    BumpAttempts { entry_id:String },
    EntryDelivered { entry_id:String },
    Confirm { entry_ids:Vec<String> },
    /// Os hooks `UserPromptSubmit` começaram para a entrada já entregue: aceita, falta o registro real.
    MarkConsumed { entry_ids:Vec<String> },
    Prune { min_ts:f64 },
    Reconcile { committed:Vec<String>, min_ts:f64, now:f64, grace:f64, max_attempts:u64,
        confirm_only:bool, na_fila_tui:Vec<String> },
    Remove { entry_id:String },
    /// O X do painel: tira a entrada que ainda espera a vez. `"cancelled"`, `"not_waiting"` ou `"absent"`.
    Cancel { entry_id:String },
    /// Troca a entrada que espera por uma cópia `new_id` com a hora de agora, numa gravação só: falha nunca deixa as
    /// duas na fila. `"restamped"`, `"not_waiting"` ou `"absent"`.
    Restamp { entry_id:String, new_id:String, pre_transcript:bool },
    /// Troca o texto da entrada que espera; a intenção adiada guardada na operação leva o texto novo.
    Edit { entry_id:String, text:String },
    /// Põe a entrada antes de `before_id`; `None` é o fim da fila. Só entre as que esperam.
    Reorder { entry_id:String, before_id:Option<String> },
    /// Põe a entrada na frente das que esperam: a próxima drenagem a leva.
    Promote { entry_id:String },
    Clear,
    Rename { name:String },
    Prepare { id:String, payload:Value, entry_id:Option<String> },
    /// Resposta assíncrona reservada: a entrada e a operação de mesmo id nascem juntas, ou nenhuma.
    ReserveAsyncAnswer { entry_id:String, text:String, payload:Value },
    BindDispatch { id:String, cursor:Value },
    /// O passo lógico de várias escritas: a primeira amarra o cursor; a que chega depois do despacho dele
    /// segue sem trocar nada, conferido aqui dentro em vez de numa foto que outra escrita já mudou.
    BindDispatchIfPrepared { id:String, cursor:Value },
    /// `staged`: o despacho começou sem efeito no terminal; `MarkWriting` avisa antes da primeira
    /// escrita. Interrompida antes disso, a tentativa volta à fila em vez de ficar incerta.
    BeginDispatch { id:String, wire_id:String, #[serde(default, skip_serializing_if = "std::ops::Not::not")] staged:bool },
    MarkWriting { id:String, wire_id:String },
    Finish { id:String, status:Status, result:Value },
    ConfirmOccurrence { id:String, proof:super::receipt::ReceiptProof },
    ConfirmLegacy { entry_id:String, occurrence:super::receipt::Occurrence, normalized_text:String },
    LateRpcResolution { id:String, wire_id:String, request_id:RequestId, generation:u64, result:Value },
    Recover,
    EnsureProjection,
    SetRuntimeState { state:Value },
    /// Sob a mesma lease, depois de parar o ator antigo. Não devolve entradas incertas à fila.
    AdvanceLifecycle { generation:u64, state:Value },
    BindOpeningConversation { life:Value },
    ReplaceRows { rows:Vec<Value> },
}

pub struct Store {
    slot: String,
    wal: crate::wal::WalLease,
    projection_dir: PathBuf,
    /// Compartilhado com as leituras: a escrita troca o `Arc` inteiro, e a leitura não copia o estado.
    state: Arc<State>,
    fenced: bool,
    recover_before_compact: bool,
    /// Projeção segurada pelo envio direto: a linha só aparece depois do `BeginDispatch`, já entregue.
    held: bool,
    observer: Option<DeliveryObserver>,
}

impl Drop for Store {
    fn drop(&mut self) {
        // Garante visibilidade de qualquer escrita coalescida ainda na fila e despeja o cache vivo do slot.
        let _ = self.wal.flush_slot_if_pending(&self.slot);
        self.wal.release_slot(&self.slot);
    }
}

/// Funções do servidor chamadas para mensagens recém-confirmadas, após a gravação da fila.
#[derive(Clone, Copy)]
pub struct DeliveryObserver {
    pub tracks: fn(&str) -> bool,
    pub appended: fn(&str),
    pub delivered: fn(&str, &str, bool, Option<f64>),
    pub dispatch: fn(&State, &str, Option<u64>),
}

fn appended_id(action: &Action) -> Option<String> {
    match action {
        Action::Append { entry_id, .. } | Action::AppendConversation { entry_id, .. } => entry_id.clone(),
        _ => None,
    }
}

enum DispatchUpdate {
    Operation(String),
    Confirmed(String, u64),
    GiveUpUnproved,
}

impl DispatchUpdate {
    fn of(action: &Action) -> Option<Self> {
        match action {
            Action::GiveUp { entry_id: id } | Action::Abandon { entry_id: id }
                | Action::BeginDispatch { id, staged: false, .. } | Action::MarkWriting { id, .. }
                | Action::Finish { id, status: Status::Deferred | Status::Rejected, .. } => Some(Self::Operation(id.clone())),
            Action::ConfirmOccurrence { id, proof } => Some(Self::Confirmed(id.clone(), proof.occurrence.offset)),
            Action::ConfirmLegacy { entry_id, occurrence, .. } => Some(Self::Confirmed(entry_id.clone(), occurrence.offset)),
            Action::GiveUpUnproved { .. } => Some(Self::GiveUpUnproved),
            _ => None,
        }
    }

    // Só o resultado da ação sabe quais entradas venceram nesta gravação.
    fn entries(self, result: &Value, mut emit: impl FnMut(String, Option<u64>)) {
        match self {
            Self::Operation(id) => emit(id, None),
            Self::Confirmed(id, offset) => if result == true { emit(id, Some(offset)); },
            Self::GiveUpUnproved => {
                for id in result["given_up"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    emit(id.into(), None);
                }
            }
        }
    }
}

use hangar_core::fs::{QueueRefusal, invalid};

/// A frase da recusa, se o erro veio da fila; erros do sistema ou do serde ficam só com o tipo.
pub fn refusal(error: &io::Error) -> Option<&'static str> {
    error.get_ref().and_then(|inner|inner.downcast_ref::<QueueRefusal>()).map(|refusal|refusal.0)
}

/// A trava solta por um dono que acabou de sair pode demorar (as tarefas de E/S dele, o `LockFileEx`
/// do Windows). Só "ocupada" espera, até `limit` pelo relógio: contar voltas estendia o prazo quando
/// cada tentativa demorava.
pub fn acquire_lease_within(path: &Path, limit: std::time::Duration) -> io::Result<Arc<Lease>> {
    let deadline = std::time::Instant::now() + limit;
    loop {
        match acquire_lease(path) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline =>
                std::thread::sleep(std::time::Duration::from_millis(50).min(deadline.saturating_duration_since(std::time::Instant::now()))),
            outcome => return outcome,
        }
    }
}
/// Trava da fila de uma sessão. Solta por `unlock` no fim: fechar só o descritor a deixava presa
/// enquanto um filho de `fork` ainda antes do `exec` guardava a cópia herdada.
#[derive(Debug)]
pub struct Lease(File);
impl Drop for Lease {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!(code = "queue_lease_unlock_failed", io_kind = ?error.kind(), "trava da fila não foi solta; o descritor será fechado");
        }
    }
}
pub fn acquire_lease(path: &Path) -> io::Result<Arc<Lease>> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
    let file = options.open(path)?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(Arc::new(Lease(file)))
}
/// TUI e app-server que a vigia adotou nesta fila: outra TUI com a mesma chave é outra sessão.
pub const CODEX_LIFE: &str = "codex_life";

/// Apaga a fila de uma sessão encerrada (o estado no SQLite WAL, eventuais arquivos legados e,
/// com `projection`, a projeção por nome). Chamar com a trava; ausente é nada a apagar.
/// Remove primeiro os arquivos derivados (projeção, `.modes`, `.commands`) e só então apaga o
/// registro no SQLite e o `.json` legado, mantendo a limpeza retomável se alguma remoção falhar.
pub fn discard(state_path: &Path, projection_dir: &Path, projection: bool) -> io::Result<()> {
    let ignore_missing = |result: io::Result<()>| match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    let mut name = crate::wal::read_slot_name_sqlite(state_path)?;
    let legacy_bytes = match std::fs::read(state_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if name.is_none() && legacy_bytes.is_none() {
        return Ok(());
    }
    if projection {
        if name.is_none()
            && let Some(bytes) = &legacy_bytes
            && let Ok((state, _)) = State::load(bytes)
        {
            name = Some(state.name);
        }
        if let Some(session_name) = name {
            ignore_missing(std::fs::remove_file(
                projection_dir.join(format!("{}.jsonl", sanitize(&session_name))),
            ))?;
        }
    }
    // O ciclo de modos gravado pelo executor terminal e o catálogo de comandos morrem com a fila da mesma vida.
    // Remove o JSON legado antes do SQLite para evitar que uma falha parcial ressuscite estado antigo no fallback.
    ignore_missing(std::fs::remove_file(state_path.with_extension("modes")))?;
    ignore_missing(std::fs::remove_file(commands_path(state_path)))?;
    ignore_missing(std::fs::remove_file(state_path))?;
    let _ = crate::wal::delete_sqlite(state_path)?;
    Ok(())
}

fn row_id(row: &Value) -> &str { row["id"].as_str().unwrap_or("") }
fn is_false(value:&bool)->bool {!*value}
fn current(row: &Value, min_ts: f64) -> bool {
    row["ts"].as_f64().unwrap_or(0.0) >= min_ts - if row["pre_transcript"] == true { 900.0 } else { 0.0 }
}
fn sanitize(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c,'_' | '-' | '.') { c } else { '-' }).collect()
}

/// A projeção da fila de `name`: o mesmo `.jsonl` que o `PromptQueue` do Python lê e grava pelo nome.
pub fn projection_path(projection_dir: &Path, name: &str) -> PathBuf { projection_dir.join(format!("{}.jsonl", sanitize(name))) }

impl Store {
    pub fn open(state_path: &Path, projection_dir: &Path, initial: State) -> io::Result<Self> {
        if let Some(parent) = state_path.parent() { std::fs::create_dir_all(parent)?; }
        std::fs::create_dir_all(projection_dir)?;
        let slot = crate::wal::slot_of(state_path)?;
        let wal = crate::wal::WalLease::open_for(state_path)?;
        let state = match wal.read_from_disk(&slot)? {
            Some((loaded, disk_revision)) => {
                let (state, migrated) = normalize_state(loaded)?;
                if state.owner_key != initial.owner_key { return Err(invalid("estado da fila incompatível")); }
                let state = Arc::new(state);
                if migrated && !needs_terminal_recovery(&state) {
                    wal.persist(&slot, Arc::clone(&state), crate::wal::DirtyMask::ALL, false, crate::wal::Urgency::Immediate)?;
                } else {
                    wal.seed_live_cache(&slot, disk_revision, Arc::clone(&state));
                }
                // O commit do caminho comum é `NORMAL`: sem a barreira, a queda de energia levaria o estado
                // migrado depois de os arquivos legados já terem sumido.
                wal.flush_slot(&slot)?;
                cleanup_legacy_files(state_path, true);
                state
            }
            None => match read_replaced(state_path) {
                Ok(bytes) => {
                    let (mut state, _) = State::load(&bytes)?;
                    if state.owner_key != initial.owner_key { return Err(invalid("estado da fila incompatível")); }
                    let had_commands = decode(&mut state, state_path, None).is_some();
                    let state = Arc::new(state);
                    wal.persist(&slot, Arc::clone(&state), crate::wal::DirtyMask::ALL, true, crate::wal::Urgency::Immediate)?;
                    wal.flush_slot(&slot)?;
                    cleanup_legacy_files(state_path, had_commands);
                    state
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let state = Arc::new(initial);
                    wal.persist(&slot, Arc::clone(&state), crate::wal::DirtyMask::ALL, true, crate::wal::Urgency::Immediate)?;
                    state
                }
                Err(error) => return Err(error),
            },
        };
        let recover_before_compact = needs_terminal_recovery(&state);
        wal.retain_slot(&slot);
        let mut store = Self {
            slot,
            wal,
            projection_dir: projection_dir.into(),
            state,
            fenced: false,
            recover_before_compact,
            held: false,
            observer: None,
        };
        store.ensure_projection()?;
        Ok(store)
    }

    pub fn with_delivery_observer(mut self, observer: DeliveryObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    pub fn state(&self) -> &State { &self.state }

    /// Garante que todas as mutações coalescidas já foram commitadas no banco WAL e propaga eventual
    /// falha de escrita anterior deste slot.
    pub fn flush(&self) -> io::Result<()> {
        self.wal.flush_slot(&self.slot)
    }

    pub fn ensure_projection(&mut self) -> io::Result<()> {
        self.held = false;
        let mut output = Vec::new();
        for row in &self.state.rows { serde_json::to_writer(&mut output, row)?; output.push(b'\n'); }
        let path = self.projection_dir.join(format!("{}.jsonl", sanitize(&self.state.name)));
        // Mesma regra do Python: as etapas de uma entrega não mudam as mensagens, e regravar igual
        // custava dois fsync por chamada, leituras incluídas. Compara com o arquivo para continuar
        // consertando o que mudou por fora.
        if std::fs::read(&path).ok().as_deref() != Some(output.as_slice()) { atomic_write(&path, &output)?; }
        if let Some(previous) = self.state.runtime_state["_queue_previous_name"].as_str()
            .filter(|p| *p != self.state.name) {
            match std::fs::remove_file(self.projection_dir.join(format!("{}.jsonl", sanitize(previous)))) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// Depois de uma gravação que falhou, o banco WAL no disco é a verdade: rejeita patches
    /// pendentes dependentes, relê a base confirmada do disco e só então libera o erro do slot.
    pub fn unfence(&mut self) -> io::Result<()> {
        if self.wal.has_slot_error(&self.slot) {
            self.fenced = true;
        }
        if self.fenced {
            self.wal.drain_failed_slot(&self.slot);
            self.wal.invalidate_live(&self.slot);
            let (loaded, disk_revision) = self.wal.read_direct_no_flush(&self.slot)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "estado da fila ausente"))?;
            let (normalized, migrated) = normalize_state(loaded)?;
            let state = Arc::new(normalized);
            if migrated && !needs_terminal_recovery(&state) {
                self.wal.persist(
                    &self.slot,
                    Arc::clone(&state),
                    crate::wal::DirtyMask::ALL,
                    true,
                    crate::wal::Urgency::Immediate,
                )?;
            } else {
                self.wal.seed_live_cache(&self.slot, disk_revision, Arc::clone(&state));
            }
            self.state = state;
            self.recover_before_compact = needs_terminal_recovery(&self.state);
            self.ensure_projection()?;
            self.wal.clear_slot_error(&self.slot);
            self.fenced = false;
        }
        Ok(())
    }

    fn needs_unfence(&mut self) -> bool {
        if self.wal.has_slot_error(&self.slot) {
            self.fenced = true;
        }
        self.fenced
    }

    pub fn exec(&mut self, generation: u64, call_id: &str, clock: ClockSample, action: Action) -> io::Result<Value> {
        self.exec_held(generation, call_id, clock, action, false)
    }

    /// `hold`: grava no SQLite (sem fsync, `NORMAL`) mas não publica a projeção; ela segue segurada só pelo `BindDispatch`
    /// seguinte, e qualquer outra ação (o `BeginDispatch` que marca entregue, o `Finish` que adia) a publica.
    pub fn exec_held(&mut self, generation: u64, call_id: &str, clock: ClockSample, action: Action, hold: bool) -> io::Result<Value> {
        self.exec_validated(generation,call_id,clock,action,hold,None)
    }

    /// Executa várias ações em sequência numa única gravação durável (`wal.persist`) e numa única
    /// sincronização da projeção. Preserva idempotência por `call_id` e atomicidade: se qualquer
    /// ação falhar, nem o estado em memória nem o disco mudam.
    pub fn exec_batch(
        &mut self,
        generation: u64,
        clock: ClockSample,
        actions: Vec<(String, Action)>,
    ) -> io::Result<Vec<Value>> {
        self.exec_batch_held(generation, clock, actions, false)
    }

    pub fn exec_batch_held(
        &mut self,
        generation: u64,
        clock: ClockSample,
        actions: Vec<(String, Action)>,
        hold: bool,
    ) -> io::Result<Vec<Value>> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        let was_held = self.held;
        self.unfence()?;
        let mut state = (*self.state).clone();
        let mut results = Vec::with_capacity(actions.len());
        let mut mutated = false;
        let mut recovered = false;
        let mut next_held = was_held;
        let mut need_projection_readonly = false;
        let mut hints = Vec::with_capacity(actions.len());
        let mut dispatches = Vec::new();
        let mut appended = Vec::new();

        for (call_id, action) in actions {
            if call_id.is_empty() {
                return Err(invalid("operação da fila sem identificador"));
            }
            let binds = matches!(&action, Action::BindDispatch { .. } | Action::BindDispatchIfPrepared { .. });
            let receipt_id = format!("{CALL_PREFIX}{call_id}");
            let payload = receipt_payload(serde_json::to_value(&action)?);
            if generation != state.generation {
                let same_advance = matches!(&action, Action::AdvanceLifecycle { generation: next, .. }
                    if generation.checked_add(1) == Some(*next) && *next == state.generation)
                    && state.operations.get(&receipt_id).is_some_and(|receipt| receipt.payload == payload);
                if !same_advance {
                    return Err(invalid("geração da fila mudou"));
                }
            }
            if let Some(previous) = state.operations.get(&receipt_id) {
                if receipt_payload(previous.payload.clone()) != payload {
                    return Err(invalid("identificador reutilizado com outra operação"));
                }
                let result = if previous.payload["kind"] == "claim_batch" {
                    json!(previous.result.as_array().into_iter().flatten().filter_map(|claimed|
                        state.rows.iter().find(|row| row_id(row) == row_id(claimed)).cloned()).collect::<Vec<_>>())
                } else {
                    previous.result.clone()
                };
                need_projection_readonly = true;
                next_held = false;
                results.push(result);
                continue;
            }
            let readonly = matches!(&action, Action::Load | Action::EntryDelivered { .. } | Action::EnsureProjection);
            if readonly {
                need_projection_readonly = true;
                next_held = false;
            }
            let target = match &action {
                Action::Prepare { id, .. } | Action::BindDispatch { id, .. } | Action::BindDispatchIfPrepared { id, .. }
                | Action::BeginDispatch { id, .. } | Action::MarkWriting { id, .. }
                | Action::Finish { id, .. } | Action::LateRpcResolution { id, .. } | Action::ConfirmOccurrence { id, .. }
                | Action::ReserveAsyncAnswer { entry_id: id, .. } => Some(id.clone()),
                _ => None,
            };
            let targeted = target.is_some();
            if !readonly {
                hints.push(crate::wal::ActionHint::of(&action, &state));
            }
            if self.recover_before_compact && !recovered && !readonly && !matches!(&action, Action::Recover) {
                apply(&mut state, Action::Recover, clock, &call_id)?;
                recovered = true;
            }
            let update = self.observer.and_then(|_| DispatchUpdate::of(&action));
            if let Some(id) = self.observer.and_then(|_| appended_id(&action)) { appended.push(id); }
            let result = apply(&mut state, action, clock, &call_id)?;
            if let Some(update) = update {
                update.entries(&result, |id, offset| dispatches.push((id, offset)));
            }
            if !readonly {
                let seq = state.next_seq;
                state.next_seq += 1;
                if let Some(op) = target.and_then(|id| state.operations.get_mut(&id)) {
                    op.seq = seq;
                }
                let mut receipt = Operation::new(&receipt_id, payload, None);
                receipt.status = Status::Accepted;
                receipt.result = result.clone();
                if targeted && receipt.result.is_object() {
                    let mut op: Operation = serde_json::from_value(receipt.result.clone())?;
                    op.slim();
                    receipt.result = serde_json::to_value(op)?;
                }
                receipt.seq = seq;
                state.operations.insert(receipt_id, receipt);
                mutated = true;
                next_held = hold || (binds && next_held);
            }
            results.push(result);
        }

        if mutated {
            state.compact();
            let dirty = if recovered {
                crate::wal::DirtyMask::ALL
            } else {
                let mut dirty = crate::wal::DirtyMask::EMPTY;
                for hint in hints {
                    dirty = dirty.merge(hint.dirty(&self.state, &state));
                }
                dirty
            };
            let next_state = Arc::new(state);
            self.fenced = true;
            // `exec_batch` grava no SQLite (sem fsync, `NORMAL`) antes de publicar projeção ou retornar.
            self.wal.persist(&self.slot, Arc::clone(&next_state), dirty, false, crate::wal::Urgency::Immediate)?;
            if let Some(observer) = self.observer {
                for id in appended { (observer.appended)(&id); }
                for (id, offset) in dispatches { (observer.dispatch)(&next_state, &id, offset); }
            }
            if let Some(observer) = self.observer && (observer.tracks)(&next_state.name) {
                for row in newly_confirmed(&self.state, &next_state) {
                    (observer.delivered)(&next_state.name, row["text"].as_str().unwrap_or(""), row["steered"] == true, row_clock(row));
                }
            }
            self.state = next_state;
            self.fenced = false;
            self.recover_before_compact = false;
            self.held = next_held;
            if !self.held {
                self.ensure_projection()?;
            }
        } else if need_projection_readonly {
            self.ensure_projection()?;
        }
        Ok(results)
    }

    fn exec_validated(&mut self, generation:u64, call_id:&str, clock:ClockSample, action:Action, hold:bool, validate:Option<BatchValidator>) -> io::Result<Value> {
        // Lido sem zerar: ação que falha antes de gravar deixa a linha segurada para a próxima publicar.
        let was_held = self.held;
        let binds = matches!(&action, Action::BindDispatch { .. } | Action::BindDispatchIfPrepared { .. });
        self.unfence()?;
        if call_id.is_empty() { return Err(invalid("operação da fila sem identificador")); }
        let receipt_id = format!("{CALL_PREFIX}{call_id}");
        let payload = receipt_payload(serde_json::to_value(&action)?);
        if generation != self.state.generation {
            let same_advance=matches!(&action,Action::AdvanceLifecycle {generation:next,..}
                if generation.checked_add(1)==Some(*next) && *next==self.state.generation)
                && self.state.operations.get(&receipt_id).is_some_and(|receipt|receipt.payload==payload);
            if !same_advance { return Err(invalid("geração da fila mudou")); }
        }
        if let Some(previous) = self.state.operations.get(&receipt_id) {
            if receipt_payload(previous.payload.clone()) != payload { return Err(invalid("identificador reutilizado com outra operação")); }
            let result = if previous.payload["kind"]=="claim_batch" {
                json!(previous.result.as_array().into_iter().flatten().filter_map(|claimed|
                    self.state.rows.iter().find(|row|row_id(row)==row_id(claimed)).cloned()).collect::<Vec<_>>())
            }else{previous.result.clone()};
            self.ensure_projection()?;
            return Ok(result);
        }
        let readonly = matches!(&action, Action::Load | Action::EntryDelivered { .. } | Action::EnsureProjection);
        if readonly { self.ensure_projection()?; }
        let target = match &action {
            Action::Prepare { id, .. } | Action::BindDispatch { id, .. } | Action::BindDispatchIfPrepared { id, .. } | Action::BeginDispatch { id, .. } | Action::MarkWriting { id, .. }
            | Action::Finish { id, .. } | Action::LateRpcResolution { id, .. } | Action::ConfirmOccurrence { id, .. }
            | Action::ReserveAsyncAnswer { entry_id:id, .. } => Some(id.clone()),
            _ => None,
        };
        let targeted = target.is_some();
        let mut state = (*self.state).clone();
        let hint = (!readonly).then(|| crate::wal::ActionHint::of(&action, &state));
        let mut recovered = false;
        if self.recover_before_compact && !readonly && !matches!(&action,Action::Recover) {
            apply(&mut state,Action::Recover,clock,call_id)?;
            recovered = true;
        }
        let update = self.observer.and_then(|_| DispatchUpdate::of(&action));
        let appended = self.observer.and_then(|_| appended_id(&action));
        let mut result = apply(&mut state, action, clock, call_id)?;
        // A recusa acontece antes do diário e da projeção: os membros continuam editáveis.
        if let Some(validate)=validate {
            validate(&mut result)?;
            for row in result.as_array().into_iter().flatten() {
                if row["batch_entries"].is_array() && let Some(saved)=state.rows.iter_mut().find(|saved|row_id(saved)==row_id(row)) {*saved=row.clone();}
            }
        }
        if !readonly {
            let seq = state.next_seq;
            state.next_seq += 1;
            if let Some(op) = target.and_then(|id| state.operations.get_mut(&id)) { op.seq = seq; }
            let mut receipt = Operation::new(&receipt_id, payload, None);
            receipt.status = Status::Accepted;
            receipt.result = result.clone();
            if targeted && receipt.result.is_object() {
                let mut op: Operation = serde_json::from_value(receipt.result.clone())?;
                op.slim();
                receipt.result = serde_json::to_value(op)?;
            }
            receipt.seq = seq;
            state.operations.insert(receipt_id, receipt);
            state.compact();
            let (dirty, mut urgency) = if recovered {
                (crate::wal::DirtyMask::ALL, crate::wal::Urgency::Immediate)
            } else {
                let hint = hint.expect("hint calculado para ação mutadora");
                (hint.dirty(&self.state, &state), hint.urgency(&self.state, &state))
            };
            // Qualquer mudança em `rows` (incluindo `Confirm`) publica projeção `.jsonl` e pode
            // disparar `observer.delivered`: precisa estar commitada no SQLite antes de publicar.
            if self.state.rows != state.rows {
                urgency = crate::wal::Urgency::Immediate;
            }
            let next_state = Arc::new(state);
            self.fenced = true;
            self.wal.persist(&self.slot, Arc::clone(&next_state), dirty, false, urgency)?;
            if let (Some(observer), Some(id)) = (self.observer, appended) { (observer.appended)(&id); }
            if let (Some(observer), Some(update)) = (self.observer, update) {
                update.entries(&result, |id, offset| (observer.dispatch)(&next_state, &id, offset));
            }
            if let Some(observer) = self.observer && (observer.tracks)(&next_state.name) {
                for row in newly_confirmed(&self.state, &next_state) {
                    (observer.delivered)(&next_state.name, row["text"].as_str().unwrap_or(""), row["steered"] == true, row_clock(row));
                }
            }
            self.state = next_state;
            self.fenced = false;
            self.recover_before_compact=false;
            self.held = hold || binds && was_held;
            if !self.held { self.ensure_projection()?; }
        }
        Ok(result)
    }
}

fn newly_confirmed<'a>(before: &State, after: &'a State) -> impl Iterator<Item = &'a Value> {
    let was_confirmed = |id: &str| before.rows.iter().any(|row| row_id(row) == id && row["confirmed"] == true);
    after.rows.iter().filter(move |row| row["confirmed"] == true && row["papel"] != "assistant" && !was_confirmed(row_id(row)))
}

fn other_terminal_policy(state: &State) -> bool {
    matches!(state.runtime_state["other_terminal_life"]["provider"].as_str(), Some("pi" | "omp" | "kimi" | "antigravity"))
}

fn append_row(state: &mut State, row: Value) -> io::Result<Value> {
    if state.rows.iter().any(|r| row_id(r) == row_id(&row)) { return Err(invalid("entrada da fila já existe")); }
    let overflow = state.rows.len().saturating_add(1).saturating_sub(CAP);
    if other_terminal_policy(state) {
        state.rows.drain(..overflow);
    } else {
        let candidates: Vec<_> = state.rows.iter().filter(|r| (r["confirmed"] == true || r["papel"] == "assistant")
            && !state.protected(row_id(r))).take(overflow).map(|r| row_id(r).to_owned()).collect();
        if candidates.len() < overflow { return Err(invalid("fila cheia de entradas pendentes")); }
        state.rows.retain(|r| !candidates.iter().any(|id| id == row_id(r)));
    }
    state.rows.push(row.clone());
    mark_materialized(state,row_id(&row));
    Ok(row)
}

/// Entradas com escrita incerta fora do terminal. Incerta de terminal pode ser tecla já digitada: a
/// finalização dela é do ator do terminal.
fn uncertain_entries(state:&State)->BTreeSet<String> {
    state.operations.iter()
        .filter(|(key, op)| !key.starts_with(CALL_PREFIX) && op.status == Status::Unknown && !terminal_input(state, op))
        .filter_map(|(_, op)| op.entry_id.clone()).collect()
}

/// Desde quando a linha espera prova, se o `GiveUpUnproved` ainda pode desistir dela.
fn unproved_since(operations:&BTreeMap<String,Operation>,uncertain:&BTreeSet<String>,row:&Value)->Option<f64> {
    if row["confirmed"] == true || row["desistiu"] == true
        || row["papel"] == "assistant" || row["steered"] == true { return None; }
    let id = row_id(row);
    // A não marcada como entregue só entra incerta: fora da espera, nada mais a mexeria.
    if row["delivered"] != true && !uncertain.contains(id) { return None; }
    // Escrita em curso: o desfecho é do ator.
    if operations.iter().any(|(key, op)| !key.starts_with(CALL_PREFIX) && op.entry_id.as_deref() == Some(id)
        && op.status == Status::Dispatching) { return None; }
    Some(row_clock(row).unwrap_or(0.0))
}

/// O relógio da linha. O prazo é da tentativa: a reenviada não herda o relógio do primeiro despacho.
fn row_clock(row:&Value)->Option<f64> {
    ["attempt_ts","dispatched_ts","claimed_ts","ts"].iter().find_map(|key| row[*key].as_f64())
}

fn terminal_input(state:&State,op:&Operation)->bool {
    if op.entry_id.is_none() || op.payload["kind"]!="input" || !op.payload["payload"]["text"].is_string() {return false;}
    if let Some(generation)=op.payload["payload"].get("_terminal_generation") {return generation.as_u64()==Some(state.generation);}
    op.wire_attempts.keys().any(|wire|wire.starts_with(&format!("terminal:{}:",state.generation)))
        || state.operations.iter().any(|(call,receipt)|call.starts_with("call::terminal:queue:") && receipt.payload["kind"]=="prepare"
            && receipt.payload["id"]==op.id
            && (receipt.payload["payload"]==op.payload
                || receipt.payload["payload"].as_str().is_some_and(|hash|hash==fingerprint(&op.payload)))
            && receipt.payload["entry_id"].as_str()==op.entry_id.as_deref())
}

fn entry_was_materialized(state:&State,entry:&str)->bool {
    state.rows.iter().any(|row|row_id(row)==entry)
        || state.operations.values().any(|op|op.entry_id.as_deref()==Some(entry)
            && (op.entry_materialized || terminal_input(state,op) && !op.wire_attempts.is_empty()))
        || state.operations.iter().any(|(call,receipt)|call.starts_with(CALL_PREFIX) && (matches!(receipt.payload["kind"].as_str(),Some("append"|"append_local"))
            && receipt.result["id"]==entry || matches!(receipt.payload["kind"].as_str(),Some("claim"|"claim_batch"))
            && receipt.result.as_array().is_some_and(|rows|rows.iter().any(|row|row["id"]==entry))
            || receipt.payload["kind"]=="remove" && receipt.payload["entry_id"]==entry && receipt.result==true))
}

fn mark_materialized(state:&mut State,entry:&str) {
    let ids:Vec<_>=state.operations.values().filter(|op|op.entry_id.as_deref()==Some(entry) && terminal_input(state,op))
        .map(|op|op.id.clone()).collect();
    for id in ids {state.operations.get_mut(&id).unwrap().entry_materialized=true;}
}

/// A entrada ainda espera a vez no Hangar, e só ela o painel apaga, edita ou move: nada a reivindicou nem a
/// confirmou, ninguém desistiu dela, não é a resposta reservada de uma pergunta e nenhuma tentativa está em
/// voo. A tentativa terminal preparada e ainda não escrita não está em voo: o ator do terminal não intercala
/// ações da fila com o despacho. Sem terminal, a preparada é o despacho começando.
fn waiting_row(state:&State,row:&Value)->bool {
    let id=row_id(row);
    row_waits(row)
        && !state.operations.iter().any(|(key,op)|!key.starts_with(CALL_PREFIX) && op.entry_id.as_deref()==Some(id)
            && (op.payload["kind"]=="dispatch_async_answer" || matches!(op.status,Status::Dispatching|Status::Unknown)
                || op.status==Status::Prepared && !terminal_input(state,op) && !stale_terminal_intent(op)))
}

use hangar_core::queue_row::row_waits;

/// Intenção terminal de uma vida anterior que nunca começou a escrever (queda e reabertura no meio):
/// a linha continua só esperando, e a drenagem desta vida a leva com tentativa nova.
fn stale_terminal_intent(op:&Operation)->bool {
    op.payload["payload"].get("_terminal_generation").is_some() && op.wire_attempts.is_empty()
}

/// Posição da entrada esperando, ou por que ela não pode ser mexida.
fn waiting_index(state:&State,entry:&str)->Result<usize,&'static str> {
    match state.rows.iter().position(|row|row_id(row)==entry) {
        None=>Err("absent"),
        Some(index) if state.rows[index]["batch_entries"].is_array() || !waiting_row(state,&state.rows[index])=>Err("not_waiting"),
        Some(index)=>Ok(index),
    }
}

/// As que esperam, na ordem de entrega, com o mesmo corte de idade do `Claim`: linha de vida anterior que a
/// drenagem nunca levaria não segura comando nem Orientar.
pub fn waiting_ids(state:&State,min_ts:f64)->Vec<String> {
    state.rows.iter().filter(|row|current(row,min_ts) && waiting_row(state,row)).map(|row|row_id(row).to_owned()).collect()
}

/// Carrega o estado da fila gravado em `path` (SQLite WAL ou arquivo legado `.json`).
/// Retorna `Ok(None)` quando a fila não existe.
pub fn load_state(path: &Path) -> io::Result<Option<State>> {
    if let Some(state) = crate::wal::read_state_sqlite(path)? {
        return Ok(Some(state));
    }
    let bytes = match hangar_core::fs::read_replaced(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let (mut state, _) = State::load(&bytes)?;
    let _ = decode(&mut state, path, None);
    Ok(Some(state))
}

/// Informa se existe estado durável para `path` no SQLite WAL ou no arquivo legado, propagando erros
/// de leitura/corrupção do banco em vez de silenciá-los como ausente.
pub fn try_state_exists(path: &Path) -> io::Result<bool> {
    if crate::wal::exists_sqlite(path)? {
        return Ok(true);
    }
    match std::fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Informa se existe estado durável para `path` no SQLite WAL ou no arquivo legado.
pub fn state_exists(path: &Path) -> bool {
    try_state_exists(path).unwrap_or(false)
}

/// Revisão monotônica do estado em `path` (usada para pular releituras quando nada mudou).
/// `Ok(None)` indica fila ausente.
pub fn state_revision(path: &Path) -> io::Result<Option<u64>> {
    if let Some(rev) = crate::wal::revision_sqlite(path)? {
        return Ok(Some(rev));
    }
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64);
    // Bit alto evita colisão entre revisão sintética do arquivo legado e a revisão do SQLite.
    Ok(Some((1u64 << 63) | (modified.wrapping_mul(31) ^ meta.len())))
}

/// Lê apenas a geração gravada em `path` em O(1); `Ok(None)` quando ausente.
pub fn state_generation(path: &Path) -> io::Result<Option<u64>> {
    if let Some(generation) = crate::wal::generation_sqlite(path)? {
        return Ok(Some(generation));
    }
    let bytes = match hangar_core::fs::read_replaced(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid("estado da fila inválido"))?;
    let generation = value["generation"]
        .as_u64()
        .ok_or_else(|| invalid("estado da fila inválido"))?;
    Ok(Some(generation))
}

/// Informa se a fila gravada em `path` possui alguma linha não entregue (`delivered != true`).
/// Ausente é `Ok(false)`.
pub fn has_pending_rows(path: &Path) -> io::Result<bool> {
    if let Some(pending) = crate::wal::has_pending_rows_sqlite(path)? {
        return Ok(pending);
    }
    let bytes = match hangar_core::fs::read_replaced(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid("estado da fila inválido"))?;
    Ok(value["rows"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["delivered"] != true)))
}

/// Lê apenas o SQLite WAL (sem cair para JSON legado), distinguindo ausência confirmada (`Ok(None)`)
/// de falha de banco/leitura (`Err`).
pub fn load_state_sqlite(path: &Path) -> io::Result<Option<State>> {
    match crate::wal::read_state_sqlite(path)? {
        Some(loaded) => Ok(Some(normalize_state(loaded)?.0)),
        None => Ok(None),
    }
}

/// Lista todos os estados gravados em `runtime_dir` (SQLite WAL + eventuais `.json` legados).
/// Lê `.json` legados primeiro e sobrepõe o SQLite WAL para evitar corrida durante migração
/// concorrente e garantir precedência do banco sobre eventuais resíduos.
pub fn list_runtime_states(runtime_dir: &Path) -> io::Result<Vec<(String, State)>> {
    let mut by_slot: BTreeMap<String, State> = BTreeMap::new();
    match std::fs::read_dir(runtime_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let Some(slot) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                    continue;
                };
                if let Ok(bytes) = hangar_core::fs::read_replaced(&path)
                    && let Ok((mut state, _)) = State::load(&bytes)
                {
                    let _ = decode(&mut state, &path, None);
                    by_slot.insert(slot, state);
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let (sqlite_states, sqlite_slots) = crate::wal::list_states_sqlite(runtime_dir)?;
    // Qualquer slot presente no SQLite (mesmo corrompido) substitui eventual `.json` residual.
    for slot in &sqlite_slots {
        by_slot.remove(slot);
    }
    for (slot, state) in sqlite_states {
        by_slot.insert(slot, state);
    }
    Ok(by_slot.into_iter().collect())
}

/// Quantas mensagens esperam a vez na fila gravada em `path` (o corte de `waiting_ids`); ausente é zero.
pub fn waiting_in(path: &Path, created: f64) -> io::Result<usize> {
    if let Some(count) = crate::wal::waiting_in_sqlite(path, created)? {
        return Ok(count);
    }
    let bytes = match hangar_core::fs::read_replaced(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let (state, _) = State::load(&bytes)?;
    Ok(waiting_ids(&state, created).len())
}

/// Desde quando espera a mais antiga das que `waiting_ids` devolve (epoch em segundos), pelo relógio e
/// não pela ordem de entrega: o painel reordena sem mudar há quanto cada uma espera.
pub fn oldest_waiting(state:&State,min_ts:f64)->Option<f64> {
    state.rows.iter().filter(|row|current(row,min_ts) && waiting_row(state,row)).filter_map(row_clock).reduce(f64::min)
}

/// Texto que a fila aceita como mensagem: comando de barra não tem linha na fila, e controle quebraria a digitação.
/// Uma regra só, para a edição do painel, a rota e a intenção terminal recuperada.
pub fn queue_text_ok(text:&str)->bool {
    !text.trim().is_empty() && !text.trim_start().starts_with('/') && !text.chars().any(|c|c.is_control() && !matches!(c,'\n'|'\t'))
}

fn terminal_protected(state:&State,entry:&str,except:&str)->bool {
    let protected_status=|status|matches!(status,Status::Accepted|Status::Unknown|Status::Dispatching|Status::Confirmed);
    state.operations.values().any(|op|op.entry_id.as_deref()==Some(entry) && ((op.id!=except && protected_status(op.status))
        || state.operations.values().any(|phase|phase.payload["logical_id"]==op.id && protected_status(phase.status))))
}

fn terminal_finish_sequence(state:&State,id:&str,result:&Value)->Option<u64> {
    state.operations.iter().filter(|(call,receipt)|call.starts_with("call::terminal:queue:") && receipt.payload["kind"]=="finish"
        && receipt.payload["id"]==id && slim(&receipt.payload["result"])==slim(result))
        .filter_map(|(call,_)|call.rsplit(':').next()?.parse().ok()).max()
}

fn needs_terminal_recovery(state:&State)->bool {
    state.operations.iter().any(|(key,op)| {
        if !key.starts_with(CALL_PREFIX) && terminal_input(state,op)
            && (!op.entry_materialized || matches!(op.status,Status::Deferred|Status::Rejected) && !op.terminal_finalized) {return true;}
        key.starts_with("call::terminal:queue:") && matches!(op.payload["kind"].as_str(),Some("claim"|"claim_batch"))
            && op.result.as_array().is_some_and(|claimed|state.rows.iter().any(|row|claimed.iter().any(|item|row_id(item)==row_id(row))
                && row["delivered"]==true && row["confirmed"]!=true && row["desistiu"]!=true && !terminal_protected(state,row_id(row),"")))
    })
}

fn record_terminal_write_barrier(state:&mut State,id:&str) {
    let op=&state.operations[id];
    if op.status!=Status::Unknown || !terminal_input(state,op) || op.result["payload"]["native"]==true {return;}
    if state.runtime_state["terminal_write_barrier"].is_null() {
        state.runtime_state["terminal_write_barrier"]=json!({"operation_id":id,"generation":state.generation,"conversation":op.dispatch_cursor["conversation"]});
    }
}

// Sem exigir a geração atual: a trava atravessa a troca de geração da mesma conversa.
fn holds_terminal_write(op:&Operation,conversation:&Value)->bool {
    op.status==Status::Unknown && op.entry_id.is_some() && op.payload["kind"]=="input" && op.payload["payload"]["text"].is_string()
        && (op.payload["payload"].get("_terminal_generation").is_some() || op.wire_attempts.keys().any(|wire|wire.starts_with("terminal:")))
        && op.result["payload"]["native"]!=true && (conversation.is_null() || op.dispatch_cursor["conversation"]==*conversation)
}

/// Comando respondido pela própria CLI não vira linha no transcript: a resposta dela é a prova de
/// que a entrada mais antiga com aquele texto chegou.
fn confirm_local_command(state:&mut State,source:&str) {
    let source = source.trim();
    if !source.starts_with('/') || source.len() < 2 { return; }
    let Some(id) = state.rows.iter().find(|r|r["confirmed"] != true && r["papel"] != "assistant" && r["delivered"] == true
        && r["text"].as_str().map(str::trim) == Some(source)).map(|r|row_id(r).to_owned()) else { return };
    confirm_row(state,&id);
}

fn confirm_row(state:&mut State,id:&str) {
    if let Some(row) = state.rows.iter_mut().find(|r|row_id(r) == id) {
        row["confirmed"] = json!(true);
        row.as_object_mut().unwrap().remove("desistiu");
    }
    for (_,op) in state.operations.iter_mut().filter(|(key,op)|!key.starts_with(CALL_PREFIX) && op.entry_id.as_deref() == Some(id)) {
        op.status = Status::Confirmed;
    }
    batch::confirm_members(state,id);
    release_terminal_write_barrier(state);
}

fn confirmed_row_for_operation(state: &State, id: &str) -> bool {
    let logical = id
        .strip_prefix("wire:")
        .and_then(|rest| rest.rsplit_once(':'))
        .filter(|(_, seq)| !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()))
        .map_or(id, |(logical_id, _)| logical_id);
    state.rows.iter().any(|row| {
        if row["confirmed"] != true {
            return false;
        }
        let rid = row_id(row);
        !rid.is_empty()
            && (rid == id
                || rid == logical
                || logical.strip_suffix(rid).is_some_and(|prefix| prefix.ends_with(':')))
    })
}

/// Pergunta lateral (`/hangar-btw`, `/btw`): o plugin responde no painel e nada entra no transcript,
/// então só a operação ACEITA dela confirma a entrada; despacho em curso ou incerto não confirma nada.
fn confirm_side_question(state:&mut State,op_id:&str)->bool {
    let Some(entry) = state.operations.get(op_id).filter(|op|op.status == Status::Accepted).and_then(|op|op.entry_id.clone())
        else { return false };
    let side = state.rows.iter().find(|row|row_id(row) == entry).is_some_and(|row| {
        row["confirmed"] != true && row["papel"] != "assistant"
            && row["text"].as_str().and_then(|text|text.split_whitespace().next()).is_some_and(|c|c == "/hangar-btw" || c == "/btw")
    });
    if side { confirm_row(state,&entry); }
    side
}

/// Na leitura: perguntas laterais já aceitas que ficaram presas antes desta regra.
fn confirm_side_questions(state:&mut State)->bool {
    let accepted:Vec<String> = state.operations.iter().filter(|(key,op)|!key.starts_with(CALL_PREFIX) && op.status == Status::Accepted)
        .map(|(key,_)|key.clone()).collect();
    accepted.iter().fold(false,|changed,id|confirm_side_question(state,id) || changed)
}

/// Fila gravada antes de a resposta local confirmar o comando: a entrada `/x` entregue seguida
/// logo de uma resposta local que nomeia o mesmo `/x` é a mesma prova, só que já no disco.
fn confirm_answered_commands(state:&mut State)->bool {
    let answered:Vec<String> = state.rows.windows(2).filter(|pair| {
        let (entry,answer) = (&pair[0],&pair[1]);
        let gap = answer["ts"].as_f64().unwrap_or(f64::MAX) - entry["ts"].as_f64().unwrap_or(0.0);
        let Some(command) = entry["text"].as_str().and_then(|text|text.split_whitespace().next()).filter(|c|c.starts_with('/') && c.len() > 1)
            else { return false };
        // Só a resposta que começa pelo próprio comando ("/btw isn't available…"); aviso local qualquer não prova nada.
        let names = answer["text"].as_str().and_then(|text|text.trim_start().strip_prefix(command))
            .is_some_and(|rest|rest.is_empty() || rest.starts_with(char::is_whitespace));
        entry["confirmed"] != true && entry["papel"] != "assistant" && entry["delivered"] == true && entry["desistiu"] != true
            && answer["papel"] == "assistant" && (0.0..=10.0).contains(&gap) && names
    }).map(|pair|row_id(&pair[0]).to_owned()).collect();
    for id in &answered { confirm_row(state,id); }
    !answered.is_empty()
}

/// A trava só sai quando a dona deixou de ser incerta e nenhuma outra da conversa resta.
fn release_terminal_write_barrier(state:&mut State) {
    let barrier=&state.runtime_state["terminal_write_barrier"];
    if !barrier.is_object() {return;}
    if barrier["operation_id"].as_str().and_then(|id|state.operations.get(id)).is_some_and(|op|op.status==Status::Unknown) {return;}
    let conversation=barrier["conversation"].clone();
    let heir=state.operations.iter().find(|(key,op)|!key.starts_with(CALL_PREFIX) && holds_terminal_write(op,&conversation)).map(|(key,_)|key.clone());
    match heir {
        Some(id)=>state.runtime_state["terminal_write_barrier"]=json!({"operation_id":id,"generation":state.generation,"conversation":conversation}),
        None=>{state.runtime_state.as_object_mut().unwrap().remove("terminal_write_barrier");}
    }
}

fn finalize_terminal(state:&mut State,id:&str,clock:ClockSample)->io::Result<()> {
    let op=state.operations.get(id).ok_or_else(||invalid("operação terminal ausente"))?.clone();
    if !terminal_input(state,&op) || op.terminal_finalized || !matches!(op.status,Status::Deferred|Status::Rejected) {return Ok(());}
    let entry=op.entry_id.as_deref().unwrap();
    let protected=terminal_protected(state,entry,id);
    let attempts=state.rows.iter().find(|row|row_id(row)==entry).and_then(|row|row["attempts"].as_u64()).unwrap_or(0);
    // O diário antigo pode já ter gravado o contador antes da queda.
    let counted=terminal_finish_sequence(state,id,&op.result).is_some_and(|finish|state.operations.iter().any(|(call,receipt)|call.starts_with("call::terminal:queue:")
        && call.rsplit(':').next().and_then(|suffix|suffix.parse::<u64>().ok()).is_some_and(|sequence|sequence>finish)
        && receipt.payload["kind"]=="bump_attempts" && receipt.payload["entry_id"]==entry && receipt.result.as_u64()==Some(attempts)));
    let row=state.rows.iter_mut().find(|row|row_id(row)==entry).ok_or_else(||invalid("entrada terminal ausente na finalização"))?;
    if row["confirmed"]!=true && row["desistiu"]!=true && (op.status==Status::Rejected || row["delivered"]!=false) {
        if op.status==Status::Rejected {
            row["delivered"]=json!(true);row["desistiu"]=json!(true);row["desistiu_ts"]=json!(clock.epoch_s);
        }else if !protected {
            let cleanup=op.result["payload"]["cleanup"].as_str().ok_or_else(||invalid("resultado terminal sem prova de limpeza"))?;
            if !matches!(cleanup,"proved"|"not_needed") {return Err(invalid("limpeza incerta não permite reentrega"));}
            if cleanup=="proved" && !counted && attempts>=2 {
                row["delivered"]=json!(true);row["desistiu"]=json!(true);row["desistiu_ts"]=json!(clock.epoch_s);
            }else {
                if cleanup=="proved" && !counted {row["attempts"]=json!(attempts+1);}
                row["delivered"]=json!(false);row.as_object_mut().unwrap().remove("steered");
            }
        }
    }
    state.operations.get_mut(id).unwrap().terminal_finalized=true;Ok(())
}

fn recover_terminal(state:&mut State,clock:ClockSample)->io::Result<()> {
    let legacy:Vec<_>=state.operations.values().filter(|op|terminal_input(state,op)
        && op.payload["payload"].get("_terminal_generation").is_none()).map(|op|op.id.clone()).collect();
    for id in legacy {state.operations.get_mut(&id).unwrap().payload["payload"]["_terminal_generation"]=json!(state.generation);}
    release_terminal_write_barrier(state);
    let unknown:Vec<_>=state.operations.values().filter(|op|op.status==Status::Unknown).map(|op|op.id.clone()).collect();
    for id in unknown {record_terminal_write_barrier(state,&id);}
    let materialized:Vec<_>=state.operations.values().filter(|op|terminal_input(state,op)
        && entry_was_materialized(state,op.entry_id.as_deref().unwrap())).filter_map(|op|op.entry_id.clone()).collect();
    for entry in materialized {mark_materialized(state,&entry);}
    let prepared:Vec<_>=state.operations.values().filter(|op|op.status==Status::Prepared && !op.entry_materialized && op.wire_attempts.is_empty() && terminal_input(state,op)
        && !terminal_protected(state,op.entry_id.as_deref().unwrap(),&op.id)).cloned().collect();
    for op in prepared {
        let entry=op.entry_id.as_deref().unwrap();
        if state.rows.iter().any(|row|row_id(row)==entry) {continue;}
        let text=op.payload["payload"]["text"].as_str().unwrap();
        if !queue_text_ok(text) {return Err(invalid("intenção terminal inválida"));}
        let mut row=json!({"id":entry,"text":text,"ts":clock.epoch_s,"delivered":false});
        if op.payload["payload"]["pre_transcript"]==true {row["pre_transcript"]=json!(true);}
        if op.payload["payload"]["conversation"]==true {row["conversation"]=json!(true);}
        append_row(state,row)?;
    }
    let mut finished:Vec<_>=state.operations.values().filter(|op|terminal_input(state,op) && matches!(op.status,Status::Deferred|Status::Rejected))
        .map(|op|(terminal_finish_sequence(state,&op.id,&op.result).unwrap_or(0),op.id.clone())).collect();
    finished.sort_by(|left,right|right.0.cmp(&left.0));
    for (_,id) in finished {finalize_terminal(state,&id,clock)?;}
    Ok(())
}

fn apply(state: &mut State, action: Action, clock: ClockSample, call_id: &str) -> io::Result<Value> {
    let protected: BTreeSet<String> = state.rows.iter().filter(|r| state.protected(row_id(r))).map(|r| row_id(r).into()).collect();
    let result = match action {
        Action::Load => json!(state.rows),
        Action::EnsureProjection => Value::Null,
        Action::Append { text, delivered, ts, pre_transcript, entry_id } => {
            let mut row = json!({"id":entry_id.unwrap_or_else(||call_id.into()),"text":text,"ts":ts.unwrap_or(clock.epoch_s),"delivered":delivered});
            if pre_transcript { row["pre_transcript"] = json!(true); }
            append_row(state,row)?
        }
        Action::AppendConversation { text, pre_transcript, entry_id } => {
            let mut row = json!({"id":entry_id.unwrap_or_else(||call_id.into()),"text":text,"ts":clock.epoch_s,"delivered":false,"conversation":true});
            if pre_transcript { row["pre_transcript"] = json!(true); }
            append_row(state,row)?
        }
        // Aviso com id próprio que volta é o mesmo aviso com o total novo: troca o texto da linha, não empilha outra.
        Action::AppendLocal { text, entry_id: Some(id), hook_error, meta, .. } if state.rows.iter().any(|r| row_id(r) == id && r["papel"] == "assistant") => {
            let row = state.rows.iter_mut().find(|r| row_id(r) == id).expect("conferida acima");
            // Cada nota é gravada por uma tarefa própria: a regravação que chega atrasada, com total menor, não desfaz a maior.
            let count = |meta: &Value| meta["count"].as_u64().unwrap_or(1);
            if !meta.as_ref().is_some_and(|meta| count(meta) <= count(&row["notice_meta"])) {
                row["text"] = json!(text);
                if let Some(hook_error) = hook_error { row["hook_error"] = json!(hook_error); }
                if let Some(meta) = meta { row["notice_meta"] = meta; }
            }
            row.clone()
        }
        Action::AppendLocal { text, entry_id, confirms, hook_error, notice, meta } => {
            let mut row = json!({"id":entry_id.unwrap_or_else(||call_id.into()),
                "text":text,"ts":clock.epoch_s,"delivered":true,"confirmed":true,"papel":"assistant"});
            if let Some(hook_error) = hook_error { row["hook_error"] = json!(hook_error); }
            if let Some(notice) = notice { row["notice"] = json!(notice); }
            if let Some(meta) = meta { row["notice_meta"] = meta; }
            let row = append_row(state,row)?;
            if let Some(source) = confirms { confirm_local_command(state,&source); }
            row
        }
        Action::ClaimBatch { min_ts } => batch::claim(state,min_ts,clock,call_id)?,
        Action::Claim { min_ts, limit, entry_id } => {
            let mut claimed = Vec::new();
            for row in &mut state.rows {
                if protected.contains(row_id(row)) || entry_id.as_deref().is_some_and(|id| id != row_id(row)) { continue; }
                if row["delivered"] == false && current(row,min_ts) {
                    row["delivered"] = json!(true); row["claimed_ts"] = json!(clock.epoch_s);
                    claimed.push(row.clone());
                    if limit.is_some_and(|limit| claimed.len() >= limit) { break; }
                }
            }
            json!(claimed)
        }
        Action::SetDelivered { entry_id, value, steered } => {
            if !value && protected.contains(&entry_id) { return Err(invalid("entrega incerta não pode voltar para a fila")); }
            if let Some(row) = state.rows.iter_mut().find(|r| row_id(r) == entry_id && !protected.contains(&entry_id)) {
                row["delivered"] = json!(value);
                if value && steered { row["steered"] = json!(true); }
                else if !value { row.as_object_mut().unwrap().remove("steered"); }
            }
            Value::Null
        }
        Action::Requeue { entry_id } => {
            if protected.contains(&entry_id) { return Err(invalid("entrega incerta não pode voltar para a fila")); }
            let Some(row) = state.rows.iter_mut().find(|r| row_id(r) == entry_id && r["delivered"] == true && r["confirmed"] != true) else { return Ok(json!(false)) };
            row["delivered"] = json!(false);
            if let Some(fields) = row.as_object_mut() {
                // O prazo de prova recomeça no despacho novo; a orientação perdida não é mais orientação.
                for key in ["steered","consumed","desistiu","desistiu_ts","claimed_ts","dispatched_ts","attempt_ts"] { fields.remove(key); }
            }
            for op in state.operations.iter_mut().filter(|(key, op)| !key.starts_with(CALL_PREFIX) && op.entry_id.as_deref() == Some(entry_id.as_str())
                && op.status == Status::Accepted).map(|(_, op)| op) {
                op.status = Status::Deferred;
                op.result = json!({"operation_id":op.id,"disposition":"deferred","payload":{"code":"requeued"}});
            }
            json!(true)
        }
        Action::Abandon { entry_id } => {
            if let Some(row) = state.rows.iter_mut().find(|r| row_id(r) == entry_id) {
                row["delivered"] = json!(true); row["desistiu"] = json!(true); row["desistiu_ts"] = json!(clock.epoch_s);
            }
            Value::Null
        }
        // A pessoa desiste da entrega que nunca se provou: sem isto a trava de escrita espera para sempre.
        // Nada é reenviado; a linha vira "não chegou" e a fila volta a andar.
        Action::GiveUp { entry_id } => {
            let ids: Vec<String> = state.operations.iter().filter(|(key, op)| !key.starts_with(CALL_PREFIX)
                && op.entry_id.as_deref() == Some(entry_id.as_str()) && holds_terminal_write(op, &Value::Null))
                .map(|(key, _)| key.clone()).collect();
            for id in &ids {
                let op = state.operations.get_mut(id).unwrap();
                let stage = op.result["payload"]["stage"].clone();
                op.status = Status::Rejected;
                op.result = json!({"operation_id":id,"disposition":"rejected","payload":{"code":"delivery_given_up","stage":stage,"cleanup":"not_needed"}});
                op.terminal_finalized = true;
            }
            if !ids.is_empty() {
                if let Some(row) = state.rows.iter_mut().find(|r| row_id(r) == entry_id && r["confirmed"] != true) {
                    row["delivered"] = json!(true); row["desistiu"] = json!(true); row["desistiu_ts"] = json!(clock.epoch_s);
                }
            }
            // Sem incerta desta entrada, a trava pode ter ficado de uma dona que já se resolveu: solta igual.
            release_terminal_write_barrier(state);
            json!(!ids.is_empty())
        }
        // Sem terminal a escrita no stdin é a entrega e nada é redigitado: sem prova no prazo, a entrada vira
        // "não chegou" (descartável) e a incerta deixa de segurar a fila. A prova que chegar depois a resgata.
        Action::GiveUpUnproved { now, grace } => {
            let mut given = Vec::new();
            let mut next_due: Option<f64> = None;
            let uncertain = uncertain_entries(state);
            for row in &mut state.rows {
                let Some(since) = unproved_since(&state.operations, &uncertain, row) else { continue };
                if since + grace > now { next_due = Some(next_due.map_or(since + grace, |due: f64| due.min(since + grace))); continue; }
                let id = row_id(row).to_owned();
                row["delivered"] = json!(true); row["desistiu"] = json!(true); row["desistiu_ts"] = json!(now);
                given.push(id);
            }
            for op in state.operations.iter_mut().filter(|(key, op)| !key.starts_with(CALL_PREFIX) && op.status == Status::Unknown
                && op.entry_id.as_ref().is_some_and(|entry| given.contains(entry))).map(|(_, op)| op) {
                op.status = Status::Rejected;
                op.result = json!({"operation_id":op.id,"disposition":"rejected","payload":{"code":"delivery_given_up"}});
            }
            json!({"given_up":given,"next_due":next_due})
        }
        Action::BumpAttempts { entry_id } => {
            if let Some(row) = state.rows.iter_mut().find(|r| row_id(r) == entry_id && !protected.contains(&entry_id)) {
                let count = row["attempts"].as_u64().unwrap_or(0) + 1;
                row["attempts"] = json!(count); json!(count)
            } else { json!(0) }
        }
        Action::EntryDelivered { entry_id } => state.rows.iter().find(|r| row_id(r) == entry_id)
            .map(|r|json!(r["delivered"].as_bool().unwrap_or(false))).unwrap_or(Value::Null),
        // Prova direta da CLI (eco da mensagem ou resposta de comando local): vale mesmo com a escrita ainda sem
        // desfecho (o eco e o `result` podem vir antes do `Finish`) e resgata a desistida.
        Action::MarkConsumed { entry_ids } => {
            let mut count = 0;
            for row in &mut state.rows {
                if entry_ids.iter().any(|id| id == row_id(row)) && row["delivered"] == true && row["confirmed"] != true && row["consumed"] != true {
                    row["consumed"] = json!(true); count += 1;
                }
            }
            json!(count)
        }
        Action::Confirm { entry_ids } => {
            let mut count = 0;
            let mut confirmed = Vec::new();
            for row in &mut state.rows {
                if entry_ids.iter().any(|id| id == row_id(row)) && row["delivered"] == true && row["confirmed"] != true {
                    row["confirmed"] = json!(true); count += 1;
                    row.as_object_mut().unwrap().remove("desistiu");
                    confirmed.push(row_id(row).to_owned());
                }
            }
            for id in confirmed {batch::confirm_members(state,&id);}
            json!(count)
        }
        Action::Prune { min_ts } => {
            let before = state.rows.len();
            if min_ts > 0.0 { state.rows.retain(|r| protected.contains(row_id(r)) || current(r,min_ts)); }
            json!(before - state.rows.len())
        }
        Action::Remove { entry_id } => {
            let before = state.rows.len();
            state.rows.retain(|r| row_id(r) != entry_id || r["desistiu"] != true || protected.contains(&entry_id));
            json!(before != state.rows.len())
        }
        Action::Cancel { entry_id } => match waiting_index(state,&entry_id) {
            Err(outcome)=>json!(outcome),
            Ok(index)=>{
                state.rows.remove(index);
                // A intenção adiada desta entrada sai junto: o Recover não a rematerializa como linha nova.
                state.operations.retain(|key,op|key.starts_with(CALL_PREFIX) || op.entry_id.as_deref()!=Some(entry_id.as_str()));
                json!("cancelled")
            }
        },
        Action::Restamp { entry_id, new_id, pre_transcript } => match waiting_index(state,&entry_id) {
            Err(outcome)=>json!(outcome),
            Ok(index)=>{
                let row = state.rows[index].clone();
                let (text,pre_transcript) = (row["text"].as_str().unwrap_or_default().to_owned(),pre_transcript || row["pre_transcript"]==true);
                apply(state,Action::Cancel { entry_id },clock,call_id)?;
                let copy = if row["conversation"]==true { Action::AppendConversation { text,pre_transcript,entry_id:Some(new_id) } }
                    else { Action::Append { text,delivered:false,ts:None,pre_transcript,entry_id:Some(new_id) } };
                apply(state,copy,clock,call_id)?;
                json!("restamped")
            }
        },
        Action::Edit { entry_id, text } => {
            if !queue_text_ok(&text) { return Err(invalid("texto da fila inválido")); }
            match waiting_index(state,&entry_id) {
                Err(outcome)=>json!(outcome),
                Ok(index)=>{
                    // A tela mostra a linha sem o envelope da troca: a edição dela não pode apagá-lo.
                    let before=state.rows[index]["text"].as_str().unwrap_or_default();
                    let text=hangar_core::handoff::quote_notices(&text).into_owned()+&hangar_core::handoff::notices_of(before);
                    let kept=hangar_core::handoff::leading_envelopes(before);
                    let text=if !kept.is_empty() && hangar_core::handoff::leading_envelopes(&text).is_empty() { format!("{kept}{text}") } else { text };
                    state.rows[index]["text"]=json!(text);
                    for (_,op) in state.operations.iter_mut().filter(|(key,op)|!key.starts_with(CALL_PREFIX) && op.entry_id.as_deref()==Some(entry_id.as_str())) {
                        if op.payload["payload"]["text"].is_string() { op.payload["payload"]["text"]=json!(text); }
                    }
                    json!("edited")
                }
            }
        }
        Action::Reorder { entry_id, before_id } => {
            let from=match waiting_index(state,&entry_id) { Err(outcome)=>return Ok(json!(outcome)), Ok(index)=>index };
            if let Some(before)=before_id.as_deref().filter(|before|*before!=entry_id) {
                if let Err(outcome)=waiting_index(state,before) { return Ok(json!(outcome)); }
                let row=state.rows.remove(from);
                let at=state.rows.iter().position(|r|row_id(r)==before).expect("conferida acima");
                state.rows.insert(at,row);
            } else if before_id.is_none() {
                let row=state.rows.remove(from);
                state.rows.push(row);
            }
            json!("moved")
        }
        Action::Promote { entry_id } => match waiting_index(state,&entry_id) {
            Err(outcome)=>json!(outcome),
            Ok(from)=>{
                let row=state.rows.remove(from);
                let at=state.rows.iter().position(|r|waiting_row(state,r)).unwrap_or(state.rows.len()).min(from);
                state.rows.insert(at,row);
                json!("moved")
            }
        },
        Action::Clear => { state.rows.clear(); Value::Null }
        Action::Rename { name } => {
            if name.is_empty() { return Err(invalid("nome vazio na fila")); }
            state.runtime_state["_queue_previous_name"] = json!(state.name);
            state.name = name;
            Value::Null
        }
        Action::Prepare { id, payload, entry_id } => {
            if id.starts_with(CALL_PREFIX) { return Err(invalid("identificador reservado")); }
            if let Some(old) = state.operations.get(&id) {
                if old.payload != payload || old.entry_id != entry_id { return Err(invalid("intenção da operação mudou")); }
            } else {
                // Linha já confirmada pela fila: a mesma intenção chegando depois da poda não reenvia.
                let delivered = payload.get("logical_id").is_none() && entry_id.as_deref()
                    .is_some_and(|entry| state.rows.iter().any(|r| row_id(r) == entry && r["confirmed"] == true));
                let mut op = Operation::new(&id,payload,entry_id);
                if delivered {
                    op.status = Status::Accepted;
                    op.result = json!({"operation_id":id,"disposition":"accepted","payload":{"already_confirmed":true}});
                }
                state.operations.insert(id.clone(),op);
            }
            if state.operations[&id].status == Status::Deferred {
                let old = state.operations.get_mut(&id).unwrap(); old.status = Status::Prepared; old.result = Value::Null;old.terminal_finalized=false;
            }
            if let Some(entry)=state.operations[&id].entry_id.clone().filter(|entry|entry_was_materialized(state,entry)) {mark_materialized(state,&entry);}
            serde_json::to_value(&state.operations[&id])?
        }
        Action::ReserveAsyncAnswer { entry_id, text, payload } => {
            if entry_id.is_empty() || entry_id.starts_with(CALL_PREFIX) { return Err(invalid("identificador reservado")); }
            if let Some(old) = state.operations.get(&entry_id) {
                if old.payload != payload || old.entry_id.as_deref() != Some(entry_id.as_str()) { return Err(invalid("intenção da operação mudou")); }
            } else {
                append_row(state,json!({"id":entry_id,"text":text,"ts":clock.epoch_s,"delivered":false,"reserved":true}))?;
                state.operations.insert(entry_id.clone(),Operation::new(&entry_id,payload,Some(entry_id.clone())));
            }
            serde_json::to_value(&state.operations[&entry_id])?
        }
        Action::BindDispatch { id, cursor } => {
            let op = state.operations.get_mut(&id).ok_or_else(||invalid("operação não preparada"))?;
            if op.status != Status::Prepared { return Err(invalid("cursor precisa preceder o despacho")); }
            op.dispatch_cursor = cursor;
            serde_json::to_value(op)?
        }
        Action::BindDispatchIfPrepared { id, cursor } => {
            let op = state.operations.get_mut(&id).ok_or_else(||invalid("operação não preparada"))?;
            if op.status == Status::Prepared { op.dispatch_cursor = cursor; }
            serde_json::to_value(op)?
        }
        Action::BeginDispatch { id, wire_id, staged } => {
            let op = state.operations.get_mut(&id).ok_or_else(||invalid("operação não preparada"))?;
            if !matches!(op.status,Status::Prepared | Status::Dispatching) { return Err(invalid("operação não pode ser reenviada")); }
            op.wire_attempts.entry(wire_id).or_insert_with(||json!({"status":if staged {"staged"} else {"dispatching"},"result":null}));
            op.status = Status::Dispatching;
            for row in &mut state.rows { if Some(row_id(row)) == op.entry_id.as_deref() {
                row["delivered"] = json!(true);
                if row.get("dispatched_ts").is_none() { row["dispatched_ts"] = json!(clock.epoch_s); }
                // O `dispatched_ts` fica da primeira (a prova atrasada dela ainda vale); o prazo da incerta é desta tentativa.
                row["attempt_ts"] = json!(clock.epoch_s);
            } }
            serde_json::to_value(op)?
        }
        Action::MarkWriting { id, wire_id } => {
            let op = state.operations.get_mut(&id).ok_or_else(||invalid("operação não preparada"))?;
            if op.status != Status::Dispatching { return Err(invalid("escrita fora do despacho")); }
            let attempt = op.wire_attempts.get_mut(&wire_id).ok_or_else(||invalid("tentativa não registrada"))?;
            if attempt["status"] == "staged" { attempt["status"] = json!("dispatching"); }
            serde_json::to_value(op)?
        }
        Action::Finish { id, status, result } => {
            let terminal=state.operations.get(&id).is_some_and(|op|terminal_input(state,op));
            let Some(op) = state.operations.get_mut(&id) else {
                // Operação já confirmada e podada pelo compact_inner: um Finish tardio (Accepted, Unknown ou write_outcome)
                // não pode reabrir nem derrubar o ator.
                if confirmed_row_for_operation(state, &id)
                    && (matches!(status, Status::Accepted | Status::Unknown) || result.get("write_outcome").is_some())
                {
                    let mut op = Operation::new(&id, Value::Null, None);
                    op.status = Status::Confirmed;
                    op.result = result;
                    return Ok(serde_json::to_value(op)?);
                }
                return Err(invalid("operação não preparada"));
            };
            if terminal && status==Status::Deferred && matches!(op.status,Status::Accepted|Status::Unknown|Status::Confirmed|Status::Rejected) {
                return Err(invalid("resultado terminal protegido não permite reentrega"));
            }
            if matches!(op.status,Status::Accepted | Status::Confirmed | Status::Rejected)
                && op.result.get("disposition").is_some() && result.get("write_outcome").is_some() {
                return Ok(serde_json::to_value(op)?);
            }
            if matches!(op.status,Status::Accepted | Status::Confirmed | Status::Rejected) && status == Status::Unknown {
                return Ok(serde_json::to_value(op)?);
            }
            if op.status == Status::Confirmed && status == Status::Accepted {
                // Recibo incerto ou recusado de antes da prova não pode ser a resposta repetida de uma operação confirmada.
                if result.get("disposition").is_some() && op.result["disposition"] != "accepted" {
                    op.result = result;
                }
                return Ok(serde_json::to_value(op)?);
            }
            if op.status == Status::Unknown && matches!(status,Status::Prepared | Status::Dispatching | Status::Deferred) {
                return Err(invalid("resultado incerto não permite reenvio"));
            }
            let finalized=op.terminal_finalized && op.status==status;
            let consumed=terminal && status==Status::Accepted && result["payload"]["consumed"]==true;
            let entry=op.entry_id.clone();
            op.status = status; op.result = result;op.terminal_finalized=finalized;
            if consumed && let Some(row)=state.rows.iter_mut().find(|row|Some(row_id(row))==entry.as_deref()) && row["confirmed"]!=true {
                row["consumed"]=json!(true);
            }
            record_terminal_write_barrier(state,&id);
            release_terminal_write_barrier(state);
            if terminal {finalize_terminal(state,&id,clock)?;}
            confirm_side_question(state,&id);
            serde_json::to_value(&state.operations[&id])?
        }
        Action::LateRpcResolution { id, wire_id, request_id, generation, result } => {
            if generation != state.generation { return Err(invalid("resposta de outra geração")); }
            let op = state.operations.get_mut(&id).ok_or_else(||invalid("operação não preparada"))?;
            let attempt = op.wire_attempts.get_mut(&wire_id).ok_or_else(||invalid("tentativa não registrada"))?;
            let expected = op.payload.get("request_id").or_else(||op.payload.get("id"));
            if expected != Some(&serde_json::to_value(&request_id)?) { return Err(invalid("resposta não corresponde ao pedido")); }
            attempt["status"] = json!("accepted"); attempt["result"] = result.clone();
            if op.wire_attempts.values().all(|a|a["status"] == "accepted") && op.status != Status::Confirmed {
                op.status = Status::Accepted; op.result = result;
                release_terminal_write_barrier(state);
                confirm_side_question(state,&id);
            }
            serde_json::to_value(&state.operations[&id])?
        }
        Action::ConfirmOccurrence { id, proof } => {
            if state.used_occurrences.contains_key(&proof.occurrence.id) { return Ok(json!(false)); }
            // Operação pode ter sido confirmada e podada ou cancelada desde a leitura da fila: nada a fazer.
            let Some(operation) = state.operations.get(&id) else { return Ok(json!(false)); };
            if operation.status == Status::Confirmed { return Ok(json!(false)); }
            let cursor: super::receipt::DispatchCursor = serde_json::from_value(operation.dispatch_cursor.clone())
                .map_err(|_|invalid("operação sem cursor de despacho"))?;
            let Some(row) = state.rows.iter().find(|r|Some(row_id(r)) == operation.entry_id.as_deref()) else {
                return Ok(json!(false));
            };
            if row["confirmed"] == true { return Ok(json!(false)); }
            let proven = if other_terminal_policy(state) {proof.validates_other(&cursor,row,&state.rows)} else {proof.validates(&cursor,row)};
            if !proven { return Err(invalid("prova de entrega não corresponde ao despacho")); }
            let entry_id = row_id(row).to_owned();
            let row = state.rows.iter_mut().find(|row| row_id(row) == entry_id).unwrap();
            row["delivered"] = json!(true); row["confirmed"] = json!(true);
            row.as_object_mut().unwrap().remove("desistiu");
            let entry=row_id(row).to_owned();
            state.used_occurrences.insert(proof.occurrence.id.clone(),json!({"operation_id":id,"generation":state.generation,
                "conversation":proof.occurrence.conversation,"file_identity":proof.occurrence.file_identity,"offset":proof.occurrence.offset}));
            state.operations.get_mut(&id).unwrap().status = Status::Confirmed;
            batch::confirm_members(state,&entry);
            release_terminal_write_barrier(state);
            json!(true)
        }
        Action::ConfirmLegacy { entry_id, occurrence, normalized_text } => {
            // Deixou de ser legada desde a leitura (despachada, reivindicada, confirmada, sumiu): nada a fazer.
            if state.used_occurrences.contains_key(&occurrence.id) || !legacy_rows(state).iter().any(|r|row_id(r) == entry_id) {
                return Ok(json!(false));
            }
            let row = state.rows.iter().find(|r|row_id(r) == entry_id).ok_or_else(||invalid("entrada legada não existe"))?;
            let matches = if other_terminal_policy(state) {
                super::receipt::other_matching_text(row,&occurrence.text,&state.rows).as_deref() == Some(normalized_text.as_str())
            } else {
                entry_lines(row).contains(&normalized_text)
                    && hangar_transcript::history::chaves_de_commit(&occurrence.text).contains(&normalized_text)
            };
            let proven = row["ts"].as_f64().is_some_and(|sent|super::receipt::legacy_accepts(&occurrence,sent))
                && matches;
            if !proven { return Err(invalid("prova da entrada legada não corresponde")); }
            let row = state.rows.iter_mut().find(|row|row_id(row) == entry_id).unwrap();
            row["confirmed"] = json!(true);
            row.as_object_mut().unwrap().remove("desistiu");
            // Texto, não objeto: a compactação só descarta recibo de operação, e este não tem.
            state.used_occurrences.insert(occurrence.id, json!("legacy"));
            json!(true)
        }
        Action::Recover => {
            for op in state.operations.values_mut() {
                // Nenhuma tentativa chegou a escrever: nada pode ter alcançado o terminal.
                if op.status == Status::Dispatching && !op.wire_attempts.is_empty() && op.wire_attempts.values().all(|a|a["status"]=="staged") {
                    for attempt in op.wire_attempts.values_mut() { attempt["status"] = json!("not_written"); }
                    op.status = Status::Deferred; op.terminal_finalized = false;
                    op.result = json!({"operation_id":op.id,"disposition":"deferred","payload":{"code":"interrupted_before_write","queued":op.entry_id.is_some(),"cleanup":"not_needed"}});
                    continue;
                }
                if op.status == Status::Dispatching { op.status = Status::Unknown; }
                // Confirmada pelo transcript, a tentativa chegou: não há o que marcar como incerto.
                if op.status == Status::Confirmed { continue; }
                for attempt in op.wire_attempts.values_mut() {
                    if attempt["status"] == "dispatching" { attempt["status"] = json!("unknown"); }
                }
            }
            recover_terminal(state,clock)?;
            let phases:BTreeSet<_> = state.operations.values().filter(|op|matches!(op.status,Status::Accepted|Status::Unknown|Status::Dispatching|Status::Confirmed))
                .filter_map(|op|op.payload["logical_id"].as_str()).collect();
            let protected:BTreeSet<_> = state.operations.values().filter(|op|matches!(op.status,Status::Accepted|Status::Unknown|Status::Dispatching|Status::Confirmed|Status::Rejected)
                || phases.contains(op.id.as_str())).filter_map(|op|op.entry_id.as_deref()).collect();
            let claimed:BTreeSet<_> = state.operations.iter().filter(|(call,op)|op.payload["kind"]=="claim_batch" || ["call::terminal:queue:","call::claim:","call::steer-claim:"]
                    .iter().any(|prefix|call.starts_with(prefix)) && op.payload["kind"]=="claim")
                .flat_map(|(_,op)|op.result.as_array().into_iter().flatten()).filter_map(|row|row["id"].as_str()).collect();
            // Só o claim do executor (terminal ou drain sem terminal), sem despacho, prova ausência de efeito.
            for row in &mut state.rows {
                let id=row_id(row);
                if row["delivered"]==true && row["confirmed"]!=true && row["desistiu"]!=true && claimed.contains(id) && !protected.contains(id) {
                    row["delivered"]=json!(false);
                }
            }
            Value::Null
        }
        Action::SetRuntimeState { state: runtime_state } => {
            if !runtime_state.is_object() { return Err(invalid("estado privado inválido")); }
            let barrier=state.runtime_state["terminal_write_barrier"].clone();
            let life=state.runtime_state[CODEX_LIFE].clone();
            state.runtime_state = runtime_state;
            if !barrier.is_null() {state.runtime_state["terminal_write_barrier"]=barrier;}
            // A vida da adoção é da vigia, não da vista que o ator grava.
            if !life.is_null() {state.runtime_state[CODEX_LIFE]=life;}
            Value::Null
        }
        Action::BindOpeningConversation { life } => {
            let old = &state.runtime_state["other_terminal_life"];
            let conversation = life["conversation"].as_str().filter(|sid|!sid.is_empty())
                .ok_or_else(||invalid("primeira conversa ausente"))?;
            if old["conversation"] != "" || ["pane","created","provider","agent_pid","birth"].iter().any(|key|old[*key]!=life[*key]) {
                return Err(invalid("a primeira conversa pertence a outra vida"));
            }
            for op in state.operations.values_mut().filter(|op|op.payload["kind"]=="input"
                && op.dispatch_cursor["conversation"]=="" && op.dispatch_cursor["file_identity"].is_null()
                && op.dispatch_cursor["offset"]==0 && op.dispatch_cursor["absent_since"].is_number()) {
                op.dispatch_cursor["conversation"] = json!(conversation);
                op.payload["payload"]["conversation"] = json!(conversation);
            }
            if state.runtime_state["terminal_write_barrier"]["conversation"]=="" {
                state.runtime_state["terminal_write_barrier"]["conversation"] = json!(conversation);
            }
            Value::Null
        }
        Action::AdvanceLifecycle { generation, state:next } => {
            let advanced=generation!=state.generation;
            if advanced && state.generation.checked_add(1)!=Some(generation) || !next.is_object() {return Err(invalid("avanço de vida inválido"));}
            let mut patch=next.as_object().unwrap().clone();
            if let Some(reset)=patch.remove("conversation_reset") {
                let previous=reset["previous"].as_str().filter(|sid|!sid.is_empty()).ok_or_else(||invalid("conversa anterior inválida"))?;
                let next=reset["next"].as_str().filter(|sid|!sid.is_empty()).ok_or_else(||invalid("conversa nova inválida"))?;
                if !advanced || previous==next || reset.as_object().is_none_or(|o|o.len()!=2)
                    || state.runtime_state["view"]["conversation"]!=previous || patch.get("metadata").and_then(|metadata|metadata["session_id"].as_str())!=Some(next) {return Err(invalid("troca de conversa inválida"));}
                state.rows.clear();
            }
            let barrier=state.runtime_state["terminal_write_barrier"].clone();
            if patch.get("terminal_write_barrier").is_some_and(|b|b!=&barrier) {return Err(invalid("avanço removeria uma entrega incerta"));}
            if let Some(name)=patch.remove("name") {
                let name=name.as_str().filter(|n|!n.is_empty()).ok_or_else(||invalid("nome vazio na fila"))?;
                if state.name!=name {state.runtime_state["_queue_previous_name"]=json!(state.name);state.name=name.into();}
            }
            let runtime=state.runtime_state.as_object_mut().ok_or_else(||invalid("estado privado inválido"))?;
            if advanced {
                for key in ["view","channels","preview","thinking","tool","alive","working","deliverable","error","terminal_lifecycle"] {runtime.remove(key);}
            }
            runtime.extend(patch);
            if !barrier.is_null() {state.runtime_state["terminal_write_barrier"]=barrier;}
            state.generation=generation;
            json!({"generation":generation})
        }
        Action::ReplaceRows { rows } => {
            if state.rows.iter().any(|r| protected.contains(row_id(r)) && !rows.contains(r)) {
                return Err(invalid("substituição removeria uma entrada incerta"));
            }
            state.rows = rows;
            Value::Null
        }
        Action::Reconcile { committed, min_ts, now, grace, max_attempts, confirm_only, na_fila_tui } => {
            reconcile(state,&protected,committed,min_ts,now,grace,max_attempts,confirm_only,na_fila_tui)
        }
    };
    Ok(result)
}

/// Entregue antes de o Rust assumir a sessão: nenhuma operação a liga a um cursor de despacho.
/// A reivindicada pelo próprio drain ainda não foi escrita. Nos agentes nativos, um eco tardio
/// também pode resgatar a desistida; Claude/Codex conservam a exclusão anterior.
/// A mais recente vem primeiro, para a perdida mais antiga não levar a linha da que chegou.
pub fn legacy_rows(state: &State) -> Vec<Value> {
    let rescue_abandoned = other_terminal_policy(state);
    let dispatched: BTreeSet<&str> = state.operations.values().filter_map(|op|op.entry_id.as_deref()).collect();
    let claimed: BTreeSet<&str> = state.operations.iter().filter(|(key,op)|key.starts_with(CALL_PREFIX) && matches!(op.payload["kind"].as_str(),Some("claim"|"claim_batch")))
        .flat_map(|(_,op)|op.result.as_array().into_iter().flatten()).filter_map(|row|row["id"].as_str()).collect();
    let mut rows: Vec<Value> = state.rows.iter().filter(|r|r["delivered"] == true && r["confirmed"] != true && (r["desistiu"] != true || rescue_abandoned)
        && r["papel"] != "assistant" && !r["batch_entries"].is_array() && !dispatched.contains(row_id(r)) && !claimed.contains(row_id(r))).cloned().collect();
    rows.sort_by(|a,b|b["ts"].as_f64().unwrap_or(0.0).total_cmp(&a["ts"].as_f64().unwrap_or(0.0)));
    rows
}

pub(crate) fn entry_lines(row: &Value) -> BTreeSet<String> {
    let raw = row["text"].as_str().unwrap_or("").trim();
    // O transcript do Codex e do Antigravity chega aqui já sem os avisos guardados, e o do Claude com eles.
    let shown = hangar_core::handoff::strip_notices(raw);
    let shown = shown.trim();
    let stripped = hangar_transcript::history::strip_attach(shown);
    let mut lines: BTreeSet<_> = if row["batch_entries"].is_array() && row["batch_image_receipt"].is_string() {
        // Lote do terminal (nunca guarda `batch_prompt`): a TUI pode deixar o path como texto, sem anexar a imagem,
        // e aí só o texto inteiro aparece. Sem terminal, a imagem enviada pelo próprio servidor tem de constar.
        let text = [raw,shown].into_iter().filter(|text|!row["batch_prompt"].is_object() && !text.is_empty()).map(str::to_owned);
        ["batch_image_receipt","batch_image_source_receipt"].into_iter()
            .filter_map(|key|row[key].as_str().map(str::to_owned)).chain(text).collect()
    } else if row["batch_entries"].is_array() {
        // Só o pedido completo confirma o lote, mesmo se uma parte isolada já apareceu antes.
        [raw,shown].into_iter().filter(|text|!text.is_empty()).map(str::to_owned).collect()
    } else {
        // As linhas do bloco são iguais em toda mensagem que leva avisos: nenhuma delas prova a entrega.
        [shown,stripped.trim()].into_iter().flat_map(|text|std::iter::once(text).chain(text.split('\n')))
            .chain(std::iter::once(raw)).map(str::trim).filter(|text|!text.is_empty()).map(str::to_owned).collect()
    };
    let shrunk: Vec<_> = lines.iter().map(|text| {
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' { out.push(c); continue; }
            let mut count: usize = 1;
            while chars.peek() == Some(&'\\') { chars.next(); count += 1; }
            out.extend(std::iter::repeat_n('\\',count.div_ceil(2)));
        }
        out
    }).collect();
    lines.extend(shrunk);
    lines
}

#[allow(clippy::too_many_arguments)]
fn reconcile(state: &mut State, protected: &BTreeSet<String>, committed: Vec<String>, min_ts: f64,
    now: f64, grace: f64, max_attempts: u64, confirm_only: bool, pending: Vec<String>) -> Value {
    let mut available: BTreeSet<String> = committed.into_iter().collect();
    let rows_before = state.rows.clone();
    let mut reserved = BTreeSet::new();
    let mut owners: BTreeMap<String,String> = BTreeMap::new();
    for row in &state.rows {
        if row["delivered"] != true || row["confirmed"] == true || protected.contains(row_id(row)) { continue; }
        let lines = entry_lines(row);
        reserved.extend(lines.intersection(&available).cloned());
        for line in lines.iter().filter(|l|l.chars().count() >= 8) {
            for echo in available.iter().filter(|e|e.starts_with(line.as_str())) {
                if owners.get(echo).is_none_or(|old|old.chars().count() < line.chars().count()) { owners.insert(echo.clone(),line.clone()); }
            }
        }
    }
    let mut requeued = Vec::new();
    let mut removed = BTreeSet::new();
    for row in &mut state.rows {
        if row["delivered"] != true || row["confirmed"] == true || protected.contains(row_id(row)) { continue; }
        if row["desistiu"] == true {
            if !current(row,min_ts) { continue; }
            let cutoff = row["desistiu_ts"].as_f64().unwrap_or(row["ts"].as_f64().unwrap_or(0.0)+60.0);
            if rows_before.iter().any(|other|row_id(other) != row_id(row) && other["text"] == row["text"] && other["ts"].as_f64().unwrap_or(0.0) > cutoff) {
                removed.insert(row_id(row).to_owned()); continue;
            }
        } else {
            if !current(row,min_ts) { row["confirmed"] = json!(true); continue; }
            if now - row["ts"].as_f64().unwrap_or(0.0) < grace { continue; }
        }
        let lines = entry_lines(row);
        if lines.iter().any(|l|pending.contains(l)) { continue; }
        let mut consumed = BTreeSet::new();
        for line in lines {
            if available.contains(&line) { consumed.insert(line); }
            else if line.chars().count() >= 8 {
                if let Some(echo) = available.iter().filter(|e|e.starts_with(&line) && !reserved.contains(*e)
                    && owners.get(*e) == Some(&line)).min_by_key(|e|e.chars().count()) { consumed.insert(echo.clone()); }
            }
        }
        if !consumed.is_empty() || (row["desistiu"] != true && row["text"].as_str().unwrap_or("").trim().is_empty()) {
            for echo in consumed { available.remove(&echo); }
            row["confirmed"] = json!(true); row.as_object_mut().unwrap().remove("desistiu");
        } else if row["desistiu"] == true || confirm_only || row["steered"] == true { continue; }
        else if row["attempts"].as_u64().unwrap_or(0) >= max_attempts {
            row["desistiu"] = json!(true); row["desistiu_ts"] = json!(now);
        } else {
            row["delivered"] = json!(false);
            row["attempts"] = json!(row["attempts"].as_u64().unwrap_or(0)+1);
            requeued.push(row.clone());
        }
    }
    state.rows.retain(|r|!removed.contains(row_id(r)));
    json!(requeued)
}

use hangar_core::fs::{atomic_write, read_replaced};

pub type BatchValidator = Box<dyn FnOnce(&mut Value)->io::Result<()> + Send>;
enum QueueMessage {
    Exec { generation:u64, call_id:String, clock:ClockSample, action:Action, hold:bool, validate:Option<BatchValidator>, reply:oneshot::Sender<io::Result<Value>> },
    ExecBatch { generation:u64, clock:ClockSample, actions:Vec<(String, Action)>, hold:bool, reply:oneshot::Sender<io::Result<Vec<Value>>> },
    Flush(oneshot::Sender<io::Result<()>>),
    Stop(oneshot::Sender<io::Result<()>>),
    Snapshot(oneshot::Sender<io::Result<Arc<State>>>),
}

pub struct QueueActor {
    sender: mpsc::Sender<QueueMessage>,
    task: tokio::task::JoinHandle<()>,
    initial: State,
    lease: Arc<Lease>,
}

impl QueueActor {
    pub fn start(store: Store, lease: Arc<Lease>) -> Self {
        let initial = store.state().clone();
        let actor_lease = lease.clone();
        let (sender,mut receiver) = mpsc::channel(32);
        let task = tokio::spawn(async move {
            let mut store = Some(store);
            while let Some(message) = receiver.recv().await {
                let Some(mut current) = store.take() else { break; };
                match message {
                    QueueMessage::Stop(reply) => {
                        let result = match tokio::task::spawn_blocking(move || current.flush()).await {
                            Ok(result) => result,
                            Err(_) => Err(invalid("persistência da fila interrompida")),
                        };
                        let _ = reply.send(result);
                        break;
                    }
                    QueueMessage::Flush(reply) => {
                        let job = tokio::task::spawn_blocking(move || { let result = current.flush(); (current,result) }).await;
                        match job {
                            Ok((next,result)) => { store = Some(next); let _ = reply.send(result); }
                            Err(_) => { let _ = reply.send(Err(invalid("persistência da fila interrompida"))); break; }
                        }
                    }
                    QueueMessage::Snapshot(reply) => {
                        if current.needs_unfence() {
                            let job = tokio::task::spawn_blocking(move || { let result = current.unfence(); (current,result) }).await;
                            match job {
                                Ok((next,result)) => {
                                    let snap = next.state.clone();
                                    store = Some(next);
                                    if let Err(error) = result { let _ = reply.send(Err(error)); continue; }
                                    let _ = reply.send(Ok(snap));
                                    continue;
                                }
                                Err(_) => { let _ = reply.send(Err(invalid("persistência da fila interrompida"))); break; }
                            }
                        }
                        let snap = current.state.clone();
                        store = Some(current);
                        let _ = reply.send(Ok(snap));
                    }
                    QueueMessage::Exec { generation,call_id,clock,action,hold,validate,reply } => {
                        let lease = lease.clone();
                        let job = tokio::task::spawn_blocking(move || {
                            let _lease = lease;
                            let result = current.exec_validated(generation,&call_id,clock,action,hold,validate);
                            (current,result)
                        }).await;
                        match job {
                            Ok((next,result)) => { store = Some(next); let _ = reply.send(result); }
                            Err(_) => { let _ = reply.send(Err(invalid("persistência da fila interrompida"))); break; }
                        }
                    }
                    QueueMessage::ExecBatch { generation,clock,actions,hold,reply } => {
                        let lease = lease.clone();
                        let job = tokio::task::spawn_blocking(move || {
                            let _lease = lease;
                            let result = current.exec_batch_held(generation,clock,actions,hold);
                            (current,result)
                        }).await;
                        match job {
                            Ok((next,result)) => { store = Some(next); let _ = reply.send(result); }
                            Err(_) => { let _ = reply.send(Err(invalid("persistência da fila interrompida"))); break; }
                        }
                    }
                }
            }
            if let Some(remaining) = store {
                let _ = tokio::task::spawn_blocking(move || remaining.flush()).await;
            }
        });
        Self { sender,task,initial,lease:actor_lease }
    }

    pub fn initial_state(&self) -> &State { &self.initial }
    pub fn lease(&self) -> Arc<Lease> { self.lease.clone() }

    pub async fn exec(&self, generation:u64, call_id:&str, clock:ClockSample, action:Action) -> io::Result<Value> {
        self.exec_held(generation,call_id,clock,action,false).await
    }

    pub async fn exec_held(&self, generation:u64, call_id:&str, clock:ClockSample, action:Action, hold:bool) -> io::Result<Value> {
        self.exec_validated(generation,call_id,clock,action,hold,None).await
    }

    pub async fn exec_validated(&self,generation:u64,call_id:&str,clock:ClockSample,action:Action,hold:bool,validate:Option<BatchValidator>) -> io::Result<Value> {
        let (reply,response) = oneshot::channel();
        self.sender.send(QueueMessage::Exec { generation,call_id:call_id.into(),clock,action,hold,validate,reply }).await
            .map_err(|_|invalid("fila encerrada"))?;
        response.await.map_err(|_|invalid("fila encerrada sem recibo"))?
    }

    pub async fn exec_batch(&self,generation:u64,clock:ClockSample,actions:Vec<(String, Action)>) -> io::Result<Vec<Value>> {
        self.exec_batch_held(generation,clock,actions,false).await
    }

    pub async fn exec_batch_held(&self,generation:u64,clock:ClockSample,actions:Vec<(String, Action)>,hold:bool) -> io::Result<Vec<Value>> {
        let (reply,response) = oneshot::channel();
        self.sender.send(QueueMessage::ExecBatch { generation,clock,actions,hold,reply }).await
            .map_err(|_|invalid("fila encerrada"))?;
        response.await.map_err(|_|invalid("fila encerrada sem recibo"))?
    }

    pub async fn flush(&self) -> io::Result<()> {
        let (reply,response) = oneshot::channel();
        self.sender.send(QueueMessage::Flush(reply)).await.map_err(|_|invalid("fila encerrada"))?;
        response.await.map_err(|_|invalid("fila encerrada sem confirmação"))?
    }

    pub async fn snapshot(&self) -> io::Result<Arc<State>> {
        let (reply,response) = oneshot::channel();
        self.sender.send(QueueMessage::Snapshot(reply)).await.map_err(|_|invalid("fila encerrada"))?;
        response.await.map_err(|_|invalid("fila encerrada sem estado"))?
    }

    pub async fn shutdown(self) -> io::Result<()> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send(QueueMessage::Stop(reply))
            .await
            .map_err(|_| invalid("fila já encerrada"))?;
        let flush_result = response
            .await
            .map_err(|_| invalid("fila encerrada sem confirmação"));
        self.task
            .await
            .map_err(|_| invalid("persistência da fila interrompida"))?;
        flush_result?
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;

    #[test]
    fn only_rows_confirmed_by_this_action_reach_the_agent() {
        let rows = |confirmed: [bool; 3]| vec![json!({"id":"a","text":"oi","confirmed":confirmed[0]}),
            json!({"id":"b","text":"[de: mae] vai","confirmed":confirmed[1]}), json!({"id":"c","papel":"assistant","confirmed":confirmed[2]})];
        let before = State::new("key", 1, "s", rows([true, false, false]));
        let after = State::new("key", 1, "s", rows([true, true, true]));
        let ids: Vec<&str> = newly_confirmed(&before, &after).map(row_id).collect();
        assert_eq!(ids, ["b"], "a já estava confirmada; c é resposta do agente");
    }
}

#[cfg(test)]
mod headless_delivery_tests {
    use super::*;
    fn store(dir:&tempfile::TempDir) -> Store {
        Store::open(&dir.path().join("state.json"),dir.path(),State::new("key",1,"session",vec![])).unwrap()
    }
    fn clock(epoch_s:f64) -> ClockSample { ClockSample { monotonic_s:0.0,epoch_s } }
    fn append(store:&mut Store,id:&str,ts:f64) {
        store.exec(1,&format!("append:{id}"),clock(ts),Action::Append { text:id.into(),delivered:false,ts:Some(ts),pre_transcript:false,entry_id:Some(id.into()) }).unwrap();
    }
    fn row(store:&Store,id:&str) -> Value { store.state().rows.iter().find(|r|r["id"] == id).unwrap().clone() }

    /// A mesma chamada repetida (retomada do ator) não duplica a linha nem perde a marca; a orientação a mantém.
    #[test]
    fn conversation_append_is_idempotent_and_keeps_its_mark() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let action = || Action::AppendConversation { text:"olha".into(),pre_transcript:false,entry_id:Some("c".into()) };
        let first = store.exec(1,"append:c",clock(10.0),action()).unwrap();
        assert_eq!(store.exec(1,"append:c",clock(11.0),action()).unwrap(),first);
        assert_eq!(store.state().rows.iter().filter(|r|r["id"] == "c").count(),1);
        assert_eq!((row(&store,"c")["conversation"].clone(),row(&store,"c")["delivered"].clone()),(json!(true),json!(false)));
        store.exec(1,"claim",clock(12.0),Action::Claim { min_ts:0.0,limit:None,entry_id:Some("c".into()) }).unwrap();
        store.exec(1,"steered",clock(12.0),Action::SetDelivered { entry_id:"c".into(),value:true,steered:true }).unwrap();
        assert_eq!((row(&store,"c")["conversation"].clone(),row(&store,"c")["steered"].clone()),(json!(true),json!(true)));
    }

    /// A nota de hook tem id fixo: voltar com o total troca o texto da linha; id que a fila não tem (linha
    /// cortada pelo teto) nasce como linha nova, uma só.
    #[test]
    fn hook_note_with_known_id_rewrites_and_with_lost_id_appends() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let note = |text:&str,detail:&str| Action::AppendLocal { text:text.into(),entry_id:Some("hookfail:1:0".into()),confirms:None,
            hook_error:Some(detail.into()),notice:Some("hook_failed".into()),meta:None };
        store.exec(1,"local:a",clock(10.0),note("Hook falhou — Stop: x","Stop: x")).unwrap();
        store.exec(1,"local:b",clock(20.0),note("Hook falhou — Stop: x (falhou 2 vezes)","Stop: x (falhou 2 vezes)")).unwrap();
        assert_eq!(store.state().rows.len(),1,"a mesma linha, não outra");
        let rewritten = row(&store,"hookfail:1:0");
        assert_eq!(rewritten["hook_error"],"Stop: x (falhou 2 vezes)");
        assert_eq!(rewritten["text"],"Hook falhou — Stop: x (falhou 2 vezes)");
        assert_eq!(rewritten["ts"],10.0,"a nota fica onde nasceu");
        assert_eq!(rewritten["notice"],"hook_failed");
        // Mensagem da pessoa com o mesmo id não é aviso: a regravação não a toca.
        append(&mut store,"hookfail:9:9",30.0);
        let clash = Action::AppendLocal { text:"y".into(),entry_id:Some("hookfail:9:9".into()),confirms:None,hook_error:None,notice:None,meta:None };
        assert!(store.exec(1,"local:c",clock(40.0),clash).is_err(),"id de entrada da pessoa não vira nota");
        assert_eq!(row(&store,"hookfail:9:9")["text"],"hookfail:9:9");
    }

    /// Duas regravações da mesma nota podem chegar fora de ordem: a de total menor não desfaz a maior.
    #[test]
    fn hook_note_rewrite_with_a_smaller_count_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let note = |count:u64| Action::AppendLocal { text:format!("Hook falhou — Stop: x (falhou {count} vezes)"),entry_id:Some("hookfail:1:0".into()),
            confirms:None,hook_error:Some(format!("Stop: x (falhou {count} vezes)")),notice:Some("hook_failed".into()),
            meta:Some(json!({"key":"hook:Stop","subject":"Stop","count":count})) };
        store.exec(1,"local:a",clock(10.0),note(5)).unwrap();
        store.exec(1,"local:b",clock(11.0),note(3)).unwrap();
        assert_eq!(row(&store,"hookfail:1:0")["notice_meta"]["count"],5);
        assert_eq!(row(&store,"hookfail:1:0")["hook_error"],"Stop: x (falhou 5 vezes)");
        store.exec(1,"local:c",clock(12.0),note(6)).unwrap();
        assert_eq!(row(&store,"hookfail:1:0")["notice_meta"],json!({"key":"hook:Stop","subject":"Stop","count":6}));
        assert_eq!(row(&store,"hookfail:1:0")["text"],"Hook falhou — Stop: x (falhou 6 vezes)");
    }

    /// A leitura da fila não copia o estado: duas leituras sem escrita entre elas são o mesmo; a escrita troca.
    #[tokio::test]
    async fn a_snapshot_shares_the_state_until_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let queue = QueueActor::start(store(&dir),acquire_lease(&dir.path().join("lease")).unwrap());
        let (a,b) = (queue.snapshot().await.unwrap(),queue.snapshot().await.unwrap());
        assert!(std::sync::Arc::ptr_eq(&a,&b),"sem escrita, o mesmo estado");
        queue.exec(1,"append:x",clock(1.0),Action::Append { text:"x".into(),delivered:false,ts:Some(1.0),pre_transcript:false,entry_id:Some("x".into()) }).await.unwrap();
        let c = queue.snapshot().await.unwrap();
        assert!(!std::sync::Arc::ptr_eq(&a,&c) && c.rows.len() == a.rows.len() + 1,"a escrita troca, e a leitura velha fica como era");
        queue.shutdown().await.unwrap();
    }

    #[test]
    fn headless_claim_that_never_dispatched_goes_back_to_the_queue_on_recovery() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a",10.0);
        store.exec(1,"claim:x",clock(11.0),Action::Claim { min_ts:0.0,limit:Some(1),entry_id:None }).unwrap();
        store.exec(1,"stop-recover:x",clock(12.0),Action::Recover).unwrap();
        assert_eq!(row(&store,"a")["delivered"],false,"reivindicada e nunca despachada ficou como entregue");
    }


    #[test]
    fn lost_steer_requeue_puts_a_delivered_entry_back_in_line() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"steer",10.0);
        store.exec(1,"claim",clock(11.0),Action::Claim { min_ts:0.0,limit:None,entry_id:Some("steer".into()) }).unwrap();
        store.exec(1,"prepare",clock(11.0),Action::Prepare { id:"steer".into(),payload:json!({"kind":"steer"}),entry_id:Some("steer".into()) }).unwrap();
        store.exec(1,"begin",clock(11.0),Action::BeginDispatch { id:"steer".into(),wire_id:"w-steer".into(),staged:false }).unwrap();
        store.exec(1,"finish",clock(11.5),Action::Finish { id:"steer".into(),status:Status::Accepted,result:json!({}) }).unwrap();
        store.exec(1,"steered",clock(11.5),Action::SetDelivered { entry_id:"steer".into(),value:true,steered:true }).unwrap();
        store.exec(1,"consumed",clock(11.5),Action::MarkConsumed { entry_ids:vec!["steer".into()] }).unwrap();

        store.exec(1,"requeue",clock(200.0),Action::Requeue { entry_id:"steer".into() }).unwrap();
        let waiting=row(&store,"steer");
        assert_eq!(waiting["delivered"],false,"a entrada volta a esperar a vez");
        assert!(waiting["steered"].is_null() && waiting["consumed"].is_null());
        let claimed=store.exec(1,"claim-again",clock(201.0),Action::Claim { min_ts:0.0,limit:None,entry_id:None }).unwrap();
        assert_eq!(claimed[0]["id"],"steer","a drenagem leva a mesma entrada de novo");
        let op=store.exec(1,"prepare-again",clock(201.0),Action::Prepare { id:"steer".into(),payload:json!({"kind":"steer"}),entry_id:Some("steer".into()) }).unwrap();
        assert_eq!(op["status"],"prepared","a operação aceita antes sai de novo como tentativa nova");
    }

    #[test]
    fn steered_entry_never_gives_up() {
        // Decisão do usuário (paridade com o Python): orientação sem prova não vira "não chegou".
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"steer",10.0);
        store.exec(1,"steered",clock(11.0),Action::SetDelivered { entry_id:"steer".into(),value:true,steered:true }).unwrap();
        let outcome=store.exec(1,"give-up",clock(500.0),Action::GiveUpUnproved { now:500.0,grace:60.0 }).unwrap();
        assert_eq!(outcome["given_up"],json!([]));
        assert!(row(&store,"steer")["desistiu"].is_null());
    }

    #[test]
    fn prompt_hooks_started_mark_only_a_delivered_unconfirmed_row_as_consumed() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"sent",10.0); append(&mut store,"waiting",10.5);
        store.exec(1,"prepare",clock(11.0),Action::Prepare { id:"sent".into(),payload:json!({"kind":"input"}),entry_id:Some("sent".into()) }).unwrap();
        store.exec(1,"begin",clock(11.0),Action::BeginDispatch { id:"sent".into(),wire_id:"w".into(),staged:false }).unwrap();
        assert_eq!(store.exec(1,"started",clock(11.2),Action::MarkConsumed { entry_ids:vec!["sent".into(),"waiting".into()] }).unwrap(),json!(1));
        assert_eq!(row(&store,"sent")["consumed"],true);
        assert!(row(&store,"waiting")["consumed"].is_null(),"na fila do Hangar não começou hook nenhum");
        store.exec(1,"confirm",clock(12.0),Action::Confirm { entry_ids:vec!["sent".into()] }).unwrap();
        assert_eq!(store.exec(1,"again",clock(12.1),Action::MarkConsumed { entry_ids:vec!["sent".into()] }).unwrap(),json!(0));
    }

    #[test]
    fn local_command_answered_before_the_write_finished_is_confirmed() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"/cost",10.0);
        store.exec(1,"prepare",clock(11.0),Action::Prepare { id:"/cost".into(),payload:json!({"kind":"input"}),entry_id:Some("/cost".into()) }).unwrap();
        store.exec(1,"begin",clock(11.0),Action::BeginDispatch { id:"/cost".into(),wire_id:"w".into(),staged:false }).unwrap();
        // O `result` local chegou antes do `Finish` da escrita.
        assert_eq!(store.exec(1,"local-confirm",clock(12.0),Action::Confirm { entry_ids:vec!["/cost".into()] }).unwrap(),json!(1));
        assert_eq!(row(&store,"/cost")["confirmed"],true);
    }

    #[test]
    fn message_source_timeout_releases_only_expired_dispatches_after_commit() {
        thread_local! { static NOTIFIED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) }; }
        for batch in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = store(&dir);
            for (id, ts) in [("first", 10.), ("second", 20.), ("recent", 90.)] {
                store.exec(1, id, clock(ts), Action::Append {
                    text: id.into(), delivered: true, ts: Some(ts), pre_transcript: false, entry_id: Some(id.into()),
                }).unwrap();
            }
            let mut store = store.with_delivery_observer(DeliveryObserver {
                tracks: |_| true,
                appended: |_| panic!("desistência não é entrada"),
                delivered: |_, _, _, _| panic!("desistência não é entrega"),
                dispatch: |state, id, offset| {
                    assert_eq!(offset, None);
                    assert!(state.rows.iter().any(|r| r["id"] == id && r["desistiu"] == true && r["confirmed"] != true));
                    NOTIFIED.with_borrow_mut(|ids| ids.push(id.to_owned()));
                },
            });
            let timeout = || Action::GiveUpUnproved { now: 100., grace: 60. };
            if batch {
                let aborted = vec![("expire".into(), timeout()), (String::new(), Action::Load)];
                assert!(store.exec_batch(1, clock(100.), aborted).is_err());
                NOTIFIED.with_borrow(|ids| assert!(ids.is_empty()));
            }
            for _ in 0..2 {
                let result = if batch {
                    store.exec_batch(1, clock(100.), vec![("expire".into(), timeout())]).unwrap().remove(0)
                } else {
                    store.exec(1, "expire", clock(100.), timeout()).unwrap()
                };
                assert_eq!(result["given_up"], json!(["first", "second"]));
            }
            assert_eq!(NOTIFIED.take(), ["first", "second"], "batch={batch}");
        }
    }

    #[test]
    fn give_up_counts_from_the_dispatch_and_frees_the_uncertain_entry() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        // Esperou na fila muito tempo e foi despachada agora: o prazo conta do despacho.
        append(&mut store,"late",10.0);
        append(&mut store,"lost",10.0);
        append(&mut store,"writing",10.0);
        for id in ["late","lost","writing"] {
            store.exec(1,&format!("prepare:{id}"),clock(100.0),Action::Prepare { id:id.into(),payload:json!({"kind":"input"}),entry_id:Some(id.into()) }).unwrap();
        }
        store.exec(1,"begin:lost",clock(100.0),Action::BeginDispatch { id:"lost".into(),wire_id:"w-lost".into(),staged:false }).unwrap();
        store.exec(1,"finish:lost",clock(100.0),Action::Finish { id:"lost".into(),status:Status::Unknown,result:json!({}) }).unwrap();
        store.exec(1,"begin:writing",clock(100.0),Action::BeginDispatch { id:"writing".into(),wire_id:"w-writing".into(),staged:false }).unwrap();
        store.exec(1,"begin:late",clock(150.0),Action::BeginDispatch { id:"late".into(),wire_id:"w-late".into(),staged:false }).unwrap();
        store.exec(1,"finish:late",clock(150.0),Action::Finish { id:"late".into(),status:Status::Accepted,result:json!({}) }).unwrap();
        let outcome=store.exec(1,"give-up",clock(170.0),Action::GiveUpUnproved { now:170.0,grace:60.0 }).unwrap();
        assert_eq!(outcome,json!({"given_up":["lost"],"next_due":210.0}));
        assert_eq!(row(&store,"lost")["desistiu"],true);
        assert!(row(&store,"late")["desistiu"].is_null() && row(&store,"writing")["desistiu"].is_null());
        assert_eq!(store.state().operations["lost"].status,Status::Rejected,"a incerta desistida não segura mais o descarte");
        assert_eq!(store.exec(1,"remove",clock(171.0),Action::Remove { entry_id:"lost".into() }).unwrap(),json!(true));
    }

    #[test]
    fn give_up_counts_from_the_last_attempt_of_a_resent_entry() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"again",10.0);
        store.exec(1,"prepare:1",clock(100.0),Action::Prepare { id:"try1".into(),payload:json!({"kind":"input"}),entry_id:Some("again".into()) }).unwrap();
        store.exec(1,"begin:1",clock(100.0),Action::BeginDispatch { id:"try1".into(),wire_id:"w1".into(),staged:false }).unwrap();
        store.exec(1,"finish:1",clock(100.0),Action::Finish { id:"try1".into(),status:Status::Deferred,result:json!({}) }).unwrap();
        store.exec(1,"prepare:2",clock(200.0),Action::Prepare { id:"try2".into(),payload:json!({"kind":"input"}),entry_id:Some("again".into()) }).unwrap();
        store.exec(1,"begin:2",clock(200.0),Action::BeginDispatch { id:"try2".into(),wire_id:"w2".into(),staged:false }).unwrap();
        store.exec(1,"finish:2",clock(200.0),Action::Finish { id:"try2".into(),status:Status::Accepted,result:json!({}) }).unwrap();
        // Aceita agora sem prova: o prazo é desta tentativa, não da primeira.
        let outcome=store.exec(1,"give-up",clock(220.0),Action::GiveUpUnproved { now:220.0,grace:60.0 }).unwrap();
        assert_eq!(outcome["given_up"],json!([]),"{outcome}");
        assert!(!store.state().unproved_due(220.0,60.0));
        assert!(store.state().unproved_due(260.0,60.0));
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    #[test]
    fn sid_commit_clears_a_and_advances_b_in_one_store_write() {
        let dir=tempfile::tempdir().unwrap();
        let mut initial=State::new("key",4,"session",vec![json!({"id":"a","text":"only-a","delivered":false,"ts":1.0})]);
        initial.runtime_state["view"]=json!({"conversation":"sid-a","deliverable":true});
        let mut store=Store::open(&dir.path().join("state.json"),dir.path(),initial).unwrap();
        let clock=ClockSample {monotonic_s:0.0,epoch_s:10.0};
        let action=||Action::AdvanceLifecycle {generation:5,state:json!({"conversation_reset":{"previous":"sid-a","next":"sid-b"},"metadata":{"key":"key","session_id":"sid-b"}})};
        store.exec(4,"sid-commit",clock,action()).unwrap();
        assert_eq!(store.state().generation,5);assert!(store.state().rows.is_empty());
        assert_eq!(store.state().runtime_state["metadata"]["session_id"],"sid-b");
        assert!(store.state().runtime_state["view"].is_null());
        assert!(store.state().runtime_state.get("conversation_reset").is_none());
        assert!(store.exec(4,"old-claim",clock,Action::Claim {min_ts:0.0,limit:None,entry_id:None}).is_err());
        assert!(store.exec(5,"b-claim",clock,Action::Claim {min_ts:0.0,limit:None,entry_id:None}).unwrap().as_array().unwrap().is_empty());
        assert_eq!(store.exec(4,"sid-commit",clock,action()).unwrap(),json!({"generation":5}));
    }
    #[test]
    fn advance_preserves_unknown_and_only_repeats_the_same_transition() {
        let dir=tempfile::tempdir().unwrap();
        let mut initial=State::new("key",4,"session",vec![json!({"id":"row","text":"pending","delivered":true,"confirmed":false,"desistiu":false,"ts":1000.0})]);
        let mut unknown=Operation::new("input",json!({"kind":"input"}),Some("row".into()));
        unknown.status=Status::Unknown;
        initial.operations.insert("input".into(),unknown);
        initial.runtime_state["terminal_write_barrier"]=json!({"conversation":"sid","generation":4,"operation_id":"input"});
        initial.runtime_state["view"]=json!({"working":true});
        let before=initial.runtime_state["terminal_write_barrier"].clone();
        let mut store=Store::open(&dir.path().join("state.json"),dir.path(),initial).unwrap();
        let clock=ClockSample {monotonic_s:0.0,epoch_s:1000.0};
        assert_eq!(store.exec(4,"same-life",clock,Action::AdvanceLifecycle {generation:4,state:json!({"name":"renamed","metadata":{"setting":true}})}).unwrap(),json!({"generation":4}));
        assert_eq!(store.state().name,"renamed");
        assert_eq!(store.state().runtime_state["_queue_previous_name"],"session");
        assert_eq!(store.state().runtime_state["view"],json!({"working":true}));
        assert!(store.state().runtime_state.get("name").is_none());
        let advance=||Action::AdvanceLifecycle {generation:5,state:json!({"terminal_lifecycle":{"conversation":"sid"}})};
        assert_eq!(store.exec(4,"advance",clock,advance()).unwrap(),json!({"generation":5}));
        assert_eq!(store.exec(4,"advance",clock,advance()).unwrap(),json!({"generation":5}));
        assert!(store.exec(4,"another",clock,advance()).is_err());
        assert!(store.exec(4,"advance",clock,Action::AdvanceLifecycle {generation:5,state:json!({"other":true})}).is_err());
        assert!(store.exec(5,"skip",clock,Action::AdvanceLifecycle {generation:7,state:json!({})}).is_err());
        assert_eq!(store.state().runtime_state["terminal_write_barrier"],before);
        assert!(store.state().runtime_state["view"].is_null());
        assert_eq!(store.state().runtime_state["metadata"],json!({"setting":true}));
        assert_eq!(store.state().name,"renamed");
        assert_eq!(store.state().operations["input"].status,Status::Unknown);
        assert_eq!(store.state().rows.len(),1);
        assert!(store.exec(5,"erase",clock,Action::AdvanceLifecycle {generation:6,state:json!({"terminal_write_barrier":null})}).is_err());
        assert!(store.exec(5,"claim",clock,Action::Claim {min_ts:0.0,limit:None,entry_id:None}).unwrap().as_array().unwrap().is_empty());
    }
    #[test]
    fn advance_receipt_keeps_a_fingerprint_of_the_view_not_the_view() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("state.json");
        let mut store=Store::open(&path,dir.path(),State::new("key",4,"session",vec![])).unwrap();
        let clock=ClockSample {monotonic_s:0.0,epoch_s:1000.0};
        let commands:Vec<Value>=(0..200).map(|i|json!({"name":format!("/command-{i}"),"description":"x".repeat(400)})).collect();
        let advance=|state:Value|Action::AdvanceLifecycle {generation:5,state};
        store.exec(4,"advance",clock,advance(json!({"view":{"commands":commands},"metadata":{"a":1,"b":2}}))).unwrap();
        let stored=&store.state().operations["call::advance"].payload["state"];
        assert_eq!(stored.as_str().map(str::len),Some(64));
        assert!(!serde_json::to_string(&store.state().operations["call::advance"]).unwrap().contains("/command-0"));
        // O catálogo aparece uma vez só no estado persistido em disco (sem depender do cache vivo).
        drop(store);
        let persisted = serde_json::to_string(&load_state(&path).unwrap().unwrap()).unwrap();
        assert_eq!(persisted.matches("\"/command-0\"").count(),1);
        assert!(!path.with_extension("commands").exists());
        let mut store=Store::open(&path,dir.path(),State::new("key",4,"session",vec![])).unwrap();
        assert_eq!(store.exec(4,"advance",clock,advance(json!({"metadata":{"b":2,"a":1},"view":{"commands":commands}}))).unwrap(),json!({"generation":5}));
        assert!(store.exec(4,"advance",clock,advance(json!({"view":{"commands":[]},"metadata":{"a":1,"b":2}}))).is_err());
    }
    #[test]
    fn advance_receipt_written_with_the_whole_view_shrinks_on_load_and_still_repeats() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("state.json");
        let view=json!({"view":{"commands":[{"name":"/old","description":"y".repeat(400)}]}});
        let mut old=State::new("key",5,"session",vec![]);
        let mut receipt=Operation::new("call::advance",json!({"kind":"advance_lifecycle","generation":5,"state":view}),None);
        receipt.status=Status::Accepted; receipt.result=json!({"generation":5}); receipt.seq=1; old.next_seq=2;
        old.operations.insert("call::advance".into(),receipt);
        std::fs::write(&path,serde_json::to_vec(&old).unwrap()).unwrap();
        let mut store=Store::open(&path,dir.path(),State::new("key",5,"session",vec![])).unwrap();
        assert!(store.state().operations["call::advance"].payload["state"].is_string());
        let clock=ClockSample {monotonic_s:0.0,epoch_s:1000.0};
        assert_eq!(store.exec(4,"advance",clock,Action::AdvanceLifecycle {generation:5,state:view}).unwrap(),json!({"generation":5}));
    }

    const CLOCK:ClockSample=ClockSample {monotonic_s:0.0,epoch_s:1000.0};
    fn catalog(count:usize)->Value {
        json!((0..count).map(|i|json!({"name":format!("/command-{i}"),"description":"x".repeat(400)})).collect::<Vec<_>>())
    }
    fn view(commands:&Value,usage:u64)->Action {
        Action::AdvanceLifecycle {generation:5,state:json!({"view":{"model":"m","commands":commands,"usage":usage,"conversation":"sid"}})}
    }
    fn append(store:&mut Store,id:&str) {
        store.exec(5,&format!("append:{id}"),CLOCK,Action::Append {text:format!("mensagem {id}"),delivered:false,ts:Some(1000.0),pre_transcript:false,entry_id:Some(id.into())}).unwrap();
    }
    fn with_catalog(dir:&tempfile::TempDir,commands:&Value)->(PathBuf,Store) {
        let path=dir.path().join("state.json");
        let mut store=Store::open(&path,dir.path(),State::new("key",5,"session",vec![])).unwrap();
        store.exec(5,"view:0",CLOCK,view(commands,0)).unwrap();
        (path,store)
    }
    fn reopen(dir:&tempfile::TempDir)->Store { Store::open(&dir.path().join("state.json"),dir.path(),State::new("key",5,"session",vec![])).unwrap() }

    #[test]
    fn the_command_catalog_stays_inside_the_queue_file() {
        let dir=tempfile::tempdir().unwrap();
        let commands=catalog(20);
        let (path,mut store)=with_catalog(&dir,&commands);
        append(&mut store,"a");
        assert!(!path.with_extension("commands").exists(),"o catálogo foi para um arquivo à parte");
        assert!(serde_json::to_string(&load_state(&path).unwrap().unwrap()).unwrap().contains("/command-0"));
        drop(store);
        assert_eq!(reopen(&dir).state().runtime_state["view"]["commands"],commands);
    }

    #[test]
    fn a_queue_saved_with_the_catalog_apart_opens_whole_and_puts_it_back_inside() {
        let dir=tempfile::tempdir().unwrap();
        let path=dir.path().join("state.json");
        let commands=catalog(20);
        let bytes=serde_json::to_vec(&commands).unwrap();
        let mut old=State::new("key",5,"session",vec![json!({"id":"a","text":"fica","delivered":false,"ts":1.0})]);
        old.runtime_state["view"]=json!({"model":"m","commands":null});
        old.runtime_state[COMMANDS_REF]=json!(sha256(&bytes));
        std::fs::write(&path,serde_json::to_vec(&old).unwrap()).unwrap();
        std::fs::write(path.with_extension("commands"),&bytes).unwrap();
        let mut store=reopen(&dir);
        assert_eq!(store.state().runtime_state["view"]["commands"],commands);
        append(&mut store,"b");
        assert!(serde_json::to_string(&load_state(&path).unwrap().unwrap()).unwrap().contains("/command-0"),"a gravação não devolveu o catálogo ao estado da fila");
        assert!(!path.with_extension("commands").exists(),"o arquivo à parte ficou");
        assert!(!path.exists(),"o arquivo legado foi removido após migração para SQLite WAL");
        drop(store);
        let store=reopen(&dir);
        assert_eq!(store.state().runtime_state["view"]["commands"],commands);
        assert_eq!(store.state().rows.len(),2);
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    fn store(dir:&tempfile::TempDir) -> Store {
        Store::open(&dir.path().join("state.json"),dir.path(),State::new("key",1,"session",vec![])).unwrap()
    }
    fn clock(epoch_s:f64) -> ClockSample { ClockSample { monotonic_s:0.0,epoch_s } }
    fn append(store:&mut Store,id:&str) {
        store.exec(1,&format!("append:{id}"),clock(10.0),Action::Append { text:format!("texto {id}"),delivered:false,ts:Some(10.0),pre_transcript:false,entry_id:Some(id.into()) }).unwrap();
    }
    fn exec(store:&mut Store,call:&str,action:Action) -> Value { store.exec(1,call,clock(20.0),action).unwrap() }

    /// Duas escritas do mesmo passo lógico: a segunda chega depois do despacho da primeira e não derruba o
    /// ator; o cursor que vale é o da primeira. O amarrar estrito continua recusando.
    #[test]
    fn a_late_conditional_bind_keeps_the_first_cursor() {
        let dir=tempfile::tempdir().unwrap();let mut store=store(&dir);
        exec(&mut store,"prepare",Action::Prepare { id:"phase".into(),payload:json!({"kind":"phase"}),entry_id:None });
        exec(&mut store,"bind-a",Action::BindDispatchIfPrepared { id:"phase".into(),cursor:json!({"from":"a"}) });
        exec(&mut store,"dispatch-a",Action::BeginDispatch { id:"phase".into(),wire_id:"a".into(),staged:false });
        let late=exec(&mut store,"bind-b",Action::BindDispatchIfPrepared { id:"phase".into(),cursor:json!({"from":"b"}) });
        assert_eq!(late["dispatch_cursor"],json!({"from":"a"}),"o cursor da primeira escrita fica");
        assert!(store.exec(1,"bind-c",clock(20.0),Action::BindDispatch { id:"phase".into(),cursor:json!({}) }).is_err(),"o estrito segue recusando");
    }

    #[test]
    fn cancel_removes_only_a_waiting_entry() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a"); append(&mut store,"b");
        assert_eq!(exec(&mut store,"cancel-a",Action::Cancel { entry_id:"a".into() }),json!("cancelled"));
        assert_eq!(waiting_ids(store.state(),0.0),vec!["b".to_string()]);
        assert_eq!(exec(&mut store,"cancel-x",Action::Cancel { entry_id:"x".into() }),json!("absent"));
    }

    #[test]
    fn oldest_waiting_is_the_earliest_clock_not_the_first_in_line() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        assert_eq!(oldest_waiting(store.state(),0.0),None,"fila vazia");
        for (id,ts) in [("b",30.0),("a",12.0),("c",20.0)] {
            store.exec(1,&format!("append:{id}"),clock(ts),Action::Append { text:format!("texto {id}"),delivered:false,ts:Some(ts),pre_transcript:false,entry_id:Some(id.into()) }).unwrap();
        }
        assert_eq!(waiting_ids(store.state(),0.0),vec!["b","a","c"]);
        assert_eq!(oldest_waiting(store.state(),0.0),Some(12.0));
        // A de antes da vida não conta, como no `waiting_ids`.
        assert_eq!(oldest_waiting(store.state(),15.0),Some(20.0));
        exec(&mut store,"cancel-a",Action::Cancel { entry_id:"a".into() });
        assert_eq!(oldest_waiting(store.state(),0.0),Some(20.0),"a que saiu da espera não segura o relógio");
    }

    #[test]
    fn waiting_ids_cut_rows_older_than_the_life_like_the_claim() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"old");
        assert_eq!(waiting_ids(store.state(),0.0),vec!["old".to_string()]);
        // A vida começou depois dela (ts 10): a drenagem nunca a levaria, e ela não segura comando nem Orientar.
        assert!(waiting_ids(store.state(),50.0).is_empty());
    }

    #[test]
    fn a_never_written_terminal_intent_of_an_older_life_still_waits() {
        // Queda e reabertura numa vida nova: a intenção preparada antes não escreveu nada.
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a");
        let command=json!({"operation_id":"a","kind":"input","payload":{"text":"texto a","pre_transcript":false,"_terminal_generation":0}});
        exec(&mut store,"prepare",Action::Prepare { id:"a".into(),payload:command,entry_id:Some("a".into()) });
        assert_eq!(waiting_ids(store.state(),0.0),vec!["a".to_string()]);
        assert_eq!(exec(&mut store,"move",Action::Promote { entry_id:"a".into() }),json!("moved"));
    }

    #[test]
    fn edit_and_cancel_refuse_a_claimed_entry() {
        // A drenagem reivindicou a entrada no meio: o painel recusa em vez de mexer no que já saiu.
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a");
        exec(&mut store,"claim",Action::Claim { min_ts:0.0,limit:Some(1),entry_id:None });
        assert_eq!(exec(&mut store,"edit",Action::Edit { entry_id:"a".into(),text:"novo".into() }),json!("not_waiting"));
        assert_eq!(exec(&mut store,"cancel",Action::Cancel { entry_id:"a".into() }),json!("not_waiting"));
        assert_eq!(exec(&mut store,"move",Action::Promote { entry_id:"a".into() }),json!("not_waiting"));
        assert_eq!(store.state().rows[0]["text"],"texto a");
    }

    #[test]
    fn edit_rewrites_the_deferred_intent_so_the_drain_sends_the_new_text() {
        // Sem terminal o ator reenvia o comando gravado na operação: ele precisa levar o texto novo.
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a");
        let command=json!({"operation_id":"a","kind":"input","payload":{"text":"texto a","pre_transcript":false}});
        exec(&mut store,"prepare",Action::Prepare { id:"a".into(),payload:command,entry_id:Some("a".into()) });
        exec(&mut store,"finish",Action::Finish { id:"a".into(),status:Status::Deferred,result:json!({"operation_id":"a","disposition":"deferred","payload":{}}) });
        assert_eq!(exec(&mut store,"edit",Action::Edit { entry_id:"a".into(),text:"texto novo".into() }),json!("edited"));
        assert_eq!(store.state().rows[0]["text"],"texto novo");
        assert_eq!(store.state().operations["a"].payload["payload"]["text"],"texto novo");
        // A reentrega prepara a mesma intenção, agora com o texto novo, sem "intenção da operação mudou".
        let again=json!({"operation_id":"a","kind":"input","payload":{"text":"texto novo","pre_transcript":false}});
        assert!(store.exec(1,"prepare-again",clock(21.0),Action::Prepare { id:"a".into(),payload:again,entry_id:Some("a".into()) }).is_ok());
    }

    #[test]
    fn edit_keeps_the_handoff_envelope_the_screen_hides() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a");
        let note="<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nVeio de outra máquina\n</hangar-handoff-context>\n\n";
        exec(&mut store,"inject",Action::Edit { entry_id:"a".into(),text:format!("{note}texto a") });
        assert_eq!(store.state().rows[0]["text"],format!("{note}texto a"));
        exec(&mut store,"edit",Action::Edit { entry_id:"a".into(),text:"texto novo".into() });
        assert_eq!(store.state().rows[0]["text"],format!("{note}texto novo"));
    }

    /// O transcript do Codex chega ao recibo sem os avisos: o lote se confirma pelo texto que a tela mostra.
    #[test]
    fn a_row_with_held_notices_is_proven_by_the_text_the_screen_shows() {
        let block=hangar_core::handoff::notices_block(&["[24/12 14:03] [grupo: api] terminei".into()]);
        for row in [json!({"text":format!("um{block}\ndois"),"batch_entries":[{"id":"a"},{"id":"b"}]}),json!({"text":format!("um\ndois{block}")})] {
            let lines=entry_lines(&row);
            assert!(lines.contains("um\ndois"),"{lines:?}");
            assert!(!lines.contains("</hangar-notices>"),"linha comum a todo bloco não prova nada: {lines:?}");
        }
    }

    #[test]
    fn edit_keeps_the_held_notices_the_screen_hides() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        let block=hangar_core::handoff::notices_block(&["[24/12 14:03] [grupo: api] terminei".into()]);
        exec(&mut store,"append",Action::Append { text:format!("texto a{block}"),delivered:false,ts:None,pre_transcript:false,entry_id:Some("a".into()) });
        exec(&mut store,"edit",Action::Edit { entry_id:"a".into(),text:"texto novo".into() });
        assert_eq!(store.state().rows[0]["text"],format!("texto novo{block}"));
        let forged=hangar_core::handoff::notices_block(&["outra coisa".into()]);
        exec(&mut store,"forge",Action::Edit { entry_id:"a".into(),text:format!("texto novo{forged}") });
        let text=store.state().rows[0]["text"].as_str().unwrap().to_owned();
        assert!(hangar_core::handoff::strip_notices(&text).contains("outra coisa"),"o bloco digitado aparece: {text}");
        assert!(text.ends_with(&block));
    }

    #[test]
    fn edit_refuses_empty_slash_and_control_text() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a");
        for (call,text) in [("e1","   "),("e2","/clear"),("e3","a\u{1b}b")] {
            let error=store.exec(1,call,clock(20.0),Action::Edit { entry_id:"a".into(),text:text.into() }).unwrap_err();
            assert_eq!(refusal(&error),Some("texto da fila inválido"),"{text:?}");
        }
        assert_eq!(store.state().rows[0]["text"],"texto a");
    }

    #[test]
    fn reorder_moves_among_waiting_and_end_is_none() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        for id in ["a","b","c"] { append(&mut store,id); }
        assert_eq!(exec(&mut store,"r1",Action::Reorder { entry_id:"c".into(),before_id:Some("a".into()) }),json!("moved"));
        assert_eq!(waiting_ids(store.state(),0.0),vec!["c","a","b"]);
        assert_eq!(exec(&mut store,"r2",Action::Reorder { entry_id:"c".into(),before_id:None }),json!("moved"));
        assert_eq!(waiting_ids(store.state(),0.0),vec!["a","b","c"]);
        assert_eq!(exec(&mut store,"r3",Action::Promote { entry_id:"b".into() }),json!("moved"));
        assert_eq!(waiting_ids(store.state(),0.0),vec!["b","a","c"]);
        // A drenagem segue a ordem nova.
        let claimed=exec(&mut store,"claim",Action::Claim { min_ts:0.0,limit:Some(1),entry_id:None });
        assert_eq!(claimed[0]["id"],"b");
    }

    #[test]
    fn reorder_before_a_delivered_entry_is_not_waiting() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"a"); append(&mut store,"b");
        exec(&mut store,"claim",Action::Claim { min_ts:0.0,limit:Some(1),entry_id:Some("a".into()) });
        assert_eq!(exec(&mut store,"r",Action::Reorder { entry_id:"b".into(),before_id:Some("a".into()) }),json!("not_waiting"));
    }

    #[test]
    fn reserved_answer_is_not_a_waiting_entry() {
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        exec(&mut store,"reserve",Action::ReserveAsyncAnswer { entry_id:"ans".into(),text:"resposta".into(),payload:json!({"kind":"dispatch_async_answer"}) });
        assert_eq!(store.state().rows[0]["reserved"],true);
        assert!(waiting_ids(store.state(),0.0).is_empty());
        assert_eq!(exec(&mut store,"cancel",Action::Cancel { entry_id:"ans".into() }),json!("not_waiting"));
    }

    #[test]
    fn cancel_never_touches_an_uncertain_delivery() {
        // O X do painel não é o "Descartar" da bolha perdida: a incerta continua na fila, sem desistência.
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        append(&mut store,"u");
        exec(&mut store,"prepare",Action::Prepare { id:"u".into(),payload:json!({"kind":"input","payload":{"text":"texto u"}}),entry_id:Some("u".into()) });
        exec(&mut store,"begin",Action::BeginDispatch { id:"u".into(),wire_id:"w".into(),staged:false });
        exec(&mut store,"finish",Action::Finish { id:"u".into(),status:Status::Unknown,result:json!({}) });
        assert_eq!(exec(&mut store,"cancel",Action::Cancel { entry_id:"u".into() }),json!("not_waiting"));
        assert_eq!(store.state().rows.len(),1);
        assert!(store.state().rows[0]["desistiu"].is_null());
    }

    #[test]
    fn cancelled_terminal_intent_does_not_come_back_on_recovery() {
        // A intenção terminal preparada e adiada sai junto: o Recover não rematerializa a linha.
        let dir=tempfile::tempdir().unwrap(); let mut store=store(&dir);
        let intent=json!({"operation_id":"t","kind":"input","payload":{"text":"oi","pre_transcript":false,"_terminal_generation":1}});
        exec(&mut store,"prepare",Action::Prepare { id:"t".into(),payload:intent,entry_id:Some("t".into()) });
        store.exec(1,"append",clock(10.0),Action::Append { text:"oi".into(),delivered:false,ts:None,pre_transcript:false,entry_id:Some("t".into()) }).unwrap();
        // Adiada como a mensagem do turno em curso, antes de ser apagada no painel.
        exec(&mut store,"finish",Action::Finish { id:"t".into(),status:Status::Deferred,result:json!({"operation_id":"t","disposition":"deferred","payload":{"code":"queue_ahead"}}) });
        assert_eq!(exec(&mut store,"cancel",Action::Cancel { entry_id:"t".into() }),json!("cancelled"));
        assert!(store.exec(1,"recover",clock(20.0),Action::Recover).is_ok());
        assert!(store.state().rows.is_empty());
    }

    #[test]
    fn repeated_deferred_dispatches_cap_wire_attempts_and_strip_call_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        append(&mut store, "a");
        let intent = json!({"kind":"input","payload":{"text":"texto a","_terminal_generation":1}});
        for step in 1..=20u64 {
            let wire = format!("terminal:1:a:{step}");
            exec(&mut store, &format!("p:{step}"), Action::Prepare { id: "other-send:a".into(), payload: intent.clone(), entry_id: Some("a".into()) });
            exec(&mut store, &format!("b:{step}"), Action::BeginDispatch { id: "other-send:a".into(), wire_id: wire.clone(), staged: true });
            exec(&mut store, &format!("w:{step}"), Action::MarkWriting { id: "other-send:a".into(), wire_id: wire });
            exec(&mut store, &format!("f:{step}"), Action::Finish {
                id: "other-send:a".into(),
                status: Status::Deferred,
                result: json!({"operation_id":"other-send:a","disposition":"deferred","payload":{"code":"busy","cleanup":"not_needed"}}),
            });
        }
        let op = &store.state().operations["other-send:a"];
        assert_eq!(op.wire_attempts.len(), MAX_WIRE_ATTEMPTS);
        assert!(op.wire_attempts.contains_key("terminal:1:a:20"), "tentativa mais recente preservada");
        assert!(op.wire_attempts.keys().any(|k| k.starts_with("terminal:1:")));
        for (key, receipt) in &store.state().operations {
            if key.starts_with(CALL_PREFIX) && OPERATION_RECEIPTS.contains(&receipt.payload["kind"].as_str().unwrap_or("")) {
                assert!(receipt.result["wire_attempts"].as_object().is_none_or(serde_json::Map::is_empty), "recibo {key} ainda guarda wire_attempts");
            }
        }
    }

    #[test]
    fn attempts_outside_the_terminal_are_never_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        append(&mut store, "a");
        let intent = json!({"kind":"input","payload":{"text":"texto a","_terminal_generation":1}});
        for step in 1..=12u64 {
            exec(&mut store, &format!("p:{step}"), Action::Prepare { id: "other-send:a".into(), payload: intent.clone(), entry_id: Some("a".into()) });
            let wire = format!("phase:a:{step}");
            exec(&mut store, &format!("b:{step}"), Action::BeginDispatch { id: "other-send:a".into(), wire_id: wire.clone(), staged: true });
            exec(&mut store, &format!("w:{step}"), Action::MarkWriting { id: "other-send:a".into(), wire_id: wire });
            exec(&mut store, &format!("f:{step}"), Action::Finish {
                id: "other-send:a".into(),
                status: Status::Deferred,
                result: json!({"operation_id":"other-send:a","disposition":"deferred","payload":{"code":"busy","cleanup":"not_needed"}}),
            });
        }
        assert_eq!(store.state().operations["other-send:a"].wire_attempts.len(), 12);
    }

    #[test]
    fn large_prepare_payload_is_fingerprinted_in_call_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let big = json!({"kind":"wire","frame":{"image":"A".repeat(PREPARE_RECEIPT_INLINE_LIMIT * 2)}});
        exec(&mut store, "prep-big", Action::Prepare { id: "op-big".into(), payload: big.clone(), entry_id: None });
        let receipt = &store.state().operations["call::prep-big"];
        assert_eq!(receipt.payload["payload"].as_str().map(str::len), Some(64), "recibo grande guarda só o sha256");
        assert!(receipt.result["payload"].is_null());
        // Mesma intenção com o mesmo call_id é idempotente.
        assert!(store.exec(1, "prep-big", clock(20.0), Action::Prepare { id: "op-big".into(), payload: big, entry_id: None }).is_ok());
        // Outra intenção grande no mesmo call_id continua sendo recusada.
        let other = json!({"kind":"wire","frame":{"image":"B".repeat(PREPARE_RECEIPT_INLINE_LIMIT * 2)}});
        let err = store.exec(1, "prep-big", clock(21.0), Action::Prepare { id: "op-big".into(), payload: other, entry_id: None }).unwrap_err();
        assert_eq!(refusal(&err), Some("identificador reutilizado com outra operação"));
    }

    #[test]
    fn open_shrinks_bloated_receipts_and_wire_attempts_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state.json");
        let projection_dir = dir.path().join("filas");
        let mut attempts = serde_json::Map::new();
        for i in 1..=30u64 {
            attempts.insert(format!("terminal:1:e:{i}"), json!({"status":"dispatching","result":null}));
        }
        let big_payload = json!({"kind":"wire","frame":{"blob":"X".repeat(PREPARE_RECEIPT_INLINE_LIMIT * 2)}});
        let raw = json!({
            "version": 2,
            "owner_key": "k",
            "generation": 1,
            "name": "s",
            "rows": [],
            "operations": {
                "op1": {
                    "id": "op1",
                    "payload": big_payload,
                    "entry_id": null,
                    "status": "deferred",
                    "result": null,
                    "dispatch_cursor": null,
                    "wire_attempts": attempts,
                    "seq": 5
                },
                "call::prep1": {
                    "id": "call::prep1",
                    "payload": {"kind": "prepare", "id": "op1", "payload": big_payload, "entry_id": null},
                    "entry_id": null,
                    "status": "accepted",
                    "result": {
                        "id": "op1",
                        "payload": big_payload,
                        "entry_id": null,
                        "status": "deferred",
                        "result": null,
                        "dispatch_cursor": null,
                        "wire_attempts": attempts,
                        "seq": 5
                    },
                    "dispatch_cursor": null,
                    "wire_attempts": {},
                    "seq": 5
                }
            },
            "used_occurrences": {},
            "runtime_state": {},
            "next_seq": 6
        });
        let raw_bytes = serde_json::to_vec(&raw).unwrap();
        std::fs::write(&state_path, &raw_bytes).unwrap();
        let opened = Store::open(&state_path, &projection_dir, State::new("k", 1, "s", vec![])).unwrap();
        assert_eq!(opened.state().operations["op1"].wire_attempts.len(), MAX_WIRE_ATTEMPTS);
        let receipt = &opened.state().operations["call::prep1"];
        assert_eq!(receipt.payload["payload"].as_str().map(str::len), Some(64));
        assert!(receipt.result["payload"].is_null());
        assert!(receipt.result["wire_attempts"].as_object().is_some_and(serde_json::Map::is_empty));
        drop(opened);
        let persisted = serde_json::to_vec(&load_state(&state_path).unwrap().unwrap()).unwrap();
        assert!(persisted.len() < raw_bytes.len() / 2, "estado persistido encolhe já no Store::open");
        assert!(!state_path.exists(), "state.json legado sai após migrar para SQLite WAL");
    }

    #[test]
    fn open_rewrites_v2_when_only_accepted_result_is_bloated() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state.json");
        let projection_dir = dir.path().join("filas");
        let raw = json!({
            "version": 2,
            "owner_key": "k",
            "generation": 1,
            "name": "s",
            "rows": [],
            "operations": {
                "op1": {
                    "id": "op1",
                    "payload": {"kind": "input"},
                    "entry_id": null,
                    "status": "accepted",
                    "result": {"disposition": "accepted", "payload": {"huge": "Y".repeat(10_000)}},
                    "dispatch_cursor": null,
                    "wire_attempts": {},
                    "seq": 5
                }
            },
            "used_occurrences": {},
            "runtime_state": {},
            "next_seq": 6
        });
        let raw_bytes = serde_json::to_vec(&raw).unwrap();
        std::fs::write(&state_path, &raw_bytes).unwrap();
        let opened = Store::open(&state_path, &projection_dir, State::new("k", 1, "s", vec![])).unwrap();
        drop(opened);
        assert!(!state_path.exists(), "state.json legado sai após migrar para SQLite WAL");
        let persisted = serde_json::to_vec(&load_state(&state_path).unwrap().unwrap()).unwrap();
        assert!(persisted.len() < raw_bytes.len() / 2, "op.slim() dispara regravação no Store::open");
        let (_, migrated_again) = State::load(&persisted).unwrap();
        assert!(!migrated_again, "segunda abertura do estado já enxuto não regrava");
    }

    #[test]
    fn exec_batch_persists_all_actions_atomically_and_replays_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let actions = vec![
            ("b:append".into(), Action::Append { text: "oi".into(), delivered: false, ts: Some(10.0), pre_transcript: false, entry_id: Some("e1".into()) }),
            ("b:prepare".into(), Action::Prepare { id: "e1".into(), payload: json!({"kind":"input"}), entry_id: Some("e1".into()) }),
            ("b:bind".into(), Action::BindDispatch { id: "e1".into(), cursor: json!({"offset": 1}) }),
            ("b:begin".into(), Action::BeginDispatch { id: "e1".into(), wire_id: "w1".into(), staged: false }),
        ];
        let first = store.exec_batch(1, clock(10.0), actions.clone()).unwrap();
        assert_eq!(first.len(), 4);
        assert_eq!(store.state().rows.len(), 1);
        assert_eq!(store.state().rows[0]["delivered"], true);
        assert_eq!(store.state().operations["e1"].status, Status::Dispatching);
        assert!(store.state().operations.contains_key("call::b:append"));
        assert!(store.state().operations.contains_key("call::b:begin"));

        // Reexecução com os mesmos call_ids devolve os mesmos recibos sem duplicar nem avançar seq.
        let seq_before = store.state().next_seq;
        let replay = store.exec_batch(1, clock(11.0), actions).unwrap();
        assert_eq!(replay.len(), 4);
        assert_eq!(store.state().next_seq, seq_before);
        assert_eq!(store.state().rows.len(), 1);

        // Falha na segunda ação não grava a primeira nem em memória nem no disco.
        let err = store.exec_batch(1, clock(12.0), vec![
            ("b:append2".into(), Action::Append { text: "dois".into(), delivered: false, ts: Some(12.0), pre_transcript: false, entry_id: Some("e2".into()) }),
            ("b:append".into(), Action::Append { text: "outro".into(), delivered: false, ts: Some(12.0), pre_transcript: false, entry_id: Some("e3".into()) }),
        ]);
        assert!(err.is_err());
        assert_eq!(store.state().rows.len(), 1, "rollback completo em memória");
        let reopened = Store::open(&dir.path().join("state.json"), dir.path(), State::new("key", 1, "session", vec![])).unwrap();
        assert_eq!(reopened.state().rows.len(), 1, "rollback completo no disco");
    }

    #[test]
    fn exec_batch_held_keeps_projection_held_until_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let projection = dir.path().join("session.jsonl");
        store.exec_batch_held(1, clock(10.0), vec![
            ("h:append".into(), Action::Append { text: "segurada".into(), delivered: false, ts: Some(10.0), pre_transcript: false, entry_id: Some("h1".into()) }),
            ("h:prepare".into(), Action::Prepare { id: "h1".into(), payload: json!({"kind":"input"}), entry_id: Some("h1".into()) }),
        ], true).unwrap();
        assert!(std::fs::read_to_string(&projection).unwrap().is_empty(), "hold mantém projeção sem publicar");

        store.exec_batch(1, clock(11.0), vec![
            ("h:bind".into(), Action::BindDispatch { id: "h1".into(), cursor: json!({"offset": 0}) }),
            ("h:begin".into(), Action::BeginDispatch { id: "h1".into(), wire_id: "w1".into(), staged: false }),
        ]).unwrap();
        assert!(std::fs::read_to_string(&projection).unwrap().contains("segurada"), "BeginDispatch publica projeção");
    }

    #[test]
    fn finish_keeps_confirmed_status_and_tolerates_compacted_confirmed_operation() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("chat.jsonl");
        std::fs::write(&transcript, "").unwrap();
        let mut store = store(&dir);
        let mut receipt = crate::receipt::ReceiptIndex::new("claude", "sid-1");
        let cursor = receipt.capture(&transcript).unwrap();

        store.exec_batch(1, clock(10.0), vec![
            ("c:append".into(), Action::Append { text: "turno longo".into(), delivered: false, ts: Some(10.0), pre_transcript: false, entry_id: Some("e1".into()) }),
            ("c:prepare".into(), Action::Prepare { id: "e1".into(), payload: json!({"kind":"input"}), entry_id: Some("e1".into()) }),
            ("c:prepare-wire".into(), Action::Prepare { id: "wire:e1:1".into(), payload: json!({"logical_id":"e1"}), entry_id: Some("e1".into()) }),
            ("c:bind".into(), Action::BindDispatch { id: "e1".into(), cursor: serde_json::to_value(&cursor).unwrap() }),
            ("c:begin".into(), Action::BeginDispatch { id: "e1".into(), wire_id: "wire:e1:1".into(), staged: false }),
            ("c:begin-wire".into(), Action::BeginDispatch { id: "wire:e1:1".into(), wire_id: "wire:e1:1".into(), staged: false }),
            ("c:finish".into(), Action::Finish { id: "e1".into(), status: Status::Accepted, result: json!({"operation_id":"e1","disposition":"accepted"}) }),
            ("c:finish-wire".into(), Action::Finish { id: "wire:e1:1".into(), status: Status::Accepted, result: json!({"operation_id":"e1","disposition":"accepted"}) }),
        ]).unwrap();

        std::fs::write(
            &transcript,
            format!("{}\n", json!({"type":"user","uuid":"u1","sessionId":"sid-1","message":{"role":"user","content":"turno longo"}})),
        ).unwrap();
        receipt.scan(&transcript).unwrap();
        let row_val = store.state().rows[0].clone();
        let proof = receipt.match_after(&transcript, &cursor, &row_val, &store.state().used_occurrences).unwrap().expect("prova do eco");
        let confirmed = store.exec(1, "c:proof", clock(11.0), Action::ConfirmOccurrence { id: "e1".into(), proof: proof.clone() }).unwrap();
        assert_eq!(confirmed, json!(true));
        assert_eq!(store.state().operations["e1"].status, Status::Confirmed);

        // Segundo Finish com Accepted (ex.: confirm_input / consumed) não rebaixa Confirmed para Accepted.
        store.exec(1, "c:finish-again", clock(12.0), Action::Finish {
            id: "e1".into(),
            status: Status::Accepted,
            result: json!({"operation_id":"e1","disposition":"accepted","payload":{"confirmed":true}}),
        }).unwrap();
        assert_eq!(store.state().operations["e1"].status, Status::Confirmed);

        // Avança mais de RECENT_CALLS chamadas para o compact_inner podar e1 e wire:e1:1.
        for i in 0..(RECENT_CALLS + 8) {
            store.exec(1, &format!("c:state:{i}"), clock(13.0 + i as f64), Action::AdvanceLifecycle {
                generation: 1,
                state: json!({"view":{"step":i}}),
            }).unwrap();
        }
        assert!(!store.state().operations.contains_key("e1"), "e1 precisa ter saído na compactação");
        assert!(!store.state().operations.contains_key("wire:e1:1"), "wire:e1:1 precisa ter saído na compactação");

        // Finish tardio (Accepted, Unknown ou write_outcome) para operação já confirmada e podada não falha,
        // inclusive quando o operation_id tem prefixo (ex.: SteerQueue `steer-1:e1` e `wire:steer-1:e1:9`).
        for (call_id, op_id, st, res) in [
            ("c:late-root", "e1", Status::Accepted, json!({"operation_id":"e1","disposition":"accepted","payload":{"consumed":true}})),
            ("c:late-wire", "wire:e1:1", Status::Accepted, json!({"write_outcome":"written"})),
            ("c:late-steer", "steer-1:e1", Status::Unknown, json!({"operation_id":"steer-1:e1","disposition":"unknown","payload":{"error":"cano encerrado"}})),
            ("c:late-steer-wire", "wire:steer-1:e1:9", Status::Accepted, json!({"write_outcome":"written"})),
        ] {
            let late = store.exec(1, call_id, clock(400.0), Action::Finish {
                id: op_id.into(),
                status: st,
                result: res,
            }).unwrap();
            assert_eq!(late["status"], json!("confirmed"), "call {call_id}");
        }

        // Operação realmente nunca preparada continua falhando normalmente.
        assert!(store.exec(1, "c:missing", clock(402.0), Action::Finish {
            id: "never-prepared".into(),
            status: Status::Accepted,
            result: json!({"operation_id":"never-prepared","disposition":"accepted"}),
        }).is_err());

        // ConfirmOccurrence tardio para operação já podada (com occurrence nova) vira no-op (false), não erro.
        let mut stale_proof = proof;
        stale_proof.occurrence.id = "other-occurrence".into();
        let stale_confirm = store.exec(1, "c:stale-proof", clock(403.0), Action::ConfirmOccurrence {
            id: "e1".into(),
            proof: stale_proof,
        }).unwrap();
        assert_eq!(stale_confirm, json!(false));
    }

    #[test]
    fn late_accepted_finish_replaces_stale_unknown_result_of_confirmed_operation() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("chat.jsonl");
        std::fs::write(&transcript, "").unwrap();
        let mut store = store(&dir);
        let mut receipt = crate::receipt::ReceiptIndex::new("claude", "sid-1");
        let cursor = receipt.capture(&transcript).unwrap();

        store.exec_batch(1, clock(10.0), vec![
            ("u:append".into(), Action::Append { text: "entrega incerta".into(), delivered: false, ts: Some(10.0), pre_transcript: false, entry_id: Some("e1".into()) }),
            ("u:prepare".into(), Action::Prepare { id: "e1".into(), payload: json!({"kind":"input"}), entry_id: Some("e1".into()) }),
            ("u:bind".into(), Action::BindDispatch { id: "e1".into(), cursor: serde_json::to_value(&cursor).unwrap() }),
            ("u:begin".into(), Action::BeginDispatch { id: "e1".into(), wire_id: "wire:e1:1".into(), staged: false }),
            ("u:finish".into(), Action::Finish { id: "e1".into(), status: Status::Unknown, result: json!({"operation_id":"e1","disposition":"unknown","payload":{"error":"cano encerrado"}}) }),
        ]).unwrap();

        std::fs::write(
            &transcript,
            format!("{}\n", json!({"type":"user","uuid":"u1","sessionId":"sid-1","message":{"role":"user","content":"entrega incerta"}})),
        ).unwrap();
        receipt.scan(&transcript).unwrap();
        let row_val = store.state().rows[0].clone();
        let proof = receipt.match_after(&transcript, &cursor, &row_val, &store.state().used_occurrences).unwrap().expect("prova do eco");
        assert_eq!(store.exec(1, "u:proof", clock(11.0), Action::ConfirmOccurrence { id: "e1".into(), proof }).unwrap(), json!(true));

        store.exec(1, "u:late", clock(12.0), Action::Finish {
            id: "e1".into(),
            status: Status::Accepted,
            result: json!({"operation_id":"e1","disposition":"accepted","payload":{"consumed":true}}),
        }).unwrap();
        let op = &store.state().operations["e1"];
        assert_eq!(op.status, Status::Confirmed);
        assert_eq!(op.result["disposition"], json!("accepted"), "a resposta repetida precisa sair aceita, não incerta");
    }
}
