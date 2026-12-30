use super::{LiveBuffer,ended_payload,protocol::*};
use hangar_api::state::StateEvent;
use hangar_codex::proto::{self as wire,ClientRequest};
use serde::Deserialize;
use serde_json::{Value,json};
use std::collections::{BTreeMap,BTreeSet};
use std::sync::Arc;
use crate::interactions::{ExpectedInteraction,InteractionBinding,InteractionError,InteractionKind,InteractionStore,native_target,runtime_error};
use super::queue::Status;

mod slash;
#[path="codex_subagents.rs"]
mod subagents;

struct Rpc {
    operation_id:String,
    method:String,
    params:Value,
    deadline:f64,
    timed_out:bool,
    continuation:Option<Value>,
    state_revision:u64,
    settings_revision:u64,
    subagent_revision:u64,
}

struct ServiceTierChange {
    operation_id:String,
    thread_id:String,
    model:Option<String>,
    tier:String,
    deadline:f64,
    acknowledged:bool,
    candidate:bool,
    verifying:bool,
}

struct Wire {
    interaction:Option<ExpectedInteraction>,
    request_id:Option<RequestId>,
    server_request:Option<RequestId>,
    server_epoch:Option<u64>,
    final_result:bool,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum ReservationState {
    /// A gravação na fila ainda não voltou.
    Reserving,
    Reserved,
    /// Orientação recusada explicitamente: a resposta espera um turno novo.
    Waiting,
    Dispatching,
    /// Pode ter sido escrita: nunca sai de novo.
    Uncertain,
}

struct Reservation { reservation:ReservedAsyncAnswer, state:ReservationState }

#[derive(Default)]
struct AsyncQuestions {
    pending:Vec<(String,Value)>,
    seen:BTreeSet<String>,
    resolved:BTreeSet<String>,
    skipped:BTreeSet<String>,
    local_answers:BTreeMap<String,String>,
    echoes:BTreeMap<String,usize>,
    during_load:Option<Vec<Value>>,
    /// O estado já saiu de uma leitura do histórico inteiro desta conversa: dali em diante a retomada
    /// lê só a página recente, e o mais antigo que ela fica como o Hangar guardou.
    seeded:bool,
}

impl AsyncQuestions {
    /// Decide pelo item tipado; o cru é o que fica guardado para o snapshot.
    fn observe(&mut self,thread:&str,item:&wire::ThreadItem,raw:&Value) {
        let (id,questions) = match item {
            wire::ThreadItem::AgentMessage { id,delivery:Some(delivery),questions:Some(questions),.. }
                if delivery == "async" && !questions.is_empty() => (id,Some(questions)),
            wire::ThreadItem::UserMessage { id,.. } => (id,None),
            _ => return,
        };
        if id.is_empty() || self.seen.contains(id) { return; }
        self.seen.insert(id.clone());
        if let Some(items) = self.during_load.as_mut() { items.push(raw.clone()); }
        if let Some(questions) = questions {
            for (index,question) in questions.iter().enumerate() {
                let title = question.title.as_str();
                if title.trim().is_empty() { continue; }
                let request_id = format!("async:{thread}:{id}:{index}");
                if self.resolved.contains(&request_id) { continue; }
                let options:Vec<_> = question.options.iter().flatten().filter_map(Value::as_str)
                    .map(|label|json!({"label":label,"description":""})).collect();
                self.pending.push((request_id.clone(),json!({"provider":"codex","request_id":request_id,"is_async":true,
                    "questions":[{"id":"answer","header":(index+1).to_string(),"question":title,"multiSelect":false,
                    "isOther":true,"isSecret":false,"options":options}]})));
            }
        } else if let wire::ThreadItem::UserMessage { content,.. } = item {
            let text = content.iter().filter_map(|block|match block { wire::UserInput::Text { text }=>Some(text.as_str()),_=>None }).collect::<String>();
            if let Some(count) = self.echoes.get_mut(&text).filter(|c|**c > 0) { *count -= 1; return; }
            // O formato que o Hangar escreve (e o do histórico antigo) cita o título; cada resposta consome uma pergunta só.
            let quoted = self.pending.iter().find(|(_,question)|question["questions"][0]["question"].as_str()
                .and_then(|title|text.strip_prefix(&format!("> {title}\n\n"))).is_some_and(|answer|!answer.trim().is_empty()))
                .map(|(id,_)|id.clone());
            if let Some(id) = quoted { self.resolve(&id); return; }
            let text = text.trim();
            if let Some(body) = text.strip_prefix("<send_user_message_question_reply>").and_then(|s|s.strip_suffix("</send_user_message_question_reply>")) {
                if let Ok(Value::Array(replies)) = serde_json::from_str::<Value>(body) {
                    for reply in replies {
                        if !reply["answer"].as_str().is_some_and(|s|!s.trim().is_empty()) { continue; }
                        if let Some(encoded) = reply["questionItemId"].as_str() {
                            if let Ok(Value::Array(identity)) = serde_json::from_str::<Value>(encoded) {
                                if identity.len() == 3 && identity[0] == "request_user_input_async" && identity[1].is_string() && identity[2].is_u64() {
                                    self.resolve(&format!("async:{thread}:{}:{}",identity[1].as_str().unwrap(),identity[2].as_u64().unwrap()));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn hydrate(&mut self,thread_id:&str,thread:&Value) {
        let mut restored = Self { skipped:self.skipped.clone(),resolved:self.skipped.clone(),..Self::default() };
        let typed = |item:&Value|wire::ThreadItem::deserialize(item).unwrap_or(wire::ThreadItem::Unknown);
        if let Some(turns) = thread["turns"].as_array() {
            for turn in turns { if let Some(items) = turn["items"].as_array() { for item in items { restored.observe(thread_id,&typed(item),item); } } }
        }
        for item in self.during_load.take().unwrap_or_default() { restored.observe(thread_id,&typed(&item),&item); }
        for (id,text) in &self.local_answers { restored.record_answer(id,text); }
        restored.seeded = true;
        *self = restored;
    }

    /// Só as rodadas recentes, em ordem: o item já visto não conta de novo, e a pergunta mais antiga que a
    /// página continua pendente ou respondida como estava.
    /// Devolve quantos itens não se leram.
    fn hydrate_page(&mut self,thread_id:&str,turns:&[Value]) -> usize {
        let prefix = format!("async:{thread_id}:");
        self.pending.retain(|(id,_)|id.starts_with(&prefix));
        self.during_load = None;
        let mut unreadable = 0;
        for item in turns.iter().filter_map(|turn|turn["items"].as_array()).flatten() {
            let Ok(typed) = wire::ThreadItem::deserialize(item) else { unreadable += 1; continue };
            self.observe(thread_id,&typed,item);
        }
        unreadable
    }

    fn resolve(&mut self,id:&str) { self.pending.retain(|(key,_)|key != id); self.resolved.insert(id.into()); }
    fn record_answer(&mut self,id:&str,text:&str) {
        self.local_answers.insert(id.into(),text.into());
        if self.pending.iter().any(|(key,_)|key == id) { self.resolve(id); *self.echoes.entry(text.into()).or_default() += 1; }
    }
}

pub struct Engine {
    interactions:Option<(String,Arc<InteractionStore>)>,
    metadata:Value,
    generation:u64,
    clock:ClockSample,
    counter:u64,
    headless:bool,
    alive:bool,
    initialized:bool,
    ready:bool,
    /// Terminal: inicializado na conexão com a thread da TUI; o primeiro turno já pode sair.
    connected:bool,
    /// Terminal: o `thread/resume` colou e os eventos da thread chegam. Sem terminal `ready` cobre os dois.
    subscribed:bool,
    /// A conversa já disse se há turno (ativa/ociosa; no terminal, também a ausência de rollout). Antes
    /// disso um `turn/start` do terminal poderia cair em cima do turno da TUI, e trocar o sandbox sem
    /// terminal (que reinicia o processo) poderia matar um turno vivo.
    turn_known:bool,
    /// Próxima tentativa de assinar (relógio monotônico); só a ausência do rollout agenda outra.
    subscribe_due:Option<f64>,
    subscribe_wait:f64,
    subscribe_warned:bool,
    /// Terminal: quando o último `turn/start` foi aceito. Sem assinatura não chega `turn/completed`.
    in_progress_since:Option<f64>,
    rollout_path:Option<String>,
    reconnect:bool,
    fresh_process:bool,
    thread_id:String,
    turn_id:Option<String>,
    in_progress:bool,
    state:StateEvent,
    state_revision:u64,
    settings_revision:u64,
    model:Option<String>,
    effort:Option<String>,
    mode:Option<String>,
    service_tier:Option<String>,
    service_tier_pending:Option<ServiceTierChange>,
    /// None = modo efetivo desconhecido (Codex com terminal: o `/permissions` da TUI muda sem avisar o motor).
    permission_mode:Option<String>,
    token_usage:Value,
    rate_limits:Value,
    /// O turno de agora parou na cota da conta (`usageLimitExceeded` sem nova tentativa).
    usage_limited:bool,
    preview:LiveBuffer,
    response_started:bool,
    first_response_start:Option<(String,f64)>,
    compacting:bool,
    /// Comandos ainda rodando, por item; o Stop encerra os do turno, e os que sobram dele seguem até sair.
    running_commands:BTreeMap<String,RunningCommand>,
    /// Por `hooks.json` + evento + texto: hooks que falham alternados não quebram a sequência um do outro.
    hook_streaks:BTreeMap<String,HookStreak>,
    /// Avisos do Codex já postos na conversa desta thread: o mesmo texto não se repete.
    notices_seen:BTreeSet<String>,
    /// A rodada de reaprovação deste turno já terminou (aprovou, falhou ou não tinha o que aprovar).
    hook_trust_settled:bool,
    /// A antecipada ficou sem resposta nesta conexão: outra mudança de plugin não pergunta de novo até
    /// o Codex responder ou a conexão ser refeita; a reaprovação pela recusa do hook continua valendo.
    early_trust_unanswered:bool,
    /// Troca de sandbox caiu sem confirmação: antes do próximo turno o modo gravado volta a ser aplicado.
    permission_resync:bool,
    /// Quando a próxima reaplicação pode sair e quantas falharam seguidas; na terceira, o processo sobe de novo.
    permission_resync_at:f64,
    permission_resync_failures:u8,
    permission_restarting:bool,
    /// Saída nova de comando ainda não publicada: sai no Tick deste instante.
    output_due:Option<f64>,
    thinking:LiveBuffer,
    /// A vida anterior desta sessão estava no meio de um turno.
    was_working:bool,
    rpc:BTreeMap<RequestId,Rpc>,
    server_requests:Vec<(RequestId,Value)>,
    request_epochs:BTreeMap<RequestId,u64>,
    answering:BTreeSet<RequestId>,
    /// Terminal: pedidos que a conexão que caiu levou sem resolução. Sem token respondível; só seguram
    /// o aviso de "responda na TUI" até voltarem, serem resolvidos ou o turno acabar.
    lost_requests:BTreeSet<RequestId>,
    wires:BTreeMap<String,Wire>,
    policies:BTreeMap<RequestId,String>,
    last_format_request:Option<RequestId>,
    format_gate:FormatGate,
    /// Formatos tortos já mandados ao Python: falha sistemática não vira um aviso por linha.
    reported_formats:BTreeSet<String>,
    async_questions:AsyncQuestions,
    subagents:BTreeMap<String,subagents::Agent>,
    subagent_revision:u64,
    subagent_epoch:Arc<subagents::FamilyEpoch>,
    /// Terminal: respostas assíncronas reservadas na fila, na ordem em que entraram.
    reservations:Vec<Reservation>,
    skill_preparations:BTreeMap<RequestId,RuntimeCommand>,
    /// "Pular" esperando a gravação: patch → (operação, pergunta). Só responde depois de gravado.
    skips:BTreeMap<RequestId,(String,String)>,
    /// Último evento da conversa: turno calado por muito tempo é conferido no app-server.
    last_event:f64,
    /// Modo a gravar com o processo caído: (patch, operação, modo). Vale só depois de gravado; até lá a
    /// vista o leva (o patch confere contra ela) e `permission_mode` segue o salvo.
    mode_write:Option<(RequestId,String,String)>,
    /// Sem terminal: o ok do `turn/steer` só põe a entrada no buffer do turno, e o fim do turno sem a leitura
    /// apaga o buffer. A leitura chega como mensagem do usuário no turno.
    unread:Vec<Unread>,
    /// Último evento desta conversa vindo do Codex (a conferência do turno calado não conta).
    last_turn_event:f64,
    /// Ferramentas abertas no turno: espera legítima sem evento.
    open_items:BTreeSet<String>,
    /// O turno que o Hangar já mandou parar por ficar calado.
    stall_stopped:Option<String>,
    /// Mensagens do usuário que o turno já leu: a leitura pode chegar antes do ok do `turn/steer`.
    read_texts:Vec<String>,
}

fn error(message:&str) -> RuntimeError { RuntimeError::new("codex_command",message) }
pub use hangar_interaction_policy::reply::INVALID_ANSWER;
fn invalid_answer(message:&str) -> RuntimeError { RuntimeError::new(INVALID_ANSWER,message) }

/// Recusa com terminal do que só existe relançando o app-server (reinício, sandbox/permissão, troca de modo de abertura).
pub const TERMINAL_RELAUNCH:&str = "codex_terminal_relaunch";
/// Recusa com terminal do que está fora do catálogo fechado.
pub const TERMINAL_UNSUPPORTED:&str = "codex_terminal_unsupported";

fn relaunches(kind:OperationKind) -> bool {
    matches!(kind,OperationKind::Restart | OperationKind::SetPermissionMode)
}

/// O que o Codex com terminal executa pelo app-server adotado; nada de proxy de método arbitrário.
fn terminal_operation(kind:OperationKind) -> bool {
    type K = OperationKind;
    matches!(kind,K::Input | K::Steer | K::Interrupt | K::Select | K::AnswerQuestions | K::SkipQuestion | K::DispatchAsyncAnswer
        | K::Compact | K::ListModels | K::ListSkills | K::ReadRateLimits | K::ReadSettings | K::SetModel | K::SetEffort | K::SetServiceTier | K::SetMode
        | K::ReadSubagent | K::SubagentMessage | K::TerminateTerminal | K::RefreshHooks | K::CodexSlash)
}
fn string(value:&Value) -> Option<String> { value.as_str().map(str::to_owned) }
fn service_tier(value:&Value) -> Option<String> {
    if value.is_null() { Some("default".into()) }
    else { value.as_str().filter(|tier|crate::session_open::ServiceTier::NAMES.contains(tier)).map(str::to_owned) }
}
/// Os modos da tela, como em `sem_terminal.MODOS`.
const MODES:[&str;3] = ["Ask for approval","Approve for me","Full Access"];
// Recebem só nomes de `MODES`; qualquer outro texto cai no mais restrito, nunca em Full Access.
/// Um dos `MODES`, sem diferença de maiúsculas; qualquer outro texto é recusado, nunca vira Full Access.
fn known_mode(payload:&Value) -> Result<&'static str,RuntimeError> {
    let wanted = payload["mode"].as_str().unwrap_or("").trim();
    MODES.iter().find(|mode|mode.eq_ignore_ascii_case(wanted)).copied().ok_or_else(||RuntimeError::new("erro_modo_desconhecido",
        &format!("modo desconhecido: {wanted} (os modos são: {})",MODES.join(", "))))
}
fn approval(mode:&str) -> &'static str { if mode == "Full Access" { "never" } else { "on-request" } }
fn sandbox(mode:&str) -> &'static str { match mode { "Full Access"=>"danger-full-access","Approve for me"=>"workspace-write",_=>"read-only" } }
/// O mesmo sandbox no formato da `SandboxPolicy` do `thread/settings/update`.
fn sandbox_policy(mode:&str) -> &'static str { match mode { "Full Access"=>"dangerFullAccess","Approve for me"=>"workspaceWrite",_=>"readOnly" } }

/// Código do problema pelo `codexErrorInfo` (texto, ou objeto de chave única); None = sem classe própria.
/// `rateLimitExceeded` é o aperto temporário do provedor, com nova tentativa: não é a cota da conta.
fn error_class(info:&Value) -> Option<&'static str> {
    match error_info(info)? { "usageLimitExceeded"=>Some("codex_limite_uso"),"unauthorized"=>Some("codex_sem_login"),_=>None }
}
fn error_info(info:&Value) -> Option<&str> {
    info.as_str().or_else(||info.as_object().and_then(|fields|fields.keys().next()).map(String::as_str))
}
/// A janela esgotada do último retrato da cota (a cheia, senão a mais usada) e quando ela volta.
fn codex_usage_limit(rate_limits:&Value) -> UsageLimit {
    let window = ["primary","secondary"].iter().map(|key|&rate_limits[key]).filter(|w|w.is_object())
        .max_by(|a,b|a["usedPercent"].as_f64().unwrap_or(0.0).total_cmp(&b["usedPercent"].as_f64().unwrap_or(0.0)));
    let name = match window.and_then(|w|w["windowDurationMins"].as_u64()) { Some(300)=>"five_hour".into(),Some(10080)=>"seven_day".into(),
        Some(minutes)=>format!("{minutes}m"),None=>"unknown".into() };
    UsageLimit { window:name,resets_at:window.and_then(|w|w["resetsAt"].as_f64()) }
}
/// `item/agentMessage/delta` → `item_agentmessage_delta` (o diário aceita `[a-z0-9_]{1,64}`).
fn decode_code(method:&str) -> String {
    method.chars().map(|c|if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).take(64).collect()
}

/// Texto de entrada da pessoa: a lista que o `prepare_prompt` montou, ou só o texto.
fn input_of(payload:&Value,text:&str) -> Vec<Value> {
    payload["input"].as_array().cloned().unwrap_or_else(||vec![json!({"type":"text","text":text})])
}

/// Rodadas da página da retomada: cobre o turno em curso e as filhas recentes sem trazer o histórico.
pub const RESUME_PAGE:u32 = 20;
/// Espera crescente da assinatura enquanto a thread não tem rollout, a mesma do adapter Python.
const SUBSCRIBE_RETRY_BASE:f64 = 1.0;
const SUBSCRIBE_RETRY_MAX:f64 = 10.0;

/// Teto do turno numa sessão terminal não assinada, o `UNSUBSCRIBED_TURN_TTL` do adapter Python.
const UNSUBSCRIBED_TURN_TTL:f64 = 300.0;

/// Turno sem nenhum evento por este tempo é conferido por `thread/read`: um `turn/completed` perdido com a
/// conexão viva deixava a sessão trabalhando para sempre (o Python destravava pelo marcador do hook).
const TURN_PROBE_AFTER:f64 = 60.0;
/// Turno sem evento nenhum, sem ferramenta nem pedido em aberto: o Codex já desiste sozinho do stream calado
/// (`stream_idle_timeout`) e avisa; passado isto sem nada, o turno travou e sai pelo Parar.
const TURN_STALL_AFTER:f64 = 360.0;

/// Thread sem turno ainda não tem rollout: o `resume` a recusa até o primeiro turno gravar o arquivo.
fn missing_rollout(message:&str) -> bool { message.contains("no rollout found") }

const UNPROVEN_THREAD:&str = "o Codex respondeu sem comprovar a conversa pedida";
/// Texto do Codex quando o conteúdo de um plugin mudou depois da aprovação (`plugin_trust.rs`).
const HOOK_APPROVAL_REQUIRED:&str = "hook approval required";
/// O mesmo rabo de saída que o `bash-output` do Claude mostra.
const OUTPUT_TAIL:usize = 16_000;
/// O mesmo passo em que o feed junta os eventos.
const OUTPUT_EVERY:f64 = 0.15;

struct RunningCommand { turn:String, process:String, command:String, started_at:f64, tail:String }

/// Entrada que o `turn/steer` pôs no buffer do turno e o Codex ainda não leu.
struct Unread { operation_id:String, text:String }

/// O texto que um `turn/steer` mandou, como o Codex o devolve na mensagem do usuário.
fn steer_text(params:&Value) -> String {
    params["input"].as_array().into_iter().flatten().filter(|block|block["type"] == "text").filter_map(|block|block["text"].as_str()).collect()
}

fn user_text(content:&[wire::UserInput]) -> String {
    content.iter().filter_map(|block|match block { wire::UserInput::Text { text }=>Some(text.as_str()),_=>None }).collect()
}

/// Falhas seguidas de um hook: a primeira vai à conversa, as outras só somam até ele passar ou o turno acabar.
struct HookStreak { notice:&'static str, detail:String, count:u32 }

/// Pasta do plugin no cache (`…/cache/<marketplace>/<plugin>/…`) ou o caminho inteiro do `hooks.json`.
fn hook_streak_prefix(run:&wire::HookRunSummary) -> String {
    format!("{}\u{0}{}\u{0}",run.source_path.as_deref().unwrap_or(""),run.event_name)
}

fn hook_origin(source:&str) -> String {
    let normalized = source.replace('\\',"/");
    let parts:Vec<_> = normalized.split('/').collect();
    parts.iter().position(|part|*part == "cache").and_then(|index|parts.get(index+2)).map_or_else(||source.to_owned(),|plugin|(*plugin).to_owned())
}

fn retry_problem(problem:Option<&str>) -> bool { matches!(problem,Some("codex_sem_conexao" | "codex_limite_uso")) }
/// Problemas do turno: somem quando a resposta chega ou um item novo do turno começa, como no Python.
fn turn_problem(problem:Option<&str>) -> bool {
    matches!(problem,Some("codex_sem_conexao" | "codex_limite_uso" | "codex_sem_login" | "headless_turno_erro" | "codex_prompt_bloqueado"))
}
/// Detalhe do erro do turno: o `additionalDetails` pode ser a página HTML do provedor; só a primeira linha serve.
fn error_detail(error:&wire::TurnError) -> Option<String> {
    let text = error.additional_details.as_deref().filter(|d|!d.trim().is_empty()).unwrap_or(&error.message).trim();
    Some(text.lines().next().unwrap_or("").chars().take(300).collect::<String>()).filter(|d|!d.is_empty())
}

/// Pedido do servidor guardado cru (vai ao snapshot como veio), lido pelo tipo na hora de mostrar.
fn decoded(request:&Value) -> wire::ServerRequest {
    wire::ServerRequest::decode(request["method"].as_str().unwrap_or(""),&request["params"]).unwrap_or(wire::ServerRequest::Unknown)
}

/// Só os campos que mudam o estado, lidos crus quando a notificação de ciclo de vida não decodifica.
fn lifecycle_from_raw(method:&str,params:&Value) -> Option<wire::ServerNotification> {
    let text = |value:&Value|value.as_str().unwrap_or("").to_owned();
    let turn = || wire::Turn { id:text(&params["turn"]["id"]),status:text(&params["turn"]["status"]),
        error:wire::TurnError::deserialize(&params["turn"]["error"]).ok() };
    Some(match method {
        "turn/started" => wire::ServerNotification::TurnStarted(wire::TurnStartedNotification { turn:turn(),..Default::default() }),
        "turn/completed" => wire::ServerNotification::TurnCompleted(wire::TurnCompletedNotification { turn:turn(),..Default::default() }),
        "thread/status/changed" => wire::ServerNotification::ThreadStatusChanged(wire::ThreadStatusChangedNotification {
            status:match params["status"]["type"].as_str() { Some("active") => wire::ThreadStatus::Active, Some("idle") => wire::ThreadStatus::Idle, _ => wire::ThreadStatus::Unknown },
            ..Default::default() }),
        _ => return None,
    })
}

/// Comando, pasta e motivo do pedido de aprovação; fora do formato saem da linha crua, e comando que não é texto fica None.
fn command_approval(request:&Value) -> (Option<String>,Option<String>,Option<String>) {
    let raw = |key:&str|request["params"][key].as_str().map(str::to_owned);
    let (command,cwd,reason) = match decoded(request) {
        wire::ServerRequest::CommandExecutionApproval(p) => (p.command,p.cwd,p.reason),
        _ => (raw("command"),raw("cwd"),raw("reason")),
    };
    // Comando em branco não diz o que vai rodar: tratado como ilegível.
    (command.filter(|c|!c.trim().is_empty()),cwd,reason)
}

/// "Sempre permitir" um comando que ninguém leu liberaria qualquer coisa pelo resto da sessão.
fn unreadable_command(request:&Value) -> bool {
    request["method"] == "item/commandExecution/requestApproval" && command_approval(request).0.is_none()
}

const ELICITATION:&str = "mcpServer/elicitation/request";

fn is_url_elicitation(request:&Value) -> bool { request["method"] == ELICITATION && request["params"]["mode"] == "url" }

/// Pedidos que viram cartão de opções (permitir/negar); o resto é pergunta nativa ou resposta automática.
fn is_card(request:&Value) -> bool {
    matches!(request["method"].as_str(),Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval" | "item/permissions/requestApproval"))
        || is_url_elicitation(request)
}

enum FieldKind { Choice(Vec<(String,Value)>), Bool, Number(bool), Text }
struct Field { id:String, header:String, question:String, kind:FieldKind }

/// Campos do formulário MCP; `None` quando o pedido não é um formulário ou alguma propriedade foge do que a tela mostra.
fn form_fields(request:&Value) -> Option<Vec<Field>> {
    if request["method"] != ELICITATION || is_url_elicitation(request) { return None; }
    let properties = request["params"]["requestedSchema"]["properties"].as_object().filter(|p|!p.is_empty())?;
    let message = request["params"]["message"].as_str().unwrap_or("");
    properties.iter().map(|(id,prop)| {
        let label = |value:&Value|value.as_str().map_or_else(||value.to_string(),str::to_owned);
        let choices:Vec<(String,Value)> = if let Some(values) = prop["enum"].as_array() {
            values.iter().map(|v|(label(v),v.clone())).collect()
        } else if let Some(options) = prop["oneOf"].as_array() {
            options.iter().filter_map(|o|o.get("const").map(|c|(o["title"].as_str().map_or_else(||label(c),str::to_owned),c.clone()))).collect()
        } else { Vec::new() };
        let kind = if !choices.is_empty() { FieldKind::Choice(choices) } else { match prop["type"].as_str()? {
            "boolean" => FieldKind::Bool, "string" => FieldKind::Text,
            "integer" => FieldKind::Number(true), "number" => FieldKind::Number(false), _ => return None } };
        Some(Field { id:id.clone(),header:prop["title"].as_str().unwrap_or(id).into(),
            question:prop["description"].as_str().unwrap_or(message).into(),kind })
    }).collect()
}

fn field_question(field:&Field) -> Value {
    let option = |label:&str|json!({"label":label,"description":""});
    let options:Vec<Value> = match &field.kind {
        FieldKind::Choice(choices) => choices.iter().map(|(label,_)|option(label)).collect(),
        FieldKind::Bool => vec![option("sim"),option("não")],
        _ => Vec::new(),
    };
    json!({"id":field.id,"header":field.header,"question":field.question,"multiSelect":false,
        "isOther":matches!(field.kind,FieldKind::Text | FieldKind::Number(_)),"isSecret":false,"options":options})
}

/// Resposta já validada (`question_response`) → `content` do formulário, com número e booleano de volta ao tipo.
fn form_content(fields:&[Field],response:&Value) -> Result<Value,RuntimeError> {
    let mut content = serde_json::Map::new();
    for field in fields {
        let text = response["answers"][&field.id]["answers"][0].as_str().ok_or_else(||invalid_answer("responda a todas as perguntas"))?;
        let value = match &field.kind {
            FieldKind::Choice(choices) => choices.iter().find(|(label,_)|label == text).map(|(_,v)|v.clone()).ok_or_else(||invalid_answer("opção inválida"))?,
            FieldKind::Bool => json!(text == "sim"),
            FieldKind::Number(true) => json!(text.trim().parse::<i64>().map_err(|_|invalid_answer("informe um número inteiro"))?),
            FieldKind::Number(false) => json!(text.trim().parse::<f64>().ok().filter(|n|n.is_finite()).ok_or_else(||invalid_answer("informe um número"))?),
            FieldKind::Text => json!(text),
        };
        content.insert(field.id.clone(),value);
    }
    Ok(Value::Object(content))
}

/// Texto do cartão de permissões: o que pede (leitura, escrita, rede) e o motivo.
fn permissions_text(request:&Value) -> String {
    let params = &request["params"];
    let list = |key:&str|params["permissions"]["fileSystem"][key].as_array().map(|items|items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).filter(|l|!l.is_empty());
    let mut parts = Vec::new();
    if let Some(read) = list("read") { parts.push(format!("leitura de {read}")); }
    if let Some(write) = list("write") { parts.push(format!("escrita em {write}")); }
    if params["permissions"]["network"]["enabled"] == true { parts.push("rede".into()); }
    let what = if parts.is_empty() { "acesso extra".into() } else { parts.join("; ") };
    let reason = params["reason"].as_str().map_or(String::new(),|r|format!(" {r}"));
    format!("Permitir {what}?{reason}")
}

fn unsupported_notice(request:&Value) -> Option<String> {
    let method = request["method"].as_str()?;
    if matches!(method,"item/commandExecution/requestApproval" | "item/fileChange/requestApproval" | "item/tool/requestUserInput"
        | "item/permissions/requestApproval" | ELICITATION | "currentTime/read") { return None; }
    Some(format!("O Codex pediu `{method}`, que a sessão sem terminal não atende; o pedido foi recusado."))
}

impl Engine {
    /// Abertura pelo ator: sidecar sem terminal com modo desconhecido recusa antes do motor existir.
    pub fn new_checked(metadata:Value,generation:u64,clock:ClockSample) -> Result<Self,RuntimeError> {
        if metadata["headless"] != false { super::codex_launch::stored_mode(&metadata)?; }
        Ok(Self::new(metadata,generation,clock))
    }

    pub fn new(metadata:Value,generation:u64,clock:ClockSample) -> Self {
        let mut async_questions = AsyncQuestions { during_load:Some(Vec::new()),..AsyncQuestions::default() };
        if let Some(skipped) = metadata["skipped_async_questions"].as_array() {
            async_questions.skipped = skipped.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            async_questions.resolved = async_questions.skipped.clone();
        }
        if let Some(pending) = metadata["async_questions"].as_array() {
            async_questions.pending = pending.iter().filter_map(|pair|
                Some((pair.get(0)?.as_str()?.to_owned(),pair.get(1)?.clone()))).collect();
            async_questions.seen = metadata["async_seen"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            async_questions.resolved.extend(metadata["async_resolved"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
            async_questions.local_answers = metadata["async_local_answers"].as_object().into_iter().flatten()
                .filter_map(|(id,text)|Some((id.clone(),text.as_str()?.to_owned()))).collect();
            async_questions.echoes = metadata["async_echoes"].as_object().into_iter().flatten()
                .filter_map(|(text,count)|Some((text.clone(),usize::try_from(count.as_u64()?).ok()?))).collect();
            async_questions.during_load = metadata["async_during_load"].as_array().cloned();
            async_questions.seeded = metadata["async_seeded"] == true;
        }
        let (saved_agents,subagent_revision) = subagents::restored_agents(&metadata["subagents_saved"]);
        let headless = metadata["headless"] != false;
        let subscribed = !headless && metadata["subscribed"] == true;
        Self { interactions:None,generation,clock,counter:metadata["runtime_counter"].as_u64().unwrap_or(0),headless,
            alive:true,initialized:metadata["initialized"] == true,ready:if headless { metadata["ready"] == true } else { subscribed },
            connected:!headless && metadata["connected"] == true,subscribed,turn_known:if headless { metadata["ready"] == true } else { metadata["connected"] == true },subscribe_due:None,subscribe_wait:SUBSCRIBE_RETRY_BASE,subscribe_warned:false,in_progress_since:None,
            rollout_path:string(&metadata["rollout_path"]),reconnect:false,fresh_process:false,
            thread_id:metadata["thread_id"].as_str().unwrap_or("").into(),turn_id:None,in_progress:false,
            state:StateEvent { session:metadata["name"].as_str().unwrap_or("").into(),state:"idle".into(),headless,
                status_line:string(&metadata["status_line"]),..StateEvent::default() },state_revision:metadata["state_revision"].as_u64().unwrap_or(0),settings_revision:metadata["settings_revision"].as_u64().unwrap_or(0),
            model:string(&metadata["model"]),effort:string(&metadata["effort"]),
            // Transferida sem modo gravado: o `previous_non_plan` da transferência diz se ela veio em plan (como o Python ao assinar).
            mode:string(&metadata["mode"]).or_else(||metadata["transfer_id"].as_str().filter(|id|!id.is_empty())
                .map(|_|if metadata["previous_non_plan"].as_str().is_some_and(|p|!p.is_empty()) { "plan".into() } else { "default".into() })),
            service_tier:metadata.get("service_tier").and_then(service_tier),service_tier_pending:None,
            // Com terminal o sidecar guarda a abertura, não o modo de agora. Sem terminal, o desconhecido
            // já foi recusado no `new_checked`; em nenhum dos dois vira Full Access.
            permission_mode:headless.then(||super::codex_launch::stored_mode(&metadata).ok()).flatten().map(Into::into),token_usage:Value::Null,rate_limits:Value::Null,usage_limited:false,
            preview:LiveBuffer::default(),response_started:false,first_response_start:None,compacting:false,
            running_commands:BTreeMap::new(),hook_streaks:BTreeMap::new(),notices_seen:BTreeSet::new(),hook_trust_settled:false,early_trust_unanswered:false,permission_resync:false,permission_resync_at:0.0,permission_resync_failures:0,permission_restarting:false,output_due:None,thinking:LiveBuffer::default(),was_working:metadata["in_progress"] == true,
            rpc:BTreeMap::new(),server_requests:Vec::new(),
            request_epochs:BTreeMap::new(),answering:BTreeSet::new(),lost_requests:BTreeSet::new(),wires:BTreeMap::new(),policies:BTreeMap::new(),last_format_request:None,format_gate:FormatGate::default(),reported_formats:BTreeSet::new(),async_questions,subagents:saved_agents,subagent_revision,subagent_epoch:Arc::new(subagents::FamilyEpoch::default()),reservations:Vec::new(),skill_preparations:BTreeMap::new(),skips:BTreeMap::new(),last_event:clock.monotonic_s,mode_write:None,
            unread:Vec::new(),last_turn_event:clock.monotonic_s,open_items:BTreeSet::new(),stall_stopped:None,read_texts:Vec::new(),metadata }
    }

    pub fn view(&self) -> Value {
        let mut state = self.shown_state();
        self.stamp_shown(&mut state);
        serde_json::to_value(state).unwrap()
    }

    /// O app só responde com o ID do cartão que viu: ele sai daqui, com o mesmo alvo, conteúdo e época que a resposta confere.
    // ponytail: o alvo respondido não é encerrado no store; a resposta já recusa ID de pedido que saiu.
    fn stamp_shown(&self,state:&mut StateEvent) {
        if state.options.is_none() && state.codex_question.is_none() { return; }
        // Cartão exibido sem store, sem thread ou sem o pedido que o originou não tem como ser respondido.
        let store = self.interactions.as_ref().filter(|_|!self.thread_id.is_empty()).ok_or(InteractionError::Unavailable);
        let binding = |key:&String|InteractionBinding { key:key.clone(),conversation:self.thread_id.clone(),generation:self.generation };
        let request = |kind,wanted:&dyn Fn(&Value)->bool| -> Result<String,InteractionError> {
            let (key,store) = store?;
            let (id,request) = self.server_requests.iter().find(|(_,r)|wanted(r)).ok_or(InteractionError::Unavailable)?;
            let thread = request["params"]["threadId"].as_str().filter(|t|!t.is_empty()).ok_or(InteractionError::Unavailable)?;
            let revision = self.request_epochs.get(id).ok_or(InteractionError::Unavailable)?.to_string();
            store.observe_revision(&binding(key),&native_target(kind,thread,&json!(id)),Some(request.clone()),Some(revision))?.ok_or(InteractionError::Unavailable)
        };
        if state.options.is_some() {
            match request(InteractionKind::Approval,&is_card) {
                Ok(id) => state.interaction_id = Some(id),
                Err(error) => { crate::interactions::mark_unidentified(state,error); state.options = None; state.interaction_id = None; }
            }
        }
        if state.codex_question.is_some() {
            let id = if self.blocking_question().is_some() {
                request(InteractionKind::Question,&|r|r["method"] == "item/tool/requestUserInput" || form_fields(r).is_some())
            } else {
                store.and_then(|(key,store)| {
                    let (id,question) = self.shown_async().ok_or(InteractionError::Unavailable)?;
                    store.observe(&binding(key),&native_target(InteractionKind::Question,&self.thread_id,&json!(id)),Some(question.clone()))?
                        .ok_or(InteractionError::Unavailable)
                })
            };
            match (id,state.codex_question.as_mut()) {
                (Ok(id),Some(form)) => { form.insert("interaction_id".into(),json!(id)); }
                (Err(error),_) => { crate::interactions::mark_unidentified(state,error); state.codex_question = None; }
                (Ok(_),None) => {}
            }
        }
    }

    fn shown_state(&self) -> StateEvent {
        let mut state = self.state.clone();
        let question = self.blocking_question().or_else(||self.shown_async().map(|(_,q)|q.clone()));
        let pending_approval = self.server_requests.iter().find(|(_,r)|is_card(r));
        state.state = if !self.alive { "dead" } else if self.blocking_question().is_some() || pending_approval.is_some()
            || question.is_some() && !self.in_progress { "awaiting_input" } else if self.in_progress { "working" } else { "idle" }.into();
        state.codex_question = question.and_then(|q|q.as_object().cloned());
        state.codex_mode = self.mode.clone();
        state.codex_service_tier = self.service_tier.clone();
        state.codex_subagents = Some(self.published_subagents());
        state.codex_commands = self.running_commands.iter().map(|(id,command)|hangar_api::state::CodexCommand { id:id.clone(),
            process_id:command.process.clone(),command:command.command.clone(),started_at:command.started_at,
            background:self.turn_id.as_deref() != Some(command.turn.as_str()) }).collect();
        state.label = self.compacting.then(||"Compactando…".into());
        state.question = None; state.options = None;
        // Pedido que só a TUI atende (ou que a conexão que caiu levou) segura a fila: a sessão não pode
        // parecer ociosa enquanto ele espera.
        if !self.headless && self.alive && pending_approval.is_none() && self.blocking_question().is_none() && state.codex_question.is_none()
            && (!self.server_requests.is_empty() || !self.lost_requests.is_empty()) {
            state.state = "awaiting_input".into();
            state.question = Some("O Codex pediu algo que só o terminal responde; responda na TUI.".into());
            return state;
        }
        if let Some((_,request)) = pending_approval {
            let place = |path:Option<String>|path.map_or(String::new(),|p|format!(" em {p}"));
            // Fora do formato os detalhes saem da linha crua: aprovar às cegas não é opção.
            let raw = |key:&str|request["params"][key].as_str().map(str::to_owned);
            let method = request["method"].as_str().unwrap_or("");
            if method == "item/permissions/requestApproval" {
                state.question = Some(permissions_text(request));
                state.options = Some(["Permitir neste turno","Permitir na sessão","Negar"].map(String::from).to_vec());
                return state;
            }
            if method == ELICITATION {
                let p = &request["params"];
                state.question = Some(format!("{} pede para abrir {}: {}",p["serverName"].as_str().unwrap_or("Um servidor MCP"),
                    p["url"].as_str().unwrap_or(""),p["message"].as_str().unwrap_or("")));
                state.options = Some(["Concluí","Cancelar"].map(String::from).to_vec());
                return state;
            }
            let (target,reason) = if request["method"] == "item/fileChange/requestApproval" {
                let (root,reason) = match decoded(request) {
                    wire::ServerRequest::FileChangeApproval(p) => (p.grant_root,p.reason),
                    _ => (raw("grantRoot"),raw("reason")),
                };
                (format!("Editar arquivos{}",place(root)),reason)
            } else {
                let (command,cwd,reason) = command_approval(request);
                let action = command.map_or_else(||"Rodar um comando que o Hangar não conseguiu ler".into(),|c|format!("Rodar `{c}`"));
                (format!("{action}{}",place(cwd)),reason)
            };
            state.question = Some(format!("{target}?{}",reason.map_or(String::new(),|r|format!(" {r}"))));
            let mut options = vec!["Permitir".into(),"Negar".into()];
            if !unreadable_command(request) { options.push("Sempre permitir".into()); }
            state.options = Some(options);
        }
        state
    }

    /// Pergunta assíncrona sem resposta registrada: a reservada na fila já foi respondida pela pessoa.
    fn shown_async(&self) -> Option<&(String,Value)> {
        self.async_questions.pending.iter().find(|(id,_)|!self.answer_queued(id))
    }

    /// Resposta a caminho na fila. A incerta (pode ter saído ou não) não conta: o cartão volta, e responder
    /// de novo recebe o incerto que manda conferir, em vez de a pergunta sumir calada.
    fn answer_queued(&self,request_id:&str) -> bool {
        self.reservations.iter().any(|r|r.reservation.request_id == request_id && r.state != ReservationState::Uncertain)
    }

    /// A ferramenta em uso para a linha da lista: o comando mais novo do turno; o que sobra de outro turno roda ao fundo.
    pub fn current_tool(&self) -> Option<hangar_transcript::current_tool::CurrentTool> {
        let turn = self.turn_id.as_deref().filter(|_|self.in_progress)?;
        let command = self.running_commands.values().filter(|command|command.turn == turn)
            .max_by(|a,b|a.started_at.total_cmp(&b.started_at))?;
        Some(hangar_transcript::current_tool::current_tool("Bash",&json!({"command":command.command})))
    }

    pub fn control_view(&self) -> Value {
        json!({"alive":self.alive,"initialized":self.initialized,"ready":self.ready,"in_progress":self.in_progress,
            "headless":self.headless,"connected":self.connected,"subscribed":self.subscribed,"rollout_path":self.rollout_path,
            "thread_id":self.thread_id,"turn_id":self.turn_id,"model":self.model,"effort":self.effort,"mode":self.mode,"service_tier":self.service_tier,
            "permission_mode":self.mode_write.as_ref().map(|(_,_,mode)|mode.clone()).or(self.permission_mode.clone()),
            "permission_mode_saved":self.permission_mode,"token_usage":self.token_usage,"rate_limits":self.rate_limits,
            "runtime_counter":self.counter,"state_revision":self.state_revision,"settings_revision":self.settings_revision,"deliverable":self.deliverable(),"pending":self.server_requests.iter()
                .map(|(id,request)|json!({"request_id":id,"request":request})).collect::<Vec<_>>(),
            "async_questions":self.async_questions.pending,"async_local_answers":self.async_questions.local_answers,
            "async_seen":self.async_questions.seen,"async_resolved":self.async_questions.resolved,
            "async_echoes":self.async_questions.echoes,"async_during_load":self.async_questions.during_load,
            "async_seeded":self.async_questions.seeded,"skipped_async_questions":self.async_questions.skipped,
            "pending_questions":self.async_questions.pending.iter().filter(|(id,_)|!self.answer_queued(id)).count(),
            "subagents":self.subagent_views(),"subagents_saved":self.subagents,"subagent_states":self.subagent_states()})
    }

    /// Segundos sem evento da conversa, só com nada em aberto: turno, pedido, pergunta, comando de pé,
    /// resposta reservada na fila ou envio a caminho. `None`: algo segura a sessão acordada.
    pub fn park_idle(&self,now:f64) -> Option<f64> {
        let open = !self.alive || self.in_progress || self.compacting || !self.server_requests.is_empty() || !self.lost_requests.is_empty()
            || !self.async_questions.pending.is_empty() || !self.running_commands.is_empty() || !self.reservations.is_empty()
            || !self.skill_preparations.is_empty() || self.mode_write.is_some()
            || self.rpc.values().any(|rpc|matches!(rpc.method.as_str(),"turn/start" | "turn/steer" | "thread/compact/start"));
        (!open).then(||now - self.last_event)
    }

    fn blocking_question(&self) -> Option<Value> {
        let (id,request) = self.server_requests.iter().find(|(_,r)|r["method"] == "item/tool/requestUserInput" || form_fields(r).is_some())?;
        Self::question_for(id,request)
    }

    fn question_for(id:&RequestId,request:&Value) -> Option<Value> {
        if let Some(fields) = form_fields(request) {
            return Some(json!({"provider":"codex","request_id":id,"questions":fields.iter().map(field_question).collect::<Vec<_>>()}));
        }
        let raw = request["params"]["questions"].as_array()?;
        let questions:Vec<_> = match decoded(request) {
            wire::ServerRequest::ToolRequestUserInput(params) => params.questions.into_iter().map(|q|json!({
                "id":q.id,"header":q.header,"question":q.question,"multiSelect":false,
                "isOther":q.is_other.unwrap_or(false),"isSecret":q.is_secret.unwrap_or(false),
                "options":q.options.unwrap_or_default()})).collect(),
            // Fora do formato a pergunta é lida crua, para não sumir da tela e travar a sessão.
            _ => raw.iter().map(|q|json!({
                "id":q["id"],"header":q["header"],"question":q["question"],"multiSelect":false,
                "isOther":q["isOther"].as_bool().unwrap_or(false),"isSecret":q["isSecret"].as_bool().unwrap_or(false),
                "options":q.get("options").cloned().unwrap_or_else(||json!([]))})).collect(),
        };
        Some(json!({"provider":"codex","request_id":id,"questions":questions}))
    }

    /// Terminal envia conectado, antes de assinar: o rollout que a assinatura exige nasce desse primeiro turno.
    fn sendable(&self) -> bool { if self.headless { self.ready } else { self.initialized && self.connected && self.turn_known && !self.thread_id.is_empty() } }

    /// Pergunta assíncrona não segura mensagem comum: ela vira turno novo, como no Python.
    pub(super) fn deliverable(&self) -> bool { self.async_dispatch_ready() }

    pub(super) fn headless(&self) -> bool { self.headless }

    /// A prova de entrega do Codex é o rollout: sem o caminho dele, nada prova nem desmente a entrada.
    pub(super) fn rollout_known(&self) -> bool { self.rollout_path.as_deref().is_some_and(|path|!path.is_empty()) }

    /// O `conversation` da vista, para quem só precisa dele.
    pub(super) fn conversation(&self) -> &str { &self.thread_id }

    /// Tudo o que segura um turno novo, menos as perguntas assíncronas: a resposta reservada de uma
    /// delas não pode esperar a si mesma.
    fn async_dispatch_ready(&self) -> bool {
        !self.in_progress && self.async_transport_ready()
    }

    fn async_transport_ready(&self) -> bool {
        // Com a troca de sandbox pendente ou incerta, o turno sairia com a aprovação de um modo e o sandbox de outro.
        self.alive && self.sendable() && self.server_requests.is_empty() && self.lost_requests.is_empty() && self.skill_preparations.is_empty()
            && !self.permission_resync && !self.permission_restarting
            && !self.rpc.values().any(|rpc|rpc.params["threadId"] == self.thread_id && matches!(rpc.method.as_str(),"turn/start" | "turn/steer" | "thread/compact/start")
                || rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "skill_lookup"
                    || !rpc.timed_out && matches!(next["kind"].as_str(),Some("permission_live" | "permission_resync"))))
    }

    fn async_answer_ready(&self, reservation: &ReservedAsyncAnswer) -> bool {
        self.async_transport_ready() && (!self.in_progress || reservation.steer_turn.as_ref()
            .is_some_and(|turn| self.turn_id.as_ref() == Some(turn)))
    }

    fn async_pending(&self,request_id:&str) -> bool { self.async_questions.pending.iter().any(|(id,_)|id == request_id) }

    /// Só a primeira reserva apta, pela ordem da fila; o ator a manda antes da mensagem comum.
    pub fn ready_async_answer_entry(&self) -> Option<String> {
        if self.headless { return None; }
        self.reservations.iter().find(|r|matches!(r.state, ReservationState::Reserved | ReservationState::Waiting)
            && (r.state != ReservationState::Waiting || !self.in_progress) && self.async_pending(&r.reservation.request_id)
            && self.async_answer_ready(&r.reservation))
            .map(|r|r.reservation.entry_id.clone())
    }

    /// Comando que a fila guarda junto da entrada reservada; o ator o devolve tal qual ao reivindicá-la.
    pub fn async_answer_command(reservation:&ReservedAsyncAnswer,thread_id:&str,generation:u64) -> RuntimeCommand {
        let mut payload = serde_json::to_value(reservation).unwrap_or_default();
        payload["thread_id"] = json!(thread_id); payload["generation"] = json!(generation);
        RuntimeCommand { operation_id:reservation.operation_id.clone(),kind:OperationKind::DispatchAsyncAnswer,payload }
    }

    /// Resultado da gravação da reserva: sem ela gravada, a reserva some e a pergunta segue aberta.
    pub fn settle_async_answer(&mut self,entry_id:&str,reserved:bool) -> Vec<Effect> {
        let Some(index) = self.reservations.iter().position(|r|r.reservation.entry_id == entry_id && r.state == ReservationState::Reserving) else { return Vec::new() };
        if reserved { self.reservations[index].state = ReservationState::Reserved; vec![Effect::WakeQueue] }
        else { self.reservations.remove(index); Vec::new() }
    }

    /// Gravação da reserva sem desfecho conhecido: não sai nesta vida; a repetição recebe a mesma entrada.
    pub fn uncertain_async_answer(&mut self,entry_id:&str) {
        if let Some(r) = self.reservations.iter_mut().find(|r|r.reservation.entry_id == entry_id && r.state == ReservationState::Reserving) {
            r.state = ReservationState::Uncertain;
        }
    }

    /// Retomada: a reserva volta do estado da operação persistida. Só a nunca despachada (ou devolvida
    /// sem escrita) pode sair; a que pode ter sido escrita fica incerta, e a aceita fecha a pergunta.
    pub fn restore_async_answer(&mut self,reservation:ReservedAsyncAnswer,thread_id:&str,status:Status,written:bool) {
        if self.headless || thread_id != self.thread_id || self.reservations.iter().any(|r|r.reservation.request_id == reservation.request_id) { return; }
        let state = match status {
            Status::Prepared if !written => ReservationState::Reserved,
            Status::Deferred => ReservationState::Reserved,
            Status::Prepared | Status::Dispatching | Status::Unknown => ReservationState::Uncertain,
            Status::Accepted | Status::Confirmed => { self.async_questions.record_answer(&reservation.request_id,&reservation.text); return; }
            Status::Rejected => return,
        };
        self.reservations.push(Reservation { reservation,state });
    }

    fn set_reservation(&mut self,entry_id:&str,state:ReservationState) {
        if let Some(r) = self.reservations.iter_mut().find(|r|r.reservation.entry_id == entry_id) { r.state = state; }
    }

    /// Protocolo ou recibo comprovou a entrada: a pergunta respondida sai, e só ela.
    fn finish_reservation(&mut self,entry_id:&str) {
        if let Some(index) = self.reservations.iter().position(|r|r.reservation.entry_id == entry_id) {
            let done = self.reservations.remove(index).reservation;
            self.async_questions.record_answer(&done.request_id,&done.text);
        }
    }

    fn idle(&self) -> bool {
        self.deliverable()
            && self.rpc.values().all(idle_rpc)
            && self.answering.is_empty()
            && self.async_questions.pending.is_empty()
    }

    /// Por que a compactação espera, na ordem de `idle`: o código vai ao diário e a frase à tela.
    /// Uma condição nova em `idle` sem frase aqui cai em `codex_compact_busy`.
    fn compact_blocker(&self) -> RuntimeError {
        let refuse = |code:&str,message:&str| RuntimeError::new(code,message);
        // Com terminal não há Recarregar: o servidor recusa o reinício.
        let restart = if self.headless { "recarregue a sessão" } else { "feche e reabra a sessão" };
        if !self.alive { return refuse("codex_compact_not_alive",&format!("O Codex não está de pé; {restart} antes de compactar.")); }
        // Pedido aberto vem antes do turno: o turno só anda quando a pessoa responde.
        if !self.server_requests.is_empty() { return refuse("codex_compact_request_open","Responda à pergunta ou à permissão aberta antes de compactar."); }
        if self.in_progress { return refuse("codex_compact_turn_running","Espere o Codex terminar o turno antes de compactar."); }
        if !self.headless && !self.subscribed {
            return refuse("codex_compact_unsubscribed","O Hangar ainda não acompanha esta conversa no Codex; tente de novo em instantes.");
        }
        if !self.sendable() { return refuse("codex_compact_not_ready","O Codex ainda está abrindo a conversa; tente de novo em instantes."); }
        if !self.lost_requests.is_empty() {
            return refuse("codex_compact_request_lost",&format!("Um pedido do Codex ficou sem resposta registrada; {restart} antes de compactar."));
        }
        if self.shown_async().is_some() { return refuse("codex_compact_async_question","Responda à pergunta do Codex antes de compactar."); }
        if !self.async_questions.pending.is_empty() {
            return refuse("codex_compact_async_answer",&format!("A resposta a uma pergunta do Codex ainda não foi confirmada; tente de novo em instantes ou {restart}."));
        }
        if !self.answering.is_empty() { return refuse("codex_compact_answering","Uma resposta ainda está sendo entregue ao Codex; tente de novo em instantes."); }
        if !self.skill_preparations.is_empty() { return refuse("codex_compact_skill_preparing","O Codex ainda está preparando uma skill; tente de novo em instantes."); }
        if self.permission_resync || self.permission_restarting {
            return refuse("codex_compact_permission_change","A troca de permissão ainda não terminou; tente de novo em instantes.");
        }
        if let Some(rpc) = self.rpc.values().find(|rpc|!idle_rpc(rpc)) {
            let late = if rpc.timed_out { " há mais de 30 s" } else { "" };
            return refuse("codex_compact_rpc_pending",&format!("O Codex não respondeu a {}{late}; tente de novo em instantes ou {restart}.",rpc.method));
        }
        refuse("codex_compact_busy","Espere o Codex terminar e responda às perguntas antes de compactar.")
    }

    pub fn forget_policy(&mut self,request_id:&RequestId) {
        // Pedido de status que falhou não pode barrar o próximo igual.
        if self.policies.remove(request_id).as_deref() == Some("format_status") { self.format_gate.reset(); }
    }

    fn policy(&mut self,kind:&str,payload:Value,effects:&mut Vec<Effect>) -> RequestId {
        self.counter += 1;
        let request_id = RequestId::String(format!("policy:{}:{}",self.generation,self.counter));
        self.policies.insert(request_id.clone(),kind.into());
        if kind == "format_status" { self.last_format_request = Some(request_id.clone()); }
        effects.push(Effect::Policy { kind:kind.into(),request_id:request_id.clone(),payload });
        request_id
    }

    fn changed(&mut self,effects:&mut Vec<Effect>,format:bool) {
        effects.push(Effect::StateChanged);
        if !format { return; }
        let payload = json!({"model":self.model,"effort":self.effort,"token_usage":self.token_usage,"rate_limits":self.rate_limits});
        if self.format_gate.due(&payload,self.clock.monotonic_s) { self.policy("format_status",payload,effects); }
    }

    /// Resposta lida pelo tipo sem copiar a linha; fora do formato vai ao diário e segue com o padrão.
    fn decode_reply<T:for<'de> Deserialize<'de> + Default>(&mut self,method:&str,result:&Value,effects:&mut Vec<Effect>) -> T {
        self.decode_checked(method,result,effects).unwrap_or_default()
    }

    /// Como `decode_reply`, para quem não pode tomar o padrão por resposta (a falta de rodada não é "nenhum turno").
    fn decode_checked<T:for<'de> Deserialize<'de>>(&mut self,method:&str,result:&Value,effects:&mut Vec<Effect>) -> Option<T> {
        match T::deserialize(result) {
            Ok(response) => Some(response),
            Err(failure) => {
                tracing::warn!(session=%self.state.session,method,error=wire::error_kind(&failure),"resposta do Codex fora do formato");
                effects.push(Effect::Diag { event:DiagEvent::CodexDecode,code:decode_code(method) });
                // Só a forma do topo: o resultado pode ser o histórico inteiro, e o Python exige objeto.
                let shape = match result {
                    Value::Object(fields) => json!({"method":method,"result_keys":fields.keys().collect::<Vec<_>>()}),
                    Value::Null => json!({"method":method,"result_type":"null"}),
                    Value::Bool(_) => json!({"method":method,"result_type":"bool"}),
                    Value::Number(_) => json!({"method":method,"result_type":"number"}),
                    Value::String(_) => json!({"method":method,"result_type":"string"}),
                    Value::Array(_) => json!({"method":method,"result_type":"array"}),
                };
                self.report_format(format!("decode:{method}"),||shape,effects);
                None
            }
        }
    }

    fn report_format(&mut self,kind:String,event:impl FnOnce() -> Value,effects:&mut Vec<Effect>) {
        if self.reported_formats.insert(kind.clone()) { self.policy("unknown_private",json!({"kind":kind,"event":event()}),effects); }
    }

    /// Plugin ou `hooks.json` sincronizado pelo Hangar mudou com a sessão aberta e o Codex passou a
    /// recusar o hook. Só a conexão desta sessão recarrega a confiança que o app-server dela tem em memória.
    /// Plugin reinstalado no disco: reaprova antes do próximo hook, sem esperar a recusa dele.
    pub fn plugins_changed(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.sendable() && !self.early_trust_unanswered { self.trust_synced_hooks(None,true,&mut effects); }
        effects
    }

    fn trust_synced_hooks(&mut self,parent:Option<&str>,early:bool,effects:&mut Vec<Effect>) -> bool {
        if let Some(rpc) = self.rpc.values_mut().find(|rpc|!rpc.timed_out && rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "hook_trust")) {
            if let Some(parent) = parent {
                let next = rpc.continuation.as_mut().unwrap();
                if next["parent"].is_string() { return false; }
                next["parent"] = parent.into();
                // Quem pediu espera resposta: a rodada antecipada passa a responder e avisar como as outras.
                next["early"] = false.into();
            }
            return true;
        }
        let cwds:Vec<Value> = self.metadata["cwd"].as_str().map(Value::from).into_iter().collect();
        self.counter += 1;
        self.rpc(format!("hook_trust:{}:{}",self.generation,self.counter),"hooks/list",json!({"cwds":cwds}),
            Some(json!({"kind":"hook_trust","parent":parent,"early":early})),effects);
        true
    }

    fn hook_trust_reply(&mut self,rpc:&Rpc,line:&Value,effects:&mut Vec<Effect>) {
        self.early_trust_unanswered = false;
        let parent = rpc.continuation.as_ref().and_then(|next|next["parent"].as_str());
        // A antecipada não gasta a rodada do turno nem avisa: se falhar, a recusa do hook dispara a reativa.
        let early = rpc.continuation.as_ref().is_some_and(|next|next["early"] == true);
        let review = "Use uma sessão com terminal na mesma conta para executar /hooks e depois recarregue esta sessão no Hangar.";
        let reply = |effects:&mut Vec<Effect>,disposition,payload| {
            if let Some(parent) = parent { effects.push(Effect::Reply { operation_id:parent.into(),disposition,payload }); }
        };
        if early && (rpc.method != "hooks/list" || !line["error"].is_null() || !line["result"]["data"].is_array()) {
            if !line["error"].is_null() || rpc.method == "hooks/list" {
                tracing::warn!(session=%self.state.session,method=%rpc.method,error=%line["error"]["message"].as_str().unwrap_or("sem a lista de hooks"),
                    "codex: reaprovação antecipada falhou; a recusa do hook dispara a reativa");
            }
            return;
        }
        // Uma rodada por turno: a recusa que voltar depois dela é falha de verdade e aparece como as outras.
        if rpc.method != "hooks/list" || !line["error"].is_null() { self.hook_trust_settled = true; }
        if !line["error"].is_null() {
            self.policy("unknown_private",json!({"kind":"hook_trust_failed","event":{"method":rpc.method,"error":line["error"]["message"]}}),effects);
            let why = line["error"]["message"].as_str().unwrap_or("erro sem mensagem");
            self.hook_notice("hook_failed",&format!("o Hangar não conseguiu reaprovar os hooks alterados: {why}. {review}"),effects);
            reply(effects,Disposition::Rejected,json!({"error":"O Codex recusou a recarga dos hooks","approval_required":true}));
            return;
        }
        if rpc.method != "hooks/list" {
            let manual = rpc.continuation.as_ref().is_some_and(|next|next["approval_required"] == true);
            if manual { self.hook_notice("hook_prompt",review,effects); }
            reply(effects,Disposition::Accepted,json!({"refreshed":true,"approval_required":manual}));
            return;
        }
        let Some(entries) = line["result"]["data"].as_array() else {
            self.hook_trust_settled = true;
            self.hook_notice("hook_failed",&format!("o Codex não informou os hooks. {review}"),effects);
            reply(effects,Disposition::Rejected,json!({"error":"Lista de hooks inválida","approval_required":true}));
            return;
        };
        if entries.iter().any(|entry|["errors","warnings"].iter().any(|field|entry[field].as_array().is_some_and(|items|!items.is_empty()))) {
            if early {
                tracing::warn!(session=%self.state.session,"codex: reaprovação antecipada parou; o Codex não carregou todos os hooks");
                return;
            }
            self.hook_trust_settled = true;
            self.hook_notice("hook_failed",&format!("o Codex não conseguiu carregar todos os hooks. {review}"),effects);
            reply(effects,Disposition::Rejected,json!({"error":"O Codex não conseguiu carregar todos os hooks","approval_required":true}));
            return;
        }
        // Aberta na home, o Codex lista o `hooks.json` da conta como hook de projeto: é o mesmo arquivo que o Hangar escreve.
        // Barra normalizada: no Windows a chave vem com `\`.
        let account_hooks = self.metadata["codex_home"].as_str().map(|home|format!("{}/hooks.json:",home.replace('\\',"/").trim_end_matches('/')));
        let synced = |hook:&Value| matches!(hook["source"].as_str(),Some("user" | "plugin"))
            || hook["key"].as_str().is_some_and(|key|account_hooks.as_deref().is_some_and(|prefix|key.replace('\\',"/").starts_with(prefix)));
        let manual = entries.iter().flat_map(|entry|entry["hooks"].as_array().into_iter().flatten())
            .any(|hook|hook["enabled"] == true && (hook["trustStatus"] == "untrusted" || hook["trustStatus"] == "modified" && !synced(hook)));
        // Só o que já foi aprovado antes (`modified` = conteúdo mudou depois da aprovação): hook nunca aprovado
        // (`untrusted`) continua pedindo a decisão de quem usa.
        let edits:Vec<Value> = entries.iter()
            .flat_map(|entry|entry["hooks"].as_array().into_iter().flatten())
            .filter(|hook|hook["enabled"] == true && matches!(hook["trustStatus"].as_str(),Some("modified" | "trusted")))
            .filter(|hook|synced(hook))
            .filter_map(|hook|Some((hook["key"].as_str()?,hook["currentHash"].as_str()?)))
            .map(|(key,hash)|{
                let path = ["hooks","state",key,"trusted_hash"].map(|part|Value::from(part).to_string()).join(".");
                json!({"keyPath":path,"value":hash,"mergeStrategy":"replace"})
            })
            .collect();
        if edits.is_empty() {
            if early { return; }
            self.hook_trust_settled = true;
            if manual { self.hook_notice("hook_prompt",review,effects); }
            reply(effects,Disposition::Accepted,json!({"refreshed":true,"approval_required":manual}));
            return;
        }
        // Reescreve também os já confiados: a recarga é o que tira a recusa da memória desta sessão.
        self.counter += 1;
        self.rpc(format!("hook_trust:{}:{}",self.generation,self.counter),"config/batchWrite",
            json!({"edits":edits,"reloadUserConfig":true}),Some(json!({"kind":"hook_trust","parent":parent,"approval_required":manual,"early":early})),effects);
    }

    fn send(&mut self,operation_id:String,request:ClientRequest,continuation:Option<Value>,effects:&mut Vec<Effect>) {
        let (method,params) = request.into_parts();
        self.rpc(operation_id,&method,params,continuation,effects);
    }

    fn rpc(&mut self,operation_id:String,method:&str,params:Value,continuation:Option<Value>,effects:&mut Vec<Effect>) {
        self.counter += 1;
        let request_id = RequestId::String(format!("hangar:{}:{}",self.generation,self.counter));
        if method == "thread/read" && params["threadId"] == self.thread_id && params["includeTurns"] == true { self.async_questions.during_load = Some(Vec::new()); }
        self.rpc.insert(request_id.clone(),Rpc { operation_id:operation_id.clone(),method:method.into(),params:params.clone(),
            deadline:self.clock.monotonic_s+30.0,timed_out:false,continuation,state_revision:self.state_revision,settings_revision:self.settings_revision,subagent_revision:self.subagent_revision });
        self.wires.insert(operation_id.clone(),Wire { interaction:None,request_id:Some(request_id.clone()),server_request:None,server_epoch:None,final_result:false });
        effects.push(Effect::Write { operation_id:Some(operation_id),frame:json!({"jsonrpc":"2.0","id":request_id,"method":method,"params":params}) });
    }

    fn finish_service_tier(&mut self,disposition:Disposition,payload:Value,effects:&mut Vec<Effect>) {
        let Some(pending) = self.service_tier_pending.take() else { return };
        let wires = &mut self.wires;
        self.rpc.retain(|_,rpc| {
            let related = rpc.continuation.as_ref().is_some_and(|next|next["parent"] == pending.operation_id
                && next["kind"].as_str().is_some_and(|kind|kind.starts_with("service_tier")));
            if related { if let Some(wire) = wires.get_mut(&rpc.operation_id) { wire.final_result = true; } }
            if related && rpc.operation_id != pending.operation_id {
                effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Unknown,payload:payload.clone() });
            }
            !related
        });
        if let Some(wire) = self.wires.get_mut(&pending.operation_id) { wire.final_result = true; }
        effects.push(Effect::Reply { operation_id:pending.operation_id,disposition,payload });
    }

    fn expire_service_tier(&mut self,effects:&mut Vec<Effect>) {
        if self.service_tier_pending.as_ref().is_some_and(|pending|self.clock.monotonic_s >= pending.deadline) {
            self.finish_service_tier(Disposition::Unknown,json!({"error":"O Codex não confirmou a escolha Fast no prazo"}),effects);
        }
    }

    fn verify_service_tier(&mut self,effects:&mut Vec<Effect>) {
        let Some(pending) = self.service_tier_pending.as_mut() else { return };
        if !pending.acknowledged || !pending.candidate || pending.verifying { return; }
        pending.candidate = false; pending.verifying = true;
        let parent = pending.operation_id.clone(); let thread = pending.thread_id.clone();
        // Só confere o Fast: nenhuma rodada vem, e o estado das perguntas fica como estava.
        self.send(format!("{parent}:verify:{}",self.counter+1),ClientRequest::ThreadResume(wire::ThreadResumeParams { thread_id:thread,exclude_turns:true,..Default::default() }),
            Some(json!({"kind":"service_tier_confirm","parent":parent})),effects);
    }

    fn send_service_tier(&mut self,effects:&mut Vec<Effect>) {
        let Some(pending) = self.service_tier_pending.as_ref() else { return };
        let (id,parent) = (pending.operation_id.clone(),json!({"kind":"service_tier_update","parent":pending.operation_id}));
        let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:pending.thread_id.clone(),
            service_tier:Some(pending.tier.clone()),..Default::default() });
        self.send(id,request,Some(parent),effects);
    }

    fn restore_service_tier(&mut self,result:&Value,revision:u64,effects:&mut Vec<Effect>) {
        if revision != self.settings_revision { return; }
        if let Some(tier) = result.get("serviceTier").and_then(service_tier) {
            self.service_tier = Some(tier);
            self.policy("session.patch_meta",json!({"service_tier":self.service_tier}),effects);
        }
    }

    /// Troca do sandbox na conversa: o modo novo só vale, e só é gravado, com a confirmação do Codex.
    fn permission_reply(&mut self,rpc:&Rpc,line:&Value,effects:&mut Vec<Effect>) {
        let next = rpc.continuation.as_ref().unwrap();
        let mode = next["mode"].as_str().unwrap_or("");
        // A fila esperou a troca: confirmada ou não, os turnos seguintes já sabem o modo.
        effects.push(Effect::WakeQueue);
        // Outra conversa: a troca valeu para a anterior e esta segue no modo de antes.
        if next["thread"] != self.thread_id.as_str() {
            if rpc.timed_out {
                tracing::warn!(session=%self.state.session,mode,"codex: troca de sandbox confirmada tarde para outra conversa");
            } else {
                effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Unknown,
                    payload:json!({"error":"a conversa mudou antes de confirmar a permissão"}) });
            }
            return;
        }
        if !line["error"].is_null() {
            let why = line["error"]["message"].as_str().unwrap_or("o Codex recusou a troca do sandbox");
            if rpc.timed_out {
                tracing::warn!(session=%self.state.session,mode,error=%why,"codex: troca de sandbox recusada depois do prazo");
            } else {
                effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Rejected,payload:json!({"error":why}) });
            }
            return;
        }
        // Depois do prazo a troca já foi dada como não feita e o modo gravado está sendo reaplicado: não muda de novo.
        if rpc.timed_out {
            tracing::warn!(session=%self.state.session,mode,"codex: troca de sandbox confirmada depois do prazo; vale o modo gravado");
            return;
        }
        self.permission_mode = Some(mode.into());
        self.policy("session.patch_meta",json!({"permission_mode":mode}),effects);
        effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Accepted,payload:json!({"current":mode}) });
    }

    fn service_tier_reply(&mut self,rpc:&Rpc,line:&Value,effects:&mut Vec<Effect>) {
        let next = rpc.continuation.as_ref().unwrap();
        if next["kind"] == "service_tier_recovered" {
            // A resposta vazia de uma escrita antiga não prova a configuração atual.
            effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Unknown,
                payload:json!({"error":"Escolha Fast anterior sem confirmação"}) });
            return;
        }
        if !self.service_tier_pending.as_ref().is_some_and(|pending|next["parent"] == pending.operation_id) { return; }
        // Thread sem turno ainda não tem rollout: vale o aviso da própria thread (o `service_tier` que ele gravou), como no Python.
        let no_rollout = next["kind"] == "service_tier_confirm" && line["error"]["message"].as_str().is_some_and(missing_rollout);
        let synthesized;
        let line = if no_rollout {
            synthesized = json!({"result":{"thread":{"id":self.thread_id},"serviceTier":self.service_tier}});
            &synthesized
        } else { line };
        if rpc.operation_id != next["parent"].as_str().unwrap_or("") {
            effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),
                disposition:if line["error"].is_null() { Disposition::Accepted } else { Disposition::Rejected },
                payload:if line["error"].is_null() { line["result"].clone() } else { json!({"error":line["error"]}) } });
        }
        if !line["error"].is_null() {
            self.finish_service_tier(Disposition::Rejected,json!({"error":line["error"]}),effects); return;
        }
        if !self.alive || self.service_tier_pending.as_ref().is_some_and(|pending|pending.thread_id != self.thread_id) {
            self.finish_service_tier(Disposition::Unknown,json!({"error":"A sessão mudou antes de confirmar Fast"}),effects); return;
        }
        let result = &line["result"];
        match next["kind"].as_str() {
            Some("service_tier_catalog") => {
                let catalog:wire::ModelListResponse = self.decode_reply("model/list",result,effects);
                let pending = self.service_tier_pending.as_ref().unwrap();
                let wanted = pending.tier.clone();
                let supported = pending.model == self.model && self.model.is_some() && catalog.data.iter()
                    .any(|model|Some(model.model.as_str()) == self.model.as_deref() && !model.hidden
                        && model.service_tiers.as_ref().is_some_and(|tiers|tiers.iter().any(|tier|tier["id"] == wanted.as_str() && tier["hidden"] != true)));
                let name = if wanted == "ultrafast" { "Ultra Fast" } else { "Fast" };
                if !supported { self.finish_service_tier(Disposition::Rejected,json!({"error":format!("{name} não está disponível para o modelo atual")}),effects); }
                else { self.send_service_tier(effects); }
            }
            Some("service_tier_update") => {
                self.service_tier_pending.as_mut().unwrap().acknowledged = true;
                self.verify_service_tier(effects);
            }
            Some("service_tier_confirm") => {
                if result["thread"]["id"] != self.thread_id {
                    self.finish_service_tier(Disposition::Unknown,json!({"error":"O Codex confirmou outra conversa"}),effects); return;
                }
                self.restore_service_tier(result,rpc.settings_revision,effects);
                let pending = self.service_tier_pending.as_mut().unwrap();
                pending.verifying = false;
                let confirmed = rpc.settings_revision == self.settings_revision
                    && result.get("serviceTier").and_then(service_tier).as_deref() == Some(pending.tier.as_str())
                    && self.service_tier.as_deref() == Some(pending.tier.as_str());
                if confirmed {
                    let tier = pending.tier.clone();
                    self.finish_service_tier(Disposition::Accepted,json!({"service_tier":tier}),effects);
                } else { self.verify_service_tier(effects); }
            }
            _ => {},
        }
    }

    pub fn restore_rpc(&mut self,operation_id:String,frame:&Value,state_revision:u64,settings_revision:u64) {
        let Ok(request_id) = serde_json::from_value::<RequestId>(frame["id"].clone()) else { return };
        let Some(method) = frame["method"].as_str() else {
            if frame.get("result").is_some() || frame.get("error").is_some() {
                self.wires.insert(operation_id,Wire { interaction:None,request_id:None,server_request:Some(request_id),server_epoch:None,final_result:false });
            }
            return;
        };
        if self.rpc.contains_key(&request_id) { return; }
        // Sem a continuação original, essas respostas antigas não podem iniciar outra ação nem prender a sessão.
        if operation_id.starts_with("subagent:") || operation_id.starts_with("codex-slash:")
            || (operation_id.starts_with("hook_trust:") && matches!(method, "hooks/list" | "config/batchWrite"))
            || frame["params"]["threadId"].as_str().is_some_and(|thread|thread!=self.thread_id) {
            self.wires.insert(operation_id,Wire {interaction:None,request_id:Some(request_id),server_request:None,server_epoch:None,final_result:true});
            return;
        }
        // Thread efêmera da voz antiga, pendente desde antes da atualização: a resposta trocaria a conversa da sessão.
        if method == "thread/start" && frame["params"]["ephemeral"] == true { return; }
        // Sem terminal, o turno pedido por outra vida do ator foi a um processo que morreu ou que não devolve
        // mais a resposta a esta conexão: segurá-lo prenderia a fila para sempre. A incerteza fica na fila.
        if self.headless && matches!(method,"turn/start" | "turn/steer" | "thread/compact/start") {
            self.wires.insert(operation_id,Wire {interaction:None,request_id:Some(request_id),server_request:None,server_epoch:None,final_result:true});
            return;
        }
        // Assinatura do terminal volta como assinatura: nunca cai no `thread/resume` do sem-terminal (que grava `patch_meta`).
        let reserved = self.reservations.iter().find(|r|r.reservation.operation_id == operation_id).map(|r|r.reservation.clone());
        let continuation = if !self.headless && method == "thread/resume" && subscribe_operation(&operation_id) {
            Some(json!({"kind":"subscribe"}))
        } else if let Some(reserved) = reserved.filter(|_|!self.headless && matches!(method,"turn/start" | "turn/steer")) {
            // A resposta tardia ainda fecha a reserva certa, nunca outra pergunta.
            Some(json!({"kind":"async_answer","reserved":true,"request_id":reserved.request_id,"text":reserved.text,"entry_id":reserved.entry_id}))
        } else if method == "thread/settings/update" && frame["params"].get("serviceTier").is_some() {
            Some(json!({"kind":"service_tier_recovered"}))
        } else { None };
        self.rpc.insert(request_id.clone(),Rpc { operation_id:operation_id.clone(),method:method.into(),params:frame["params"].clone(),
            deadline:self.clock.monotonic_s,timed_out:true,continuation,state_revision,settings_revision,subagent_revision:self.subagent_revision });
        self.wires.insert(operation_id,Wire { interaction:None,request_id:Some(request_id),server_request:None,server_epoch:None,final_result:false });
    }

    /// Processo recém-criado pelo Rust: a subida repete a política e tem os recuos do Python.
    /// Anexar a um cano vivo mantém o resume só com `threadId`.
    pub fn set_fresh_process(&mut self,fresh:bool) { self.fresh_process = fresh; }

    pub fn problem(&self) -> Option<&str> { self.state.problema.as_deref() }
    fn input_request(&self,payload:&Value) -> ClientRequest {
        ClientRequest::TurnStart(wire::TurnStartParams { thread_id:self.thread_id.clone(),
            approval_policy:self.headless.then(||approval(self.launch_mode()).into()),summary:self.headless.then(||"detailed".into()),
            input:input_of(payload,payload["text"].as_str().unwrap_or("")) })
    }
    pub(super) fn input_frame_template(&self) -> Value {
        let (method,params)=self.input_request(&json!({"text":""})).into_parts();
        json!({"jsonrpc":"2.0","id":format!("hangar:{}:{}",self.generation,u64::MAX),"method":method,"params":params})
    }
    pub(super) fn queue_problem(&mut self,detail:Option<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        if super::queue::queue_problem(&mut self.state,detail) { self.changed(&mut effects,false); }
        effects
    }
    /// Problema que o ator conhece e o motor não (a religação desistiu, o processo não subiu).
    pub fn set_problem(&mut self,code:&str,detail:Option<String>) -> Vec<Effect> {
        self.put_problem(code,detail.map(|detail|detail.chars().take(300).collect()));
        let mut effects = Vec::new();
        self.changed(&mut effects,false);
        effects
    }

    /// Diagnóstico do motor (controle caído, sem conexão, versão) não tapa código de tela (limite de uso, sem
    /// login), que o portão da saída mostraria; o de tela sempre entra.
    fn put_problem(&mut self,code:&str,detail:Option<String>) {
        if crate::problem_gate::keeps(self.state.problema.as_deref(),code) { return; }
        self.state.problema = Some(code.into());
        self.state.problema_detalhe = detail;
    }

    /// Apaga só o problema `code`: o de outra origem que entrou depois fica.
    pub fn clear_problem(&mut self,code:&str) -> Vec<Effect> {
        let mut effects = Vec::new();
        if self.state.problema.as_deref() == Some(code) {
            self.state.problema = None; self.state.problema_detalhe = None;
            self.changed(&mut effects,false);
        }
        effects
    }

    /// Terminal: só o WebSocket de controle caiu; TUI e app-server seguem vivos. A fila fica segura até
    /// reconectar, e o que era desta conexão encerra sem resposta inventada: RPC em voo vira incerto (nunca
    /// reenviado) e pedido que o servidor não reapresentar não ganha token respondível.
    /// `handed`: operações cujo quadro já foi entregue ao socket que caiu. As outras nunca saíram: viram
    /// `NotWritten` (o mesmo desfecho de uma escrita recusada), não incertas.
    /// Sem terminal (só o socket com o cano caiu, o app-server segue): a entrega para e a vista fica como
    /// estava; perguntas e prévia voltam no retrato do cano quando o ator religa.
    pub fn transport_lost(&mut self,detail:&str,handed:&BTreeSet<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        let unsent:Vec<String> = self.rpc.values().filter(|rpc|!rpc.timed_out && !handed.contains(&rpc.operation_id)).map(|rpc|rpc.operation_id.clone()).collect();
        for operation_id in unsent {
            match self.apply_input(EngineInput::WriteAck { operation_id,outcome:WriteOutcome::NotWritten },self.clock) {
                Ok(next) => effects.extend(next),
                Err(failure) => tracing::warn!(session=%self.state.session,code=%failure.code,"escrita não enviada sem desfecho na queda"),
            }
        }
        // Sem terminal, resposta a pedido do app-server ainda sem confirmação termina na queda, como no Claude:
        // a que nunca saiu volta não escrita e a entregue ao socket que caiu fica incerta.
        let answers:Vec<(String,bool)> = if self.headless { self.wires.iter().filter(|(_,wire)|wire.server_request.is_some() && !wire.final_result)
            .map(|(id,_)|(id.clone(),handed.contains(id))).collect() } else { Vec::new() };
        for (operation_id,sent) in answers {
            let outcome = if sent { WriteOutcome::Unknown } else { WriteOutcome::NotWritten };
            match self.apply_input(EngineInput::WriteAck { operation_id,outcome },self.clock) {
                Ok(next) => effects.extend(next),
                Err(failure) => tracing::warn!(session=%self.state.session,code=%failure.code,"resposta sem desfecho na queda"),
            }
        }
        self.ready = false;
        if !self.headless {
            self.connected = false; self.subscribed = false; self.subscribe_due = None; self.turn_known = false;
            self.clear_preview(&mut effects);
            self.lost_requests.extend(self.server_requests.iter().map(|(id,_)|id.clone()));
            self.server_requests.clear(); self.answering.clear(); self.request_epochs.clear();
        }
        self.finish_service_tier(Disposition::Unknown,json!({"error":"O Codex desconectou antes de confirmar Fast"}),&mut effects);
        // A troca de sandbox que caiu sem confirmação pode ter valido: na volta, o modo gravado é reaplicado.
        if self.rpc.values().any(|rpc|rpc.continuation.as_ref().is_some_and(|next|matches!(next["kind"].as_str(),Some("permission_live" | "permission_resync")))) {
            self.permission_resync = true;
            self.permission_resync_at = self.clock.monotonic_s;
        }
        let mut uncertain = Vec::new();
        for (_,rpc) in std::mem::take(&mut self.rpc) {
            uncertain.extend(reserved_entry(&rpc));
            if let Some(wire) = self.wires.get_mut(&rpc.operation_id) { wire.final_result = true; }
            if rpc.timed_out { continue; }
            if in_queue(&rpc) {
                effects.push(Effect::Reply {
                    operation_id: rpc.operation_id.clone(),
                    disposition: Disposition::Unknown,
                    payload: json!({"error":"a conexão com o Codex caiu","transport_lost":true}),
                });
            }
            if let Some(parent) = rpc.continuation.as_ref().and_then(|next|next["parent"].as_str()) {
                let (disposition, payload) = if skill_parent(&rpc).is_some() {
                    (Disposition::Deferred, json!({"error":"a conexão com o Codex caiu"}))
                } else {
                    (Disposition::Unknown, json!({"error":"a conexão com o Codex caiu","transport_lost":true}))
                };
                effects.push(Effect::Reply { operation_id:parent.into(),disposition,payload });
            }
        }
        for entry in uncertain { self.set_reservation(&entry,ReservationState::Uncertain); }
        if !self.headless {
            self.put_problem(super::codex_terminal::CONTROL_LOST,Some(detail.chars().take(300).collect()));
        }
        self.changed(&mut effects,false);
        effects
    }

    /// Sem terminal, socket novo ao MESMO cano: o motor segue (uso, limites, avisos e a identidade dos cartões).
    /// Sai o pedido que o cano não reapresenta (resolvido durante a queda); o reapresentado igual mantém a época,
    /// e com ela o ID do cartão. Resposta em curso que se perdeu volta a ser respondível.
    pub fn reattach(&mut self,snapshot:CanoSnapshot) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        let presented:Vec<Value> = snapshot.pendentes.iter().filter_map(|raw|serde_json::from_str(raw).ok()).collect();
        let resolved:Vec<RequestId> = self.server_requests.iter().filter(|(_,request)|!presented.contains(request)).map(|(id,_)|id.clone()).collect();
        for id in &resolved { self.request_epochs.remove(id); }
        self.server_requests.retain(|(id,_)|!resolved.contains(id));
        self.answering.clear();
        // O processo é o mesmo: a abertura não reaplica modo e esforço, e o turno que rodava é conferido.
        self.fresh_process = false;
        self.was_working = self.in_progress;
        self.clear_preview(&mut effects);
        effects.extend(self.hydrate(snapshot)?);
        Ok(effects)
    }

    pub fn bootstrap(&mut self,reconnect:bool,operation_id:String) -> Result<Vec<Effect>,RuntimeError> {
        // Terminal adota a thread que a TUI abriu: nunca cria conversa nem sobe outro processo.
        if !self.headless && self.thread_id.is_empty() { return Err(error("Codex com terminal sem conversa identificada")); }
        self.reconnect = reconnect;
        self.ready = false; self.early_trust_unanswered = false;
        self.connected = false; self.subscribed = false; self.subscribe_due = None; self.subscribe_wait = SUBSCRIBE_RETRY_BASE;
        self.turn_known = false;
        let mut effects = Vec::new();
        let request = ClientRequest::Initialize(wire::InitializeParams {
            client_info:wire::ClientInfo { name:"hangar".into(),title:None,version:"0.1.0".into() },
            capabilities:Some(wire::InitializeCapabilities { experimental_api:true }) });
        let kind = if self.headless { "bootstrap" } else { "terminal_bootstrap" };
        self.send(format!("{operation_id}:initialize"),request,Some(json!({"kind":kind,"parent":operation_id})),&mut effects);
        self.stamp_turn();
        self.changed(&mut effects,true);
        Ok(effects)
    }

    /// Assinar só com `threadId` (e `cwd` fora de transferência): aprovação e sandbox são da TUI.
    fn subscribe(&mut self,effects:&mut Vec<Effect>) {
        self.subscribe_due = None;
        if self.headless || !self.connected || self.subscribed
            || self.rpc.values().any(|rpc|subscribe_rpc(rpc) && !rpc.timed_out && rpc.params["threadId"] == self.thread_id.as_str()) { return; }
        let transfer = self.metadata["transfer_id"].as_str().is_some_and(|id|!id.is_empty());
        let request = ClientRequest::ThreadResume(self.paged(wire::ThreadResumeParams { thread_id:self.thread_id.clone(),
            cwd:if transfer { None } else { string(&self.metadata["cwd"]) },..Default::default() }));
        self.counter += 1;
        self.send(format!("subscribe:{}:{}",self.generation,self.counter),request,Some(json!({"kind":"subscribe"})),effects);
    }

    fn schedule_subscribe(&mut self) {
        if self.headless || !self.connected || self.subscribed { return; }
        // Cerca de 10 tentativas cobrem o primeiro turno gravar o rollout; passar disso é erro permanente (Python).
        if self.subscribe_wait >= SUBSCRIBE_RETRY_MAX && !std::mem::replace(&mut self.subscribe_warned,true) {
            tracing::warn!(session=%self.state.session,"o Codex não assinou a conversa da TUI depois de várias tentativas; sem turno, prévia nem linha de status até assinar");
        }
        self.subscribe_due = Some(self.clock.monotonic_s + self.subscribe_wait);
        self.subscribe_wait = (self.subscribe_wait * 1.5).min(SUBSCRIBE_RETRY_MAX);
    }

    fn subscription_failed(&mut self,detail:&str,effects:&mut Vec<Effect>) {
        self.subscribe_due = None;
        tracing::warn!(session = %self.metadata["name"].as_str().unwrap_or("-"), reason = %detail, "o Codex recusou assinar a thread da TUI");
        self.opening_failed("thread/resume",detail,effects);
    }

    fn opening_failed(&mut self,method:&str,detail:&str,effects:&mut Vec<Effect>) {
        effects.push(Effect::Diag { event:DiagEvent::CodexBootstrap,code:method.into() });
        self.state.problema = Some("codex_conversa_nao_abriu".into());
        self.state.problema_detalhe = Some(detail.chars().take(300).collect());
    }

    /// Abrir conversa só vale comprovado: objeto legível com `thread.id`, e no `resume` exatamente a pedida.
    /// Sem erro não basta, e o padrão de uma decodificação falha nunca passa.
    fn opened_thread(&mut self,rpc:&Rpc,line:&Value,effects:&mut Vec<Effect>) -> Option<wire::ThreadResumeResponse> {
        let result = &line["result"];
        // O `thread/start` vem no mesmo formato, sem página.
        let response:wire::ThreadResumeResponse = self.decode_reply(&rpc.method,result,effects);
        let expected = if rpc.method == "thread/resume" { rpc.params["threadId"].as_str() } else { Some(response.thread.id.as_str()) };
        (result.is_object() && !response.thread.id.is_empty() && expected == Some(response.thread.id.as_str())).then_some(response)
    }

    /// Só `no rollout found` é "ainda não": thread inválida, recusa e falha de protocolo ficam visíveis e param.
    fn subscribe_reply(&mut self,rpc:&Rpc,line:&Value,effects:&mut Vec<Effect>) {
        let failed = !line["error"].is_null();
        let result = line.get("result").cloned().unwrap_or(Value::Null);
        let response = if failed { None } else { self.opened_thread(rpc,line,effects) };
        let invalid = !failed && response.is_none();
        let error = if failed { line["error"].clone() } else { json!(UNPROVEN_THREAD) };
        effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),
            disposition:if response.is_some() { Disposition::Accepted } else { Disposition::Rejected },
            payload:if response.is_some() { json!({"subscribed":true}) } else { json!({"error":error}) } });
        // Resposta de uma conexão ou thread que já não é a atual não muda o vínculo.
        if self.headless || !self.connected || self.subscribed || rpc.params["threadId"] != self.thread_id.as_str() { return; }
        let Some(response) = response else {
            let message = if invalid { error.as_str().unwrap_or("") } else { line["error"]["message"].as_str().unwrap_or("") };
            if !invalid && missing_rollout(message) {
                // Sem rollout a conversa nunca teve turno: o primeiro envio é o que o cria.
                self.schedule_subscribe();
                if !std::mem::replace(&mut self.turn_known,true) { effects.push(Effect::WakeQueue); }
            } else { self.subscription_failed(message,effects); }
            self.changed(effects,false);
            return;
        };
        self.subscribed = true; self.ready = true; self.turn_known = true; self.subscribe_due = None; self.subscribe_wait = SUBSCRIBE_RETRY_BASE;
        self.opening_recovered();
        if let Some(path) = response.thread.path.clone().filter(|path|!path.is_empty()) { self.rollout_path = Some(path); }
        if rpc.settings_revision == self.settings_revision {
            self.model = self.model.clone().or(response.model.clone());
            self.effort = self.effort.clone().or(response.reasoning_effort.clone());
        }
        self.restore_opened(&response,&result,rpc);
        self.changed(effects,true);
        effects.push(Effect::WakeQueue);
    }

    /// Com a página (mais recente primeiro) a hidratação lê só ela, em ordem; sem, o histórico que veio.
    fn restore_opened(&mut self,response:&wire::ThreadResumeResponse,result:&Value,rpc:&Rpc) {
        if rpc.params["excludeTurns"] != true {
            let turns = &response.thread.turns;
            self.restore_thread(&response.thread,(!turns.is_empty()).then_some(&turns[..]),rpc);
            if !self.headless { crate::telemetry_hooks::terminal::codex_history(&self.state.session, &self.thread_id, &result["thread"]["turns"]); }
            self.async_questions.hydrate(&self.thread_id,&result["thread"]);
            self.hydrate_agents(&result["thread"],rpc.subagent_revision);
            return;
        }
        // Sem página (conferência do Fast, retomada enxuta) turno, perguntas e filhas ficam como estavam.
        let Some(page) = &response.initial_turns_page else {
            // A enxuta não traz o histórico que fecharia a guarda das mensagens ao vivo: aberta, ela cresce sem fim.
            if bootstrap_thread(rpc) && rpc.params.get("initialTurnsPage").is_none() { self.async_questions.during_load = None; }
            return self.restore_thread(&response.thread,None,rpc);
        };
        if !self.headless { crate::telemetry_hooks::terminal::codex_history(&self.state.session, &self.thread_id, &result["initialTurnsPage"]["data"]); }
        let mut turns = page.data.clone();
        turns.reverse();
        let mut raw = result["initialTurnsPage"]["data"].as_array().cloned().unwrap_or_default();
        raw.reverse();
        self.restore_thread(&response.thread,Some(&turns[..]),rpc);
        let unreadable = self.async_questions.hydrate_page(&self.thread_id,&raw);
        if unreadable > 0 { tracing::warn!(session=%self.state.session,unreadable,"codex: itens da página da retomada fora do formato; ficaram de fora"); }
        let mut thread = result["thread"].clone();
        thread["turns"] = Value::Array(raw);
        self.hydrate_agents(&thread,rpc.subagent_revision);
    }

    /// A TUI abriu outra conversa principal: o vínculo a segue, e pedidos, perguntas e turno da anterior perdem a validade.
    fn thread_started(&mut self,params:&Value,effects:&mut Vec<Effect>) {
        let thread = &params["thread"];
        let Some(id) = thread["id"].as_str().filter(|id|*id != self.thread_id) else { return };
        if !super::codex_sidecar::primary_thread(thread,self.metadata["cwd"].as_str()) { return; }
        self.cancel_subagent_calls(effects);
        let previous = std::mem::replace(&mut self.thread_id,id.to_owned());
        crate::telemetry_hooks::terminal::codex_thread(&self.state.session, id);
        self.subagents.clear();
        // O vínculo das identidades segue a conversa principal: as da anterior deixam de valer.
        if let Err(failure) = self.bind_interactions() {
            tracing::warn!(session=%self.state.session,code=%failure.code,"identidades não religadas à conversa nova da TUI");
        }
        self.rollout_path = string(&thread["path"]);
        self.clear_preview(effects);
        self.in_progress = false; self.turn_id = None; self.compacting = false; self.state_revision += 1;
        self.first_response_start = None; self.response_started = false; self.state.codex_buffering = false;
        self.running_commands.clear(); self.hook_streaks.clear(); self.notices_seen.clear(); self.publish_output(effects);
        // Pedido de subagente não é da conversa anterior: continua pendente.
        let stale:Vec<RequestId> = self.server_requests.iter().filter(|(_,request)|request["params"]["threadId"] == previous.as_str())
            .map(|(id,_)|id.clone()).collect();
        for id in &stale { self.answering.remove(id); self.request_epochs.remove(id); }
        self.lost_requests.clear();
        self.server_requests.retain(|(id,_)|!stale.contains(id));
        let skipped = std::mem::take(&mut self.async_questions.skipped);
        self.async_questions = AsyncQuestions { resolved:skipped.clone(),skipped,..AsyncQuestions::default() };
        // Reserva da conversa anterior não vira turno na nova: a entrada dela é recusada ao ser reivindicada.
        self.reservations.clear();
        self.state.problema = None; self.state.problema_detalhe = None;
        // A conversa nova também nasce sem rollout: assina de novo, e o envio segue liberado pela mesma conexão.
        self.subscribed = false; self.ready = false; self.subscribe_wait = SUBSCRIBE_RETRY_BASE; self.turn_known = true;
        self.policy("session.patch_meta",json!({"thread_id":self.thread_id,"rollout_path":self.rollout_path}),effects);
        self.subscribe(effects);
        self.changed(effects,true);
    }

    pub fn hydrate(&mut self,snapshot:CanoSnapshot) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        self.alive = snapshot.saiu.is_none();
        if !self.alive { self.finish_service_tier(Disposition::Unknown,json!({"error":"O Codex desconectou antes de confirmar Fast"}),&mut effects); }
        for raw in snapshot.pendentes {
            effects.extend(self.apply(EngineInput::Line(serde_json::from_str(&raw).map_err(|_|error("pedido do snapshot inválido"))?),self.clock)?);
        }
        let prefix = &snapshot.inflight["codex"][&self.thread_id];
        if prefix.is_object() {
            self.turn_id = string(&prefix["turnId"]);
            self.in_progress = self.turn_id.is_some() || prefix["text"].as_str().is_some_and(|s|!s.is_empty());
            if prefix["complete"] == false { self.preview.block(); }
            else if let Some(text) = self.preview.append(prefix["text"].as_str().unwrap_or(""),self.clock.monotonic_s) { self.publish(text,&mut effects); }
        }
        self.changed(&mut effects,true);
        Ok(effects)
    }

    fn publish(&self,text:String,effects:&mut Vec<Effect>) { self.publish_on("preview",text,effects); }

    fn publish_on(&self,channel:&str,text:String,effects:&mut Vec<Effect>) {
        effects.push(Effect::Publish { channel:channel.into(),data:json!({"session":self.state.session,"text":text,"md":true,"full":true,"vivo":true}) });
    }

    /// Rabo da saída de cada comando rodando, num objeto `{item: texto}`; vazio quando nenhum escreveu.
    fn publish_output(&mut self,effects:&mut Vec<Effect>) {
        self.output_due = None;
        let tails:serde_json::Map<String,Value> = self.running_commands.iter().filter(|(_,command)|!command.tail.is_empty())
            .map(|(id,command)|(id.clone(),json!(command.tail))).collect();
        let text = if tails.is_empty() { String::new() } else { Value::Object(tails).to_string() };
        effects.push(Effect::Publish { channel:"output".into(),data:json!({"session":self.state.session,"text":text}) });
    }

    fn hook_failed(&mut self,run:&wire::HookRunSummary,effects:&mut Vec<Effect>) {
        let origin = hook_origin(run.source_path.as_deref().unwrap_or("hook"));
        // Antes da sequência, que junta as repetições na conversa: o log conta cada uma. O texto do hook fica só nela.
        if run.status == "failed" {
            tracing::warn!(code="codex_hook_failed",session=%self.state.session,event=%run.event_name,%origin,"hook do Codex falhou");
        }
        let reason:Vec<_> = run.entries.iter().filter(|entry|["error","warning","stop","feedback"].contains(&entry.kind.as_str()))
            .filter_map(|entry|entry.text.as_deref()).collect();
        let reason = if reason.is_empty() { run.status.clone() } else { reason.join("\n") };
        let key = format!("{}{reason}",hook_streak_prefix(run));
        if let Some(streak) = self.hook_streaks.get_mut(&key) { streak.count += 1; return; }
        let detail = format!("{origin} · {}: {reason}",run.event_name);
        // Bloquear ou parar é o hook decidindo (como o Stop do Claude que reabre o turno), não uma falha dele.
        let notice = if run.status == "failed" { "hook_failed" } else { "hook_prompt" };
        self.hook_notice(notice,&detail,effects);
        self.hook_streaks.insert(key,HookStreak { notice,detail,count:1 });
    }

    /// Fecha as sequências (todas, ou só as do hook que passou); a que repetiu ganha um aviso com o total.
    fn flush_hook_streaks(&mut self,prefix:Option<&str>,effects:&mut Vec<Effect>) {
        let ended:Vec<String> = self.hook_streaks.keys().filter(|key|prefix.is_none_or(|prefix|key.starts_with(prefix))).cloned().collect();
        for key in ended {
            let Some(streak) = self.hook_streaks.remove(&key) else { continue };
            if streak.count > 1 { self.hook_notice(streak.notice,&format!("{} ({}× seguidas)",streak.detail,streak.count),effects); }
        }
    }

    /// Aviso de configuração (`config`) volta a cada vida nova do ator e a cada conversa que o processo compartilhado
    /// repassa: o id fixo por conversa e texto faz a repetição regravar a mesma linha.
    /// Sem conversa ainda, sai sem id: segurá-lo o perderia se a conversa não abrir.
    fn codex_notice(&mut self,text:String,config:bool,effects:&mut Vec<Effect>) {
        if !self.notices_seen.insert(text.clone()) { return; }
        let mut payload = json!({"text":text});
        if config && !self.thread_id.is_empty() {
            payload["entry_id"] = json!(format!("codexnote:{}:{}",self.thread_id,&sha1_smol::Sha1::from(&text).digest().to_string()[..12]));
        }
        self.policy("local_output",payload,effects);
    }

    fn hook_notice(&mut self,notice:&str,detail:&str,effects:&mut Vec<Effect>) {
        let title = if notice == "hook_failed" { "Hook falhou" } else { "Hook interrompeu" };
        self.policy("local_output",json!({"text":format!("{title} — {detail}"),"hook_error":detail,"notice":notice}),effects);
    }

    fn publish_end(&self,channel:&str,ended:String,effects:&mut Vec<Effect>) {
        effects.push(Effect::Publish { channel:channel.into(),data:ended_payload(&self.state.session,ended) });
    }

    fn finish_live_text(&mut self,effects:&mut Vec<Effect>) {
        if let Some(text) = self.preview.finish() { self.publish_end("preview",text,effects); }
        if let Some(text) = self.thinking.finish() { self.publish_end("thinking",text,effects); }
    }

    fn clear_preview(&mut self,effects:&mut Vec<Effect>) {
        if let Some(text) = self.preview.clear() { self.publish(text,effects); }
        if let Some(text) = self.thinking.clear() { self.publish_on("thinking",text,effects); }
    }

    fn fail_clear(&mut self,parent:&str,opening:bool,message:Value,effects:&mut Vec<Effect>) {
        self.ready = opening;
        if !self.ready {
            // A thread recém-aberta está no modo padrão; não guardar Plan como se a restauração tivesse ocorrido.
            self.mode = Some("default".into());
            self.policy("session.patch_meta",json!({"mode":self.mode,"effort":self.effort}),effects);
            self.state.problema = Some("codex_clear_settings_failed".into());
            self.state.problema_detalhe = Some("A conversa nova abriu, mas não consegui restaurar sua configuração. Recarregue e confira o modo e o esforço antes de enviar.".into());
        }
        effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Rejected,payload:json!({"error":message}) });
        self.changed(effects,true);
    }

    /// Modo para lançar/retomar sem terminal (sempre conhecido ali); desconhecido cai no mais restrito, nunca em Full Access.
    fn launch_mode(&self) -> &str { self.permission_mode.as_deref().unwrap_or("Ask for approval") }

    /// Thread principal e subagentes conhecidos desta sessão para roteamento no pool compartilhado.
    pub fn known_threads(&self) -> std::collections::HashSet<String> {
        let mut threads = std::collections::HashSet::new();
        if !self.thread_id.is_empty() { threads.insert(self.thread_id.clone()); }
        for id in self.subagents.keys() {
            if !id.is_empty() { threads.insert(id.clone()); }
        }
        threads
    }

    /// Overrides por thread sem terminal: no pool compartilhado cada sessão leva sua identidade e limite próprio.
    fn thread_config(&self) -> Option<serde_json::Map<String,Value>> {
        self.headless.then(||super::codex_launch::thread_config(&self.metadata)).flatten()
    }

    fn bootstrap_start(&self) -> ClientRequest {
        ClientRequest::ThreadStart(wire::ThreadStartParams { cwd:string(&self.metadata["cwd"]),model:self.model.clone(),
            approval_policy:Some(approval(self.launch_mode()).into()),sandbox:Some(sandbox(self.launch_mode()).into()),
            service_tier:self.service_tier.clone(),config:self.thread_config() })
    }

    fn thread_opened(&mut self,parent:&str,effects:&mut Vec<Effect>) {
        if self.reconnect && std::mem::take(&mut self.was_working) {
            // A vida anterior estava no meio de um turno: se ele voltou `interrupted`, foi cortado.
            self.counter += 1;
            let operation_id = format!("cut-check:{}:{}",self.generation,self.counter);
            self.send(operation_id,self.latest_turn(),Some(json!({"kind":"cut_check"})),effects);
        }
        // Cano vivo já tem o esforço que a vida anterior aplicou: como no Python, religar não o reenvia.
        if let Some(effort) = self.metadata["effort"].as_str().filter(|_|self.fresh_process).map(str::to_owned) {
            // O modelo escolhido vai junto: sem ele o Codex aplica o nível ao modelo que a thread abriu.
            let model = self.metadata["model"].as_str().map(str::to_owned).or_else(||self.model.clone());
            let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:self.thread_id.clone(),
                model:model.map(Some),effort:Some(Some(effort)),..Default::default() });
            self.send(format!("{parent}:effort"),request,Some(json!({"kind":"bootstrap_ready","parent":parent})),effects);
        } else { self.ready = true; self.opening_recovered(); effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Accepted,payload:json!({"ready":true}) }); effects.push(Effect::WakeQueue); }
    }

    /// Processo novo sem terminal que devolve outro Fast que o gravado não sobe (o Python recusava): a
    /// escolha fica no arquivo da sessão e a recusa aparece, em vez de abrir num Fast que ninguém escolheu.
    fn fast_dropped(&self,rpc:&Rpc,result:&Value) -> Option<String> {
        let parent = rpc.continuation.as_ref().filter(|next|next["kind"] == "bootstrap_thread")?["parent"].as_str()?.to_owned();
        let wanted = self.metadata["service_tier"].as_str().filter(|_|self.headless && self.fresh_process)?;
        (result.get("serviceTier")?.as_str().unwrap_or("default") != wanted).then_some(parent)
    }

    /// A retomada que não coube ou não voltou sai de novo sem rodada nenhuma: a conversa abre, e perguntas e filhas
    /// ficam como o Hangar guardou. Uma vez só; a enxuta que falha é problema na tela.
    fn resume_lean(&mut self,rpc:&Rpc,disposition:Disposition,reason:&str,effects:&mut Vec<Effect>) {
        tracing::warn!(session=%self.state.session,reason,"codex: retomada sem o histórico; tentando só a conversa");
        effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition,payload:json!({"error":reason}) });
        let mut params = rpc.params.clone();
        params["excludeTurns"] = json!(true);
        if let Some(params) = params.as_object_mut() { params.remove("initialTurnsPage"); }
        self.rpc(format!("{}:lean",rpc.operation_id),"thread/resume",params,rpc.continuation.clone(),effects);
        self.changed(effects,false);
    }

    /// A conversa abriu: o aviso de abertura já não vale.
    fn opening_recovered(&mut self) {
        if self.state.problema.as_deref() == Some("codex_conversa_nao_abriu") { self.state.problema = None; self.state.problema_detalhe = None; }
    }

    /// A conversa já está aberta: perder o nível escolhido é melhor que perder a sessão, mas aparece.
    fn open_without_effort(&mut self,parent:&str,detail:&str,effects:&mut Vec<Effect>) {
        self.state.problema = Some("codex_esforco_nao_aplicado".into());
        self.state.problema_detalhe = Some(detail.chars().take(300).collect());
        self.ready = true;
        effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Accepted,payload:json!({"ready":true}) });
        effects.push(Effect::WakeQueue);
        self.changed(effects,true);
    }

    /// Mesmos recuos da subida do Python: provedor sumido da config e conversa sem rollout. Transferência nunca recua.
    fn bootstrap_fallback(&mut self,rpc:&Rpc,message:&str,effects:&mut Vec<Effect>) -> bool {
        let Some(next) = rpc.continuation.as_ref().filter(|next|next["kind"] == "bootstrap_thread") else { return false };
        // Cano vivo com thread ainda sem turno: ela já está carregada nele, e o `resume` só a recusa por não ter rollout.
        if !self.fresh_process && rpc.method == "thread/resume" && message.contains("no rollout found") {
            // Sem rollout a conversa nunca teve turno.
            self.turn_known = true;
            self.async_questions.hydrate(&self.thread_id,&json!({}));
            self.thread_opened(next["parent"].as_str().unwrap_or(""),effects);
            self.changed(effects,true);
            return true;
        }
        if !self.fresh_process || rpc.method != "thread/resume" || self.metadata["transfer_id"].as_str().is_some_and(|id|!id.is_empty()) { return false }
        let request = if message.contains("Model provider") && message.contains("not found") && rpc.params.get("modelProvider").is_none() {
            let mut params = rpc.params.clone();
            params["modelProvider"] = json!("openai");
            self.rpc(rpc.operation_id.clone(),"thread/resume",params,Some(next.clone()),effects);
            return true;
        } else if message.contains("no rollout found") {
            tracing::warn!(session = %self.metadata["name"].as_str().unwrap_or("-"), thread_id = %self.thread_id, "Codex sem rollout para retomar; abrindo conversa nova (thread/start)");
            self.bootstrap_start()
        } else { return false };
        self.send(rpc.operation_id.clone(),request,Some(next.clone()),effects);
        true
    }

    fn thread_read(&self,include_turns:bool) -> ClientRequest {
        ClientRequest::ThreadRead(wire::ThreadReadParams { thread_id:self.thread_id.clone(),include_turns })
    }

    /// Só a rodada mais recente, sem itens: id e estado bastam para Orientar, Interromper e o corte.
    fn latest_turn(&self) -> ClientRequest {
        ClientRequest::ThreadTurnsList(wire::ThreadTurnsListParams { thread_id:self.thread_id.clone(),limit:Some(1),
            sort_direction:Some("desc".into()),items_view:Some("notLoaded".into()) })
    }

    /// O histórico inteiro na retomada está obsoleto no Codex: vai a página recente, que o motor hidrata.
    /// Sem estado das perguntas vindo de uma leitura inteira (vida de antes desta versão), lê tudo uma vez.
    fn paged(&self,params:wire::ThreadResumeParams) -> wire::ThreadResumeParams {
        if !self.async_questions.seeded { return params; }
        let page = wire::ThreadResumeInitialTurnsPageParams { limit:Some(RESUME_PAGE),items_view:Some("full".into()),sort_direction:Some("desc".into()) };
        wire::ThreadResumeParams { exclude_turns:true,initial_turns_page:Some(page),..params }
    }

    /// Sem `cwd` a lista vai vazia, e o Codex usa a pasta da sessão.
    fn skills_list(&self) -> ClientRequest {
        ClientRequest::SkillsList(wire::SkillsListParams { cwds:string(&self.metadata["cwd"]).into_iter().collect() })
    }

    fn terminate_after(&self,turn:&str) -> Option<Value> {
        let processes:Vec<_> = self.running_commands.values().filter(|command|command.turn == turn).map(|command|command.process.clone()).collect();
        (!processes.is_empty()).then(||json!({"kind":"terminate_after","processes":processes}))
    }

    pub fn write_interaction(&self,id:&str) -> Option<&ExpectedInteraction> { self.wires.get(id)?.interaction.as_ref() }

    pub fn interaction_source(&self,expected:&ExpectedInteraction) -> Option<ExpectedInteraction> {
        let native = expected.native_id(None).ok()?;
        let (semantic,thread,revision) = if let Some(native) = native.as_str().filter(|id|id.starts_with("async:")) {
            let (_,question) = self.async_questions.pending.iter().find(|(id,_)|id == native)?;
            (question.clone(),self.thread_id.as_str(),None)
        } else {
            let (id,request) = self.server_requests.iter().find(|(id,_)|json!(id) == native)?;
            (request.clone(),request["params"]["threadId"].as_str()?,Some(self.request_epochs.get(id)?.to_string()))
        };
        let (key,_) = self.interactions.as_ref()?;
        Some(ExpectedInteraction { binding:InteractionBinding { key:key.clone(),conversation:self.thread_id.clone(),generation:self.generation },
            target:native_target(expected.target.kind.clone(),thread,&native),interaction_id:expected.interaction_id.clone(),
            semantic,source_revision:revision })
    }

    pub fn interaction_write_error(&self,id:&str) -> Option<RuntimeError> {
        let expected = self.wires.get(id)?.interaction.as_ref()?;
        let check = || -> Result<(),RuntimeError> {
            if self.expected(&json!({"interaction_id":expected.interaction_id}))? != *expected { return Err(runtime_error(InteractionError::Changed)); }
            let native = expected.native_id(None).map_err(runtime_error)?;
            if let Some(native) = native.as_str().filter(|id|id.starts_with("async:")) {
                let (_,question) = self.async_questions.pending.iter().find(|(id,_)|id == native).ok_or_else(||runtime_error(InteractionError::Changed))?;
                return expected.check(&native_target(InteractionKind::Question,&self.thread_id,&json!(native)),question,None).map_err(runtime_error);
            }
            let (id,request) = self.server_requests.iter().find(|(id,_)|json!(id) == native).ok_or_else(||runtime_error(InteractionError::Changed))?;
            let thread = request["params"]["threadId"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Unavailable))?;
            let revision = self.request_epochs.get(id).ok_or_else(||runtime_error(InteractionError::Changed))?.to_string();
            expected.check(&native_target(expected.target.kind.clone(),thread,&native),request,Some(&revision)).map_err(runtime_error)
        };
        check().err()
    }

    pub fn set_interactions(&mut self,key:String,store:Arc<InteractionStore>) -> Result<(),RuntimeError> {
        self.interactions = Some((key,store));
        self.bind_interactions()
    }

    fn bind_interactions(&self) -> Result<(),RuntimeError> {
        if !self.thread_id.is_empty() && let Some((key,store)) = &self.interactions {
            store.bind(&InteractionBinding { key:key.clone(),conversation:self.thread_id.clone(),generation:self.generation }).map_err(runtime_error)?;
        }
        Ok(())
    }

    fn expected(&self,payload:&Value) -> Result<ExpectedInteraction,RuntimeError> {
        let supplied = payload["interaction_id"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Missing))?;
        let (key,store) = self.interactions.as_ref().filter(|_|!self.thread_id.is_empty()).ok_or_else(||runtime_error(InteractionError::Unavailable))?;
        store.expected(&InteractionBinding { key:key.clone(),conversation:self.thread_id.clone(),generation:self.generation },Some(supplied)).map_err(runtime_error)
    }

    pub fn request_revision(&self,id:&RequestId) -> Option<String> { self.request_epochs.get(id).map(u64::to_string) }

    fn check_request(&self,expected:&ExpectedInteraction,kind:InteractionKind,id:&RequestId,request:&Value) -> Result<(),RuntimeError> {
        if self.answering.contains(id) { return Err(runtime_error(InteractionError::Changed)); }
        let revision = self.request_epochs.get(id).ok_or_else(||runtime_error(InteractionError::Unavailable))?.to_string();
        let thread = request["params"]["threadId"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Unavailable))?;
        expected.check(&native_target(kind,thread,&json!(id)),request,Some(&revision)).map_err(runtime_error)
    }

    pub fn command(&mut self,command:RuntimeCommand,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        // Reiniciar é a saída de um turno que nunca fecha e de um processo caído: vale trabalhando e morto.
        if self.headless && command.kind == OperationKind::Restart {
            return Ok(vec![Effect::Respawn { operation_id:command.operation_id,reason:"restart".into(),patch:Value::Null,reply:json!({}) }]);
        }
        // O processo com terminal é da TUI: o que depende de relançá-lo nunca sai daqui.
        if !self.headless && relaunches(command.kind) {
            return Err(RuntimeError::new(TERMINAL_RELAUNCH,"o Codex com terminal não é relançado pelo Hangar; faça isso na TUI"));
        }
        // Processo caído que não voltou: o modo vai ao arquivo da sessão e vale na próxima subida, como no
        // Python; a resposta espera a gravação.
        if self.headless && !self.alive && command.kind == OperationKind::SetPermissionMode {
            let mode = known_mode(&command.payload)?;
            if self.mode_write.is_some() { return Err(RuntimeError::new("erro_permissao_ocupada","a troca de permissão anterior ainda está sendo gravada")); }
            let mut effects = Vec::new();
            self.mode_write = Some((RequestId::String(String::new()),command.operation_id,mode.into()));
            let patch = self.policy("session.patch_meta",json!({"permission_mode":mode}),&mut effects);
            if let Some(write) = self.mode_write.as_mut() { write.0 = patch; }
            self.changed(&mut effects,false);
            return Ok(effects);
        }
        if !self.alive { return Err(error("runtime sem terminal indisponível")); }
        if self.headless && self.rpc.values().any(|rpc|rpc.continuation.as_ref().is_some_and(|next|
            matches!(next["kind"].as_str(),Some("clear_thread" | "clear_ready"))))
            && matches!(command.kind,OperationKind::Clear | OperationKind::SetModel | OperationKind::SetEffort | OperationKind::SetServiceTier | OperationKind::SetMode | OperationKind::SetPermissionMode) {
            return Err(error("Espere o /clear terminar antes de mudar a configuração da conversa."));
        }
        // Catálogo fechado do terminal: as mesmas transformações do sem terminal, sem a tabela de
        // aprovação/sandbox dele (já ausente nos ramos abaixo quando `headless` é falso).
        if !self.headless && !terminal_operation(command.kind) {
            return Err(RuntimeError::new(TERMINAL_UNSUPPORTED,"operação não atendida no Codex com terminal"));
        }
        let id = command.operation_id;
        let payload = command.payload;
        let mut effects = Vec::new();
        match command.kind {
            OperationKind::ReadSubagent | OperationKind::SubagentMessage => self.subagent_command(id,command.kind,&payload,&mut effects)?,
            OperationKind::Input => {
                if !self.deliverable() { return Ok(vec![Effect::Reply { operation_id:id,disposition:Disposition::Deferred,payload:json!({}) }]); }
                if payload["skill_name"].is_string() && payload["skill_lookup_done"] != true {
                    let next = json!({"kind":"skill_lookup","parent":id,"command":{"operation_id":id,"kind":"input","payload":payload}});
                    self.send(format!("{id}:skills"),self.skills_list(),Some(next),&mut effects);
                    self.changed(&mut effects,false);
                    return Ok(effects);
                }
                payload["text"].as_str().ok_or_else(||error("mensagem sem texto"))?;
                // Sem `summary` o pensamento sai cifrado no rollout e não há o que mostrar. Com terminal
                // aprovação e resumo são da TUI: reenviar a tabela do sem-terminal sobrescreveria o `/permissions` dela.
                let request = self.input_request(&payload);
                self.send(id,request,None,&mut effects);
            }
            OperationKind::Steer => {
                if payload["skill_name"].is_string() && payload["skill_lookup_done"] != true {
                    let next = json!({"kind":"skill_lookup","parent":id,"command":{"operation_id":id,"kind":"steer","payload":payload}});
                    self.send(format!("{id}:skills"),self.skills_list(),Some(next),&mut effects);
                    self.changed(&mut effects,false);
                    return Ok(effects);
                }
                let text = payload["text"].as_str().filter(|s|!s.trim().is_empty()).ok_or_else(||error("a orientação não pode estar vazia"))?;
                let Some(turn) = payload["turn_id"].as_str().or(self.turn_id.as_deref()) else {
                    // Adotada no meio do turno o `resume` pode vir sem o id: ele sai da rodada mais recente.
                    if !self.in_progress || payload["turn_read"] == true { return Err(error("não há turno em andamento para orientar")); }
                    let next = json!({"kind":"steer","parent":id,"command":{"operation_id":id,"kind":"steer","payload":payload}});
                    self.send(format!("{id}:read"),self.latest_turn(),Some(next),&mut effects);
                    self.changed(&mut effects,false);
                    return Ok(effects);
                };
                if !self.in_progress { return Err(error("não há turno em andamento para orientar")); }
                let request = ClientRequest::TurnSteer(wire::TurnSteerParams { thread_id:self.thread_id.clone(),
                    expected_turn_id:turn.into(),input:input_of(&payload,text) });
                self.send(id,request,None,&mut effects);
            }
            OperationKind::Interrupt => {
                if let Some(turn) = self.turn_id.clone() {
                    let next = self.terminate_after(&turn);
                    self.send(id,ClientRequest::TurnInterrupt(wire::TurnInterruptParams { thread_id:self.thread_id.clone(),turn_id:turn }),next,&mut effects);
                } else {
                    self.send(format!("{id}:read"),self.latest_turn(),Some(json!({"kind":"interrupt","parent":id})),&mut effects);
                }
            }
            OperationKind::TerminateTerminal => {
                // Só um comando que o ator vê rodando: o `item/completed` dele é o que tira da lista.
                let process = payload["process_id"].as_str().filter(|process|self.running_commands.values().any(|command|command.process == *process))
                    .ok_or_else(||error("esse comando já terminou"))?.to_owned();
                self.send(id,ClientRequest::ThreadBackgroundTerminalsTerminate(wire::ThreadBackgroundTerminalsTerminateParams {
                    thread_id:self.thread_id.clone(),process_id:process }),None,&mut effects);
            }
            OperationKind::Compact => {
                // Sem assinatura o fim da compactação não chega e a sessão ficaria "Compactando…".
                if !self.idle() || !self.headless && !self.subscribed { return Err(self.compact_blocker()); }
                self.send(id,ClientRequest::ThreadCompactStart(wire::ThreadCompactStartParams { thread_id:self.thread_id.clone() }),None,&mut effects);
            }
            OperationKind::Clear => {
                if !self.idle() { return Err(error("Espere o Codex terminar e responda às perguntas antes de limpar a conversa.")); }
                self.cancel_subagent_calls(&mut effects);
                let next = json!({"kind":"clear_thread","parent":id,"effort":self.effort,"mode":self.mode});
                self.send(format!("{id}:thread"),self.bootstrap_start(),Some(next),&mut effects);
                self.ready = false;
            }
            OperationKind::ListModels => self.send(id,ClientRequest::ModelList(Default::default()),None,&mut effects),
            OperationKind::ListSkills => self.send(id,self.skills_list(),None,&mut effects),
            OperationKind::CodexSlash => self.slash_command(id,payload["text"].as_str().unwrap_or(""),&mut effects)?,
            OperationKind::ReadRateLimits => self.send(id,ClientRequest::AccountRateLimitsRead,None,&mut effects),
            OperationKind::ReadSettings => self.send(id,self.thread_read(payload["include_turns"].as_bool().unwrap_or(false)),None,&mut effects),
            OperationKind::RefreshHooks => {
                if !self.trust_synced_hooks(Some(&id),false,&mut effects) { return Err(error("A recarga dos hooks já está em andamento; tente novamente.")); }
                self.hook_trust_settled = false;
            }
            OperationKind::SetModel | OperationKind::SetEffort => {
                // Campo presente no pedido vence o atual; `null` no pedido limpa.
                let pick = |key:&str,current:&Option<String>|payload.get(key).map_or_else(||current.clone(),|value|string(value));
                let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:self.thread_id.clone(),
                    model:Some(pick("model",&self.model)),effort:Some(pick("effort",&self.effort)),..Default::default() });
                self.send(id,request,None,&mut effects);
            }
            OperationKind::SetServiceTier => {
                let tier = payload["service_tier"].as_str().filter(|tier|["priority","default"].contains(tier))
                    .ok_or_else(||error("Escolha Fast inválida"))?;
                if !payload.as_object().is_some_and(|fields|fields.len() == 1) { return Err(error("Escolha Fast inválida")); }
                // Com terminal basta a conexão: antes do 1º turno a assinatura não cola, e a confirmação vem do aviso da thread.
                let usable = if self.headless { self.ready } else { self.connected };
                if !usable || self.thread_id.is_empty() { return Err(error("Sessão Codex indisponível")); }
                if self.service_tier_pending.is_some() { return Err(error("Uma escolha Fast ainda está aguardando confirmação")); }
                // Sem mudança o Codex não avisa nada e a espera só estouraria o prazo; None ainda não foi lido.
                if self.service_tier.as_deref() == Some(tier) {
                    return Ok(vec![Effect::Reply { operation_id:id,disposition:Disposition::Accepted,payload:json!({"service_tier":tier}) }]);
                }
                self.service_tier_pending = Some(ServiceTierChange { operation_id:id.clone(),thread_id:self.thread_id.clone(),model:self.model.clone(),
                    tier:tier.into(),deadline:clock.monotonic_s+10.0,acknowledged:false,candidate:false,verifying:false });
                if tier != "default" {
                    self.send(format!("{id}:catalog"),ClientRequest::ModelList(Default::default()),Some(json!({"kind":"service_tier_catalog","parent":id})),&mut effects);
                } else { self.send_service_tier(&mut effects); }
            }
            OperationKind::SetMode => {
                let mode = payload["mode"].as_str().filter(|mode|["default","plan"].contains(mode)).ok_or_else(||error("modo Codex inválido"))?;
                self.send(format!("{id}:settings"),self.thread_read(false),Some(json!({"kind":"set_mode","parent":id,"mode":mode})),&mut effects);
            }
            OperationKind::Select => {
                let expected = self.expected(&payload)?;
                let (request_id,request) = self.server_requests.iter().find(|(id,request)|is_card(request)
                    && request["params"]["threadId"].as_str().is_some_and(|thread| native_target(InteractionKind::Approval,thread,&json!(id)) == expected.target))
                    .cloned().ok_or_else(||runtime_error(InteractionError::Changed))?;
                self.check_request(&expected,InteractionKind::Approval,&request_id,&request)?;
                let option = payload["option"].as_u64().ok_or_else(||error("opção inválida"))?;
                let invalid = || invalid_answer("opção inválida");
                let result = match request["method"].as_str().unwrap_or("") {
                    "item/permissions/requestApproval" => {
                        let granted = request["params"]["permissions"].clone();
                        match option {
                            1 => json!({"permissions":granted,"scope":"turn"}),
                            2 => json!({"permissions":granted,"scope":"session"}),
                            3 => json!({"permissions":{},"scope":"turn"}),
                            _ => return Err(invalid()),
                        }
                    }
                    ELICITATION => match option { 1=>json!({"action":"accept"}),2=>json!({"action":"cancel"}),_=>return Err(invalid()) },
                    // Só as opções do cartão; comando ilegível não tem o "Sempre".
                    _ => json!({"decision":match option { 1=>"accept",2=>"decline",3 if !unreadable_command(&request)=>"acceptForSession",_=>return Err(invalid()) }}),
                };
                self.answer(id.clone(),request_id,result,None,&mut effects)?;
                self.wires.get_mut(&id).unwrap().interaction = Some(expected);
            }
            OperationKind::AnswerQuestions => {
                let expected = self.expected(&payload)?;
                let request_id:RequestId = serde_json::from_value(expected.native_id(payload.get("request_id")).map_err(runtime_error)?)
                    .map_err(|_|runtime_error(InteractionError::Changed))?;
                if let RequestId::String(request) = &request_id {
                    if request.starts_with("async:") {
                        let question = self.async_questions.pending.iter().find(|(key,_)|key == request).map(|(_,q)|q.clone()).ok_or_else(||invalid_answer("a pergunta já foi respondida ou pertence a outra conversa"))?;
                        expected.check(&native_target(InteractionKind::Question,&self.thread_id,&json!(request_id)),&question,None).map_err(runtime_error)?;
                        let response = question_response(&question,&payload["answers"])?;
                        let answer = response["answers"]["answer"]["answers"][0].as_str().unwrap_or("");
                        let text = format!("> {}\n\n{answer}",question["questions"][0]["question"].as_str().unwrap_or(""));
                        if !self.headless {
                            // A fila persiste antes da escrita, inclusive quando a resposta orienta o turno atual.
                            if let Some(existing) = self.reservations.iter().find(|r|r.reservation.request_id == *request) {
                                if existing.state == ReservationState::Reserving { return Err(error("a resposta anterior ainda está sendo registrada")); }
                                return Ok(vec![Effect::Reply { operation_id:id,disposition:Disposition::Unknown,payload:existing.reservation.reply_payload() }]);
                            }
                            self.counter += 1;
                            let entry_id = format!("async-answer:{}:{}",self.generation,self.counter);
                            let reservation = ReservedAsyncAnswer { request_id:request.clone(),interaction_id:expected.interaction_id.clone(),
                                entry_id:entry_id.clone(),operation_id:entry_id,text,
                                steer_turn: (payload["steer"] == true && self.in_progress).then(||self.turn_id.clone()).flatten() };
                            let command = Self::async_answer_command(&reservation,&self.thread_id,self.generation);
                            self.reservations.push(Reservation { reservation:reservation.clone(),state:ReservationState::Reserving });
                            effects.push(Effect::ReserveAsyncAnswer { operation_id:id,reservation,command });
                            self.changed(&mut effects,false);
                            return Ok(effects);
                        }
                        let next = json!({"kind":"async_answer","request_id":request,"text":text});
                        let input = vec![json!({"type":"text","text":text})];
                        let request = if payload["steer"] == true && self.in_progress {
                            let turn = self.turn_id.clone().ok_or_else(||error("não foi possível confirmar o turno da resposta"))?;
                            ClientRequest::TurnSteer(wire::TurnSteerParams { thread_id:self.thread_id.clone(),expected_turn_id:turn,input })
                        } else { ClientRequest::TurnStart(wire::TurnStartParams { thread_id:self.thread_id.clone(),
                            approval_policy:None,summary:None,input }) };
                        self.send(id.clone(),request,Some(next),&mut effects);
                        self.wires.get_mut(&id).unwrap().interaction = Some(expected);
                        self.changed(&mut effects,true);
                        return Ok(effects);
                    }
                }
                let (_,request) = self.server_requests.iter().find(|(key,_)|key == &request_id)
                    .ok_or_else(||runtime_error(InteractionError::Changed))?;
                self.check_request(&expected,InteractionKind::Question,&request_id,request)?;
                let question = Self::question_for(&request_id,request).ok_or_else(||runtime_error(InteractionError::Changed))?;
                let mut response = question_response(&question,&payload["answers"])?;
                if let Some(fields) = self.server_requests.iter().find(|(key,_)|key == &request_id).and_then(|(_,r)|form_fields(r)) {
                    response = json!({"action":"accept","content":form_content(&fields,&response)?});
                }
                self.answer(id.clone(),request_id,response,None,&mut effects)?;
                self.wires.get_mut(&id).unwrap().interaction = Some(expected);
            }
            OperationKind::SkipQuestion => {
                let expected = self.expected(&payload)?;
                let request_id:RequestId = serde_json::from_value(expected.native_id(payload.get("request_id")).map_err(runtime_error)?)
                    .map_err(|_|runtime_error(InteractionError::Changed))?;
                if let Some((_,request)) = self.server_requests.iter().find(|(key,request)|key == &request_id && form_fields(request).is_some()) {
                    self.check_request(&expected,InteractionKind::Question,&request_id,request)?;
                    self.answer(id.clone(),request_id,json!({"action":"cancel"}),None,&mut effects)?;
                    self.wires.get_mut(&id).unwrap().interaction = Some(expected);
                } else {
                    let RequestId::String(request) = request_id else { return Err(runtime_error(InteractionError::Changed)); };
                    let (_,question) = self.async_questions.pending.iter().find(|(key,_)|key == &request).ok_or_else(||runtime_error(InteractionError::Changed))?;
                    expected.check(&native_target(InteractionKind::Question,&self.thread_id,&json!(request)),question,None).map_err(runtime_error)?;
                    if self.skips.values().any(|(_,skipping)|*skipping == request) { return Err(invalid_answer("a pergunta já está sendo pulada")); }
                    // Sem escrita nativa, o "Pular" só existe no arquivo da sessão: grava antes de esconder e só
                    // então responde, como no Python; a vista já leva a lista nova para o patch não sair velho.
                    self.async_questions.skipped.insert(request.clone());
                    let patch = self.policy("session.patch_meta",json!({"skipped_async_questions":self.async_questions.skipped}),&mut effects);
                    self.skips.insert(patch,(id,request));
                }
            }
            OperationKind::DispatchAsyncAnswer => {
                if self.headless { return Err(error("operação interna do Codex com terminal")); }
                let supplied:ReservedAsyncAnswer = serde_json::from_value(payload.clone()).map_err(|_|error("reserva de resposta inválida"))?;
                let found = self.reservations.iter().position(|r|r.reservation == supplied);
                let usable = found.filter(|&index|matches!(self.reservations[index].state,ReservationState::Reserved | ReservationState::Waiting) && id == supplied.operation_id
                    && payload["thread_id"] == self.thread_id.as_str() && payload["generation"].as_u64() == Some(self.generation)
                    && self.async_pending(&supplied.request_id));
                let Some(_) = usable else {
                    // Pergunta encerrada, outra conversa ou reserva desconhecida: a entrada sai da fila sem turno.
                    if let Some(index) = found.filter(|&index|matches!(self.reservations[index].state,ReservationState::Reserved | ReservationState::Waiting)) { self.reservations.remove(index); }
                    return Ok(vec![Effect::Reply { operation_id:id,disposition:Disposition::Rejected,
                        payload:json!({"error":"a pergunta já foi respondida ou pertence a outra conversa","reservation":"invalid"}) }]);
                };
                if !self.async_answer_ready(&supplied) || self.in_progress && found.is_some_and(|index|self.reservations[index].state == ReservationState::Waiting) {
                    return Ok(vec![Effect::Reply { operation_id:id,disposition:Disposition::Deferred,payload:json!({}) }]);
                }
                self.set_reservation(&supplied.entry_id,ReservationState::Dispatching);
                let next = json!({"kind":"async_answer","reserved":true,"request_id":supplied.request_id,"text":supplied.text,"entry_id":supplied.entry_id});
                let input = vec![json!({"type":"text","text":supplied.text})];
                let request = if self.in_progress {
                    ClientRequest::TurnSteer(wire::TurnSteerParams { thread_id:self.thread_id.clone(),
                        expected_turn_id:supplied.steer_turn.clone().unwrap(),input })
                } else { ClientRequest::TurnStart(wire::TurnStartParams { thread_id:self.thread_id.clone(),
                    approval_policy:None,summary:None,input }) };
                self.send(id,request,Some(next),&mut effects);
            }
            OperationKind::SetPermissionMode => {
                let mode = known_mode(&payload)?;
                // Uma troca por vez: a resposta de uma anterior desfaria a escolha mais nova.
                if self.permission_resync || self.rpc.values().any(|rpc|!rpc.timed_out
                    && rpc.continuation.as_ref().is_some_and(|next|matches!(next["kind"].as_str(),Some("permission_live" | "permission_resync")))) {
                    return Err(RuntimeError::new("erro_permissao_ocupada","outra troca de permissão ainda espera a confirmação do Codex"));
                }
                // O `approvalPolicy` vale no próximo turno; o sandbox troca na conversa, sem subir o processo de
                // novo (o terminal nem chega aqui: `relaunches`). Vale do próximo turno em diante, por isso a troca
                // com turno rodando é recusada: o turno em andamento seguiria no sandbox antigo.
                if sandbox(mode) != sandbox(self.launch_mode()) {
                    if !self.ready || !self.turn_known { return Err(error("não foi possível confirmar o estado do turno; permissão mantida")); }
                    // Turno pedido e ainda sem resposta também conta: ele começaria no sandbox antigo e ficaria nele.
                    let starting = self.rpc.values().any(|rpc|!rpc.timed_out && (rpc.params["threadId"] == self.thread_id
                        && matches!(rpc.method.as_str(),"turn/start" | "turn/steer" | "thread/compact/start")
                        || rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "skill_lookup")));
                    if self.in_progress || starting || !self.server_requests.is_empty() || !self.skill_preparations.is_empty() {
                        return Err(RuntimeError::new("erro_permissao_ocupada","a sessão está trabalhando; espere ela terminar para mudar o sandbox"));
                    }
                    let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:self.thread_id.clone(),
                        approval_policy:Some(approval(mode).into()),sandbox_policy:Some(wire::SandboxPolicyKind { kind:sandbox_policy(mode).into() }),
                        ..Default::default() });
                    self.send(id,request,Some(json!({"kind":"permission_live","mode":mode,"thread":self.thread_id})),&mut effects);
                    self.changed(&mut effects,true);
                    return Ok(effects);
                }
                self.permission_mode = Some(mode.into());
                self.policy("session.patch_meta",json!({"permission_mode":mode}),&mut effects);
                effects.push(Effect::Reply { operation_id:id,disposition:Disposition::Accepted,payload:json!({"current":mode}) });
            }
            _ => return Err(error("operação não suportada pelo Codex")),
        }
        self.changed(&mut effects,true);
        Ok(effects)
    }

    fn answer(&mut self,operation_id:String,request_id:RequestId,result:Value,rpc_error:Option<Value>,effects:&mut Vec<Effect>) -> Result<(),RuntimeError> {
        if !self.answering.insert(request_id.clone()) { return Err(error("pedido já está sendo respondido")); }
        self.wires.insert(operation_id.clone(),Wire { interaction:None,request_id:None,server_request:Some(request_id.clone()),
            server_epoch:self.request_epochs.get(&request_id).copied(),final_result:false });
        let frame = if let Some(error) = rpc_error { json!({"jsonrpc":"2.0","id":request_id,"error":error}) }
            else { json!({"jsonrpc":"2.0","id":request_id,"result":result}) };
        effects.push(Effect::Write { operation_id:Some(operation_id),frame });
        Ok(())
    }

    pub fn apply(&mut self,input:EngineInput,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        let result = self.apply_input(input,clock);
        self.stamp_turn();
        result
    }

    /// Como o Python ao ver `working` vindo do stream ou da retomada: turno sem início conhecido conta
    /// a partir de agora, senão seguraria o envio para sempre (ou expiraria na hora).
    fn stamp_turn(&mut self) {
        if !self.in_progress { self.in_progress_since = None; }
        else if !self.headless && self.in_progress_since.is_none() { self.in_progress_since = Some(self.clock.monotonic_s); }
    }

    fn apply_input(&mut self,input:EngineInput,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        let mut effects = Vec::new();
        self.expire_service_tier(&mut effects);
        match input {
            EngineInput::Line(line) => {
                if line.get("method").is_some() { self.notification(line,&mut effects)?; }
                else if line.get("id").is_some() { self.reply(line,&mut effects)?; }
                else if line["type"] == "cano_saiu" {
                    super::actor::report_crash("headless_caiu",&self.state.session,&line,self.in_progress);
                    self.alive = false; self.in_progress = false; self.ready = false; self.clear_preview(&mut effects);
                    for unread in std::mem::take(&mut self.unread) { effects.push(Effect::Redeliver { operation_id:unread.operation_id,text:unread.text }); }
                    self.open_items.clear();
                    self.connected = false; self.subscribed = false; self.subscribe_due = None;
                    // Os comandos morrem com o app-server: o Encerrar deles não teria a quem pedir.
                    self.running_commands.clear(); self.publish_output(&mut effects);
                    // Fim da vida da conexão terminal: resposta tardia a pedido desta vida não é transplantada.
                    if !self.headless { self.server_requests.clear(); self.answering.clear(); self.request_epochs.clear(); }
                    self.finish_service_tier(Disposition::Unknown,json!({"error":"O Codex desconectou antes de confirmar Fast"}),&mut effects);
                    self.state.problema = Some("headless_caiu".into()); self.changed(&mut effects,true);
                }
            }
            EngineInput::WriteAck { operation_id,outcome } => {
                if outcome != WriteOutcome::Written && self.service_tier_pending.as_ref().is_some_and(|pending|
                    pending.operation_id == operation_id || self.rpc.values().any(|rpc|rpc.operation_id == operation_id
                        && rpc.continuation.as_ref().is_some_and(|next|next["parent"] == pending.operation_id))) {
                    self.finish_service_tier(if outcome == WriteOutcome::NotWritten { Disposition::Rejected } else { Disposition::Unknown },
                        json!({"write_outcome":outcome}),&mut effects);
                }
                if let Some(wire) = self.wires.get_mut(&operation_id) {
                    if wire.final_result { return Ok(effects); }
                    if wire.request_id.is_some() && outcome == WriteOutcome::Written { return Ok(effects); }
                    let server = wire.server_request.clone();
                    let server_epoch = wire.server_epoch;
                    let request_id = wire.request_id.clone();
                    wire.final_result = outcome != WriteOutcome::Unknown;
                    let answered = server.is_some();
                    if let Some(id) = server {
                        if outcome == WriteOutcome::NotWritten && self.request_epochs.get(&id).copied() == server_epoch { self.answering.remove(&id); }
                        // Recusa automática que não chegou: o turno pode ficar preso esperando por ela, e a pessoa precisa saber.
                        let refused = self.server_requests.iter().find(|(key,_)|key == &id).filter(|(_,request)|unsupported_notice(request).is_some())
                            .and_then(|(_,request)|request["method"].as_str()).map(str::to_owned);
                        if let Some(method) = refused.filter(|_|self.headless && outcome != WriteOutcome::Written) {
                            let why = if outcome == WriteOutcome::NotWritten { "não foi escrita" } else { "sem confirmação" };
                            self.policy("local_output",json!({"text":format!("O Codex pediu `{method}`, que a sessão sem terminal não atende, e a recusa não chegou nele ({why}). O turno pode ficar preso; interrompa se não andar.")}),&mut effects);
                        }
                        // Com terminal a escrita não decide nada: a TUI pode ter respondido antes, e o pedido só sai no `serverRequest/resolved`.
                        if self.headless && outcome == WriteOutcome::Written && self.request_epochs.get(&id).copied() == server_epoch {
                            let notice = self.server_requests.iter().find(|(key,_)|key == &id).and_then(|(_,request)|unsupported_notice(request));
                            self.server_requests.retain(|(key,_)|key != &id); self.answering.remove(&id); self.request_epochs.remove(&id);
                            if let Some(text) = notice { self.policy("local_output",json!({"text":text}),&mut effects); }
                        }
                    }
                    let reserved = request_id.as_ref().and_then(|id|self.rpc.get(id)).and_then(reserved_entry);
                    let input = request_id.as_ref().and_then(|id|self.rpc.get(id)).is_some_and(input_turn);
                    let skill = request_id.as_ref().and_then(|id|self.rpc.get(id)).and_then(skill_parent);
                    if let Some(id) = request_id.as_ref().filter(|id|self.rpc.get(*id).is_some_and(is_slash_rpc)) {
                        // Sem recibo, a resposta tardia fica sem continuação e o RPC sai sem depender de outro prazo.
                        self.rpc.remove(id);
                        if let Some(wire) = self.wires.get_mut(&operation_id) { wire.final_result = true; }
                    }
                    let agent_parent = request_id.as_ref().and_then(|id|self.rpc.get_mut(id)).and_then(|rpc| {
                        let next=rpc.continuation.as_ref().filter(|next|next["kind"].as_str().is_some_and(|kind|kind.starts_with("subagent_")))?;
                        let parent=next["parent"].as_str()?.to_owned();
                        // Sem prova de escrita, uma leitura tardia não pode mandar texto depois da recusa ao app.
                        rpc.timed_out=true;
                        Some(parent)
                    });
                    if outcome == WriteOutcome::NotWritten {
                        // Assinatura que nem saiu tenta de novo na espera crescente, senão a sessão ficaria surda calada.
                        if let Some(id) = request_id { if self.rpc.remove(&id).is_some_and(|rpc|subscribe_rpc(&rpc)) { self.schedule_subscribe(); } }
                    }
                    let disposition = if answered {
                        match (outcome,self.headless) {
                            (WriteOutcome::NotWritten,_) => Disposition::Rejected,
                            (WriteOutcome::Unknown,_) => Disposition::Unknown,
                            (WriteOutcome::Written,false) => Disposition::Unknown,
                            (WriteOutcome::Written,true) => Disposition::Accepted,
                        }
                    } else {
                        match outcome { WriteOutcome::Written=>Disposition::Accepted,
                            // Reserva que não saiu volta à fila pela mesma operação; a pergunta é conferida de novo.
                            WriteOutcome::NotWritten if reserved.is_some() || input => Disposition::Deferred,
                            WriteOutcome::NotWritten=>Disposition::Rejected,WriteOutcome::Unknown=>Disposition::Unknown }
                    };
                    if let Some(entry) = &reserved {
                        self.set_reservation(entry,if outcome == WriteOutcome::NotWritten { ReservationState::Reserved } else { ReservationState::Uncertain });
                    }
                    let mut payload = json!({"write_outcome":outcome});
                    if answered && !self.headless { payload["decision_confirmed"] = json!(false); }
                    if let Some(parent) = skill.filter(|_|outcome == WriteOutcome::NotWritten) {
                        effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Deferred,payload:payload.clone() });
                    }
                    if let Some(parent) = agent_parent.filter(|parent|*parent != operation_id) {
                        effects.push(Effect::Reply { operation_id:parent,disposition,payload:payload.clone() });
                    }
                    effects.push(Effect::Reply { operation_id,disposition,payload });
                    self.changed(&mut effects,true);
                }
            }
            EngineInput::Tick => {
                if self.permission_resync && self.headless && self.sendable() && !self.in_progress && clock.monotonic_s >= self.permission_resync_at {
                    self.permission_resync = false;
                    let mode = self.launch_mode().to_owned();
                    self.counter += 1;
                    self.rpc(format!("permission_resync:{}:{}",self.generation,self.counter),"thread/settings/update",
                        json!({"threadId":self.thread_id,"sandboxPolicy":{"type":sandbox_policy(&mode)},"approvalPolicy":approval(&mode)}),
                        Some(json!({"kind":"permission_resync","mode":mode})),&mut effects);
                }
                if self.output_due.is_some_and(|due|clock.monotonic_s >= due) { self.publish_output(&mut effects); }
                if let Some(text) = self.preview.tick(clock.monotonic_s) { self.publish(text,&mut effects); }
                if let Some(text) = self.thinking.tick(clock.monotonic_s) { self.publish_on("thinking",text,&mut effects); }
                // Sai do mapa antes de repetir: a resposta tardia da primeira não abre a conversa duas vezes.
                let late = self.rpc.iter().find(|(_,rpc)|self.alive && !rpc.timed_out && clock.monotonic_s >= rpc.deadline && can_resume_lean(rpc)).map(|(id,_)|id.clone());
                if let Some(rpc) = late.and_then(|id|self.rpc.remove(&id)) {
                    if let Some(wire) = self.wires.get_mut(&rpc.operation_id) { wire.final_result = true; }
                    self.resume_lean(&rpc,Disposition::Unknown,"thread/resume sem resposta",&mut effects);
                }
                let transfer = self.metadata["transfer_id"].as_str().is_some_and(|id|!id.is_empty());
                // Processo morto já tem o motivo da queda na tela: o prazo dos pedidos dele não o troca.
                let alive = self.alive;
                let mut opening_lost = None;
                let mut effort_lost = None;
                let mut subscribe_lost = false;
                let mut uncertain = Vec::new();
                let mut trust_expired = false;
                let mut early_expired = false;
                let mut sandbox_uncertain = false;
                let mut resync_expired = false;
                for rpc in self.rpc.values_mut() {
                    if !rpc.timed_out && clock.monotonic_s >= rpc.deadline {
                        rpc.timed_out = true;
                        let hook_trust = rpc.continuation.as_ref().filter(|next|next["kind"] == "hook_trust");
                        if hook_trust.is_some_and(|next|next["early"] == true) {
                            tracing::warn!(session=%self.state.session,method=%rpc.method,"codex: reaprovação antecipada sem resposta");
                            early_expired = true;
                        }
                        // Troca de sandbox sem resposta pode ter valido: conta como não feita e o modo gravado é reaplicado.
                        sandbox_uncertain |= rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "permission_live");
                        resync_expired |= rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "permission_resync");
                        trust_expired |= hook_trust.is_some_and(|next|next["early"] != true);
                        let effort = alive && !transfer && rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "bootstrap_ready");
                        if alive && !effort && opening_rpc(rpc) { opening_lost = Some(rpc.method.clone()); }
                        subscribe_lost |= subscribe_rpc(rpc) && rpc.params["threadId"] == self.thread_id.as_str();
                        uncertain.extend(reserved_entry(rpc));
                        if in_queue(rpc) { effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Unknown,payload:json!({"error":"RPC sem resposta"}) }); }
                        if let Some(parent) = rpc.continuation.as_ref().and_then(|next|next["parent"].as_str()) {
                            // Ler o catálogo não escreve nada no turno: a mensagem volta à fila em vez de ficar incerta.
                            let disposition = if skill_parent(rpc).is_some() { Disposition::Deferred } else { Disposition::Unknown };
                            if effort { effort_lost = Some(parent.to_owned()); }
                            else { effects.push(Effect::Reply { operation_id:parent.into(),disposition,payload:json!({"error":"preparação sem resposta"}) }); }
                        }
                    }
                }
                // A resposta tardia de um controle local nunca inicia outra escrita nem prende os controles de ociosidade.
                let wires = &mut self.wires;
                self.rpc.retain(|request_id,rpc| {
                    let expired = rpc.timed_out && is_slash_rpc(rpc);
                    if expired && let Some(wire) = wires.get_mut(&rpc.operation_id)
                        && wire.request_id.as_ref() == Some(request_id) { wire.final_result = true; }
                    !expired
                });
                for entry in uncertain { self.set_reservation(&entry,ReservationState::Uncertain); }
                if early_expired { self.early_trust_unanswered = true; }
                if sandbox_uncertain { self.permission_resync = true; self.permission_resync_at = clock.monotonic_s; }
                if resync_expired { self.permission_resync_failed(&mut effects); }
                // Reaprovação sem resposta: o hook que motivou continua recusado, e a conversa precisa saber.
                if trust_expired && !self.hook_trust_settled {
                    self.hook_trust_settled = true;
                    self.hook_notice("hook_failed","o Codex não respondeu à reaprovação dos hooks alterados",&mut effects);
                }
                // Sem terminal a sessão não fica pronta e segura a fila: o motivo aparece em vez de ela parecer ociosa.
                if let Some(method) = opening_lost {
                    tracing::warn!(session=%self.state.session,method=%method,"o Codex não respondeu à abertura da conversa");
                    self.opening_failed(&method,&format!("{method} sem resposta"),&mut effects);
                    self.changed(&mut effects,false);
                }
                if let Some(parent) = effort_lost { self.open_without_effort(&parent,"thread/settings/update sem resposta",&mut effects); }
                // Assinatura sem resposta é falha de protocolo, não "ainda sem rollout": aparece em vez de ficar ociosa.
                if subscribe_lost && !self.subscribed {
                    self.subscription_failed("thread/resume sem resposta",&mut effects);
                    self.changed(&mut effects,false);
                }
                if self.subscribe_due.is_some_and(|due|clock.monotonic_s >= due) {
                    self.subscribe(&mut effects);
                    self.changed(&mut effects,false);
                }
                if self.stall_due().is_some_and(|due|clock.monotonic_s >= due) && let Some(turn) = self.turn_id.clone() {
                    tracing::warn!(session=%self.state.session,turn=%turn,"codex: turno sem evento nenhum; parando para entregar o que ficou");
                    self.stall_stopped = Some(turn.clone());
                    self.counter += 1;
                    let operation_id = format!("stall:{}:{}",self.generation,self.counter);
                    let next = self.terminate_after(&turn);
                    self.send(operation_id,ClientRequest::TurnInterrupt(wire::TurnInterruptParams { thread_id:self.thread_id.clone(),turn_id:turn }),next,&mut effects);
                }
                if self.turn_probe_due().is_some_and(|due|clock.monotonic_s >= due) {
                    self.last_event = clock.monotonic_s;
                    self.counter += 1;
                    let operation_id = format!("turn-probe:{}:{}",self.generation,self.counter);
                    self.send(operation_id,self.thread_read(false),Some(json!({"kind":"turn_probe"})),&mut effects);
                }
                // Como o Python: só libera o envio, sem dar o turno por concluído nem reenviar; `>=` evita prazo que nunca vence.
                if self.unsubscribed_turn_due().is_some_and(|due|clock.monotonic_s >= due) {
                    tracing::warn!(session = %self.metadata["name"].as_str().unwrap_or("-"),
                        "codex: turno sem confirmação há 300s numa sessão NÃO assinada — liberando envio (sem rastreio de turno)");
                    self.in_progress = false; self.in_progress_since = None; self.lost_requests.clear();
                    self.changed(&mut effects,true);
                    effects.push(Effect::WakeQueue);
                }
            }
            EngineInput::PolicyResult { request_id,payload } => {
                if let Some((_,operation_id,mode)) = self.mode_write.take_if(|(patch,..)|*patch == request_id) {
                    self.policies.remove(&request_id);
                    if payload["updated"] == true {
                        self.permission_mode = Some(mode.clone());
                        effects.push(Effect::Reply { operation_id,disposition:Disposition::Accepted,payload:json!({"current":mode}) });
                    } else {
                        effects.push(Effect::Reply { operation_id,disposition:Disposition::Rejected,
                            payload:json!({"error":"não foi possível gravar o modo de permissão no arquivo da sessão","code":payload.get("error").cloned().unwrap_or(Value::Null)}) });
                    }
                    self.changed(&mut effects,true);
                    return Ok(effects);
                }
                if let Some((operation_id,question)) = self.skips.remove(&request_id) {
                    self.policies.remove(&request_id);
                    if payload["updated"] == true {
                        self.async_questions.resolve(&question);
                        effects.push(Effect::Reply { operation_id,disposition:Disposition::Accepted,payload:json!({}) });
                    } else {
                        self.async_questions.skipped.remove(&question);
                        effects.push(Effect::Reply { operation_id,disposition:Disposition::Rejected,
                            payload:json!({"error":"não foi possível gravar a pergunta pulada","skip_not_saved":true,"code":payload.get("error").cloned().unwrap_or(Value::Null)}) });
                    }
                    self.changed(&mut effects,true);
                    return Ok(effects);
                }
                if let Some(mut command) = self.skill_preparations.remove(&request_id) {
                    if let Some(skill) = payload["skill"].as_object() {
                        command.payload["input"].as_array_mut().ok_or_else(||error("entrada de skill inválida"))?
                            .push(json!({"type":"skill","name":skill.get("native_name"),"path":skill.get("path")}));
                    }
                    command.payload["skill_lookup_done"] = json!(true);
                    effects.extend(self.command(command,clock)?);
                    return Ok(effects);
                }
                if let Some(kind) = self.policies.remove(&request_id) {
                    if kind == "format_status" && self.last_format_request.as_ref() == Some(&request_id) {
                        self.state.status_line = string(&payload["status_line"]); self.changed(&mut effects,false);
                    }
                }
            }
        }
        Ok(effects)
    }

    fn reply(&mut self,line:Value,effects:&mut Vec<Effect>) -> Result<(),RuntimeError> {
        let id:RequestId = serde_json::from_value(line["id"].clone()).map_err(|_|error("ID RPC inválido"))?;
        let Some(rpc) = self.rpc.remove(&id) else { return Ok(()) };
        let already_initialized = rpc.method == "initialize" && line["error"]["message"].as_str()
            .is_some_and(|message|message.to_lowercase().contains("already initialized"));
        if let Some(wire) = self.wires.get_mut(&rpc.operation_id) { wire.final_result = true; }
        if rpc.continuation.as_ref().is_some_and(|next|next["kind"].as_str().is_some_and(|kind|kind.starts_with("subagent_"))) {
            self.subagent_reply(&rpc,&line,effects);
            self.changed(effects,false);
            return Ok(());
        }
        if rpc.continuation.as_ref().is_some_and(|next|next["kind"].as_str().is_some_and(|kind|kind.starts_with("service_tier"))) {
            self.service_tier_reply(&rpc,&line,effects);
            self.changed(effects,false);
            return Ok(());
        }
        if rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "hook_trust") { self.hook_trust_reply(&rpc,&line,effects); return Ok(()); }
        if rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "permission_resync") {
            if line["error"].is_null() {
                self.permission_resync_failures = 0;
                effects.push(Effect::WakeQueue);
            } else {
                tracing::warn!(session=%self.state.session,error=%line["error"]["message"].as_str().unwrap_or(""),
                    "codex: o modo gravado não foi reaplicado; os turnos seguem retidos");
                self.permission_resync_failed(effects);
            }
            self.changed(effects,true);
            return Ok(());
        }
        if rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "permission_live") {
            self.permission_reply(&rpc,&line,effects);
            self.changed(effects,true);
            return Ok(());
        }
        if subscribe_rpc(&rpc) { self.subscribe_reply(&rpc,&line,effects); return Ok(()); }
        if is_slash_rpc(&rpc) {
            self.slash_reply(rpc,&line,effects);
            self.changed(effects,false);
            return Ok(());
        }
        let mode_parent = rpc.continuation.as_ref()
            .filter(|next|matches!(next["kind"].as_str(),Some("set_mode" | "set_mode_default_model")))
            .and_then(|next|next["parent"].as_str());
        let mode_thread = rpc.continuation.as_ref()
            .filter(|next|next["kind"] == "set_mode_default_model")
            .and_then(|next|next["thread_id"].as_str())
            .or_else(||rpc.params["threadId"].as_str());
        if mode_thread != Some(self.thread_id.as_str())
            && (mode_parent.is_some() || rpc.method == "thread/settings/update" && rpc.continuation.is_none()) {
            effects.push(Effect::Reply { operation_id:mode_parent.unwrap_or(&rpc.operation_id).into(),
                disposition:Disposition::Rejected,payload:json!({"error":"A conversa mudou durante a troca de configuração."}) });
            return Ok(());
        }
        // Conversa aberta sem prova segue o caminho da recusa explícita: nunca fica pronta nem acorda a fila.
        let mut opened = None;
        let line = if line["error"].is_null() && matches!(rpc.method.as_str(),"thread/resume" | "thread/start") {
            opened = self.opened_thread(&rpc,&line,effects);
            if opened.is_some() { line } else { json!({"id":line["id"],"error":{"message":UNPROVEN_THREAD}}) }
        } else { line };
        if !line["error"].is_null() && !already_initialized {
            if let Some(next) = rpc.continuation.as_ref().filter(|next|matches!(next["kind"].as_str(),Some("clear_thread" | "clear_ready"))) {
                self.fail_clear(next["parent"].as_str().unwrap_or(""),next["kind"] == "clear_thread",line["error"]["message"].clone(),effects);
                return Ok(());
            }
            // Só o encerramento que o Stop pediu sozinho; o Encerrar do usuário recebe o erro na própria resposta.
            if rpc.method == "thread/backgroundTerminals/terminate" && rpc.operation_id.starts_with("terminate:") {
                let text = format!("O comando do turno interrompido não foi encerrado ({}): {}",
                    rpc.params["processId"].as_str().unwrap_or("?"),line["error"]["message"].as_str().unwrap_or("erro do Codex"));
                self.policy("local_output",json!({"text":text}),effects);
            }
            // Recusa explícita comprova que a orientação não entrou. A mesma entrada espera o fim do turno.
            let inactive_steer = line["error"]["message"].as_str().is_some_and(|message|
                message == "no active turn to steer" || message.starts_with("expected active turn id `"));
            if rpc.method == "turn/steer" && inactive_steer && let Some(entry) = reserved_entry(&rpc) {
                if rpc.timed_out || !self.reservations.iter().any(|r|r.reservation.entry_id == entry && r.state == ReservationState::Dispatching) {
                    effects.push(Effect::Reply { operation_id:rpc.operation_id,disposition:Disposition::Unknown,payload:json!({"error":line["error"]}) });
                    self.changed(effects,false);
                    return Ok(());
                }
                self.set_reservation(&entry,ReservationState::Waiting);
                effects.push(Effect::Reply { operation_id:rpc.operation_id,disposition:Disposition::Deferred,payload:json!({"error":line["error"]}) });
                if !self.in_progress { effects.push(Effect::WakeQueue); }
                self.changed(effects,false);
                return Ok(());
            }
            // Outra recusa do Codex: a reserva acaba e a pergunta continua aberta para outra resposta.
            if let Some(entry) = reserved_entry(&rpc) { self.reservations.retain(|r|r.reservation.entry_id != entry); }
            let message = line["error"]["message"].as_str().unwrap_or("");
            if rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "cut_check") {
                tracing::warn!(session=%self.state.session,reason=%message,"codex: a conferência do turno cortado foi recusada; o estado fica como estava");
            }
            if line["error"]["data"]["reason"] == "oversized_line" && can_resume_lean(&rpc) {
                self.resume_lean(&rpc,Disposition::Rejected,message,effects);
                return Ok(());
            }
            if self.bootstrap_fallback(&rpc,message,effects) { return Ok(()); }
            let transfer = self.metadata["transfer_id"].as_str().is_some_and(|id|!id.is_empty());
            if let Some(parent) = rpc.continuation.as_ref().filter(|next|next["kind"] == "bootstrap_ready" && !transfer).and_then(|next|next["parent"].as_str()) {
                // Vencido, o nível já abriu a sessão no prazo: a recusa tardia não a libera de novo no meio de um `/clear`.
                if rpc.timed_out {
                    effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Rejected,payload:json!({"error":line["error"]}) });
                    self.changed(effects,false);
                } else { self.open_without_effort(parent,message,effects); }
                return Ok(());
            }
            // Subida recusada: a sessão nunca fica pronta, então a recusa aparece com o motivo em vez de ficar ociosa.
            if let Some(parent) = rpc.continuation.as_ref().filter(|next|matches!(next["kind"].as_str(),Some("bootstrap" | "terminal_bootstrap" | "bootstrap_thread" | "bootstrap_ready")))
                .and_then(|next|next["parent"].as_str()) {
                tracing::warn!(session = %self.metadata["name"].as_str().unwrap_or("-"), method = %rpc.method, reason = %message, "o Codex recusou abrir a conversa");
                effects.push(Effect::Diag { event:DiagEvent::CodexBootstrap,code:rpc.method.clone() });
                self.state.problema = Some("codex_conversa_nao_abriu".into());
                self.state.problema_detalhe = Some(message.chars().take(300).collect());
                effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Rejected,payload:json!({"error":line["error"]}) });
                self.changed(effects,true);
                return Ok(());
            }
            // O catálogo de skills não mudou nada: a mensagem volta para a fila, como o 400 + fila do Python.
            if let Some(parent) = skill_parent(&rpc) {
                effects.push(Effect::Reply { operation_id:rpc.operation_id.clone(),disposition:Disposition::Rejected,payload:json!({"error":line["error"]}) });
                effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Deferred,payload:json!({"error":line["error"]}) });
                self.changed(effects,false);
                return Ok(());
            }
            // Thread recém-aberta ainda sem turno não tem rollout em disco: `thread/read` devolve
            // `no rollout found`, mas o modelo já conhecido (ou o padrão de `model/list`) permite
            // aplicar `collaboration_mode` direto.
            if !rpc.timed_out
                && rpc.method == "thread/read"
                && line["error"]["message"].as_str().is_some_and(missing_rollout)
                && let Some(next) = rpc.continuation.as_ref().filter(|next| next["kind"] == "set_mode")
            {
                let parent = next["parent"].as_str().unwrap_or("");
                if let Some(model) = self.model.clone() {
                    let mode = wire::CollaborationMode { mode:next["mode"].as_str().unwrap_or("").into(),
                        settings:wire::CollaborationSettings { model,reasoning_effort:self.effort.clone(),developer_instructions:None } };
                    let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:self.thread_id.clone(),
                        collaboration_mode:Some(mode),..Default::default() });
                    self.send(parent.into(),request,None,effects);
                } else {
                    self.send(
                        format!("{parent}:mode-model"),
                        ClientRequest::ModelList(Default::default()),
                        Some(json!({"kind":"set_mode_default_model","parent":parent,"mode":next["mode"],"thread_id":self.thread_id})),
                        effects,
                    );
                }
                self.changed(effects,false);
                return Ok(());
            }
            // A leitura que antecede a troca de modo, o Stop ou a orientação falhou: quem espera é a operação de cima.
            let operation_id = rpc.continuation.as_ref().filter(|next|matches!(next["kind"].as_str(),Some("set_mode" | "set_mode_default_model" | "interrupt" | "steer")))
                .and_then(|next|next["parent"].as_str()).map_or(rpc.operation_id.clone(),str::to_owned);
            // `turn/start` recusado não começou nada: a mensagem volta à fila e sai no próximo ocioso, como no Python.
            let disposition = if input_turn(&rpc) { Disposition::Deferred } else { Disposition::Rejected };
            effects.push(Effect::Reply { operation_id,disposition,payload:json!({"error":line["error"]}) });
            self.changed(effects,false);
            return Ok(());
        }
        let result = line.get("result").cloned().unwrap_or_else(||json!({}));
        // Turno cortado: lido da mesma decodificação do `thread/turns/list`, uma só por linha.
        let mut cut = false;
        match rpc.method.as_str() {
            "initialize" => {
                self.initialized = true;
                // Só para o diário: resposta fora do formato vira `rust.codex_decode`.
                let _:wire::InitializeResponse = self.decode_reply(&rpc.method,&result,effects);
            }
            "thread/resume" | "thread/start" => {
                if let Some(parent) = self.fast_dropped(&rpc,&result) {
                    const DROPPED:&str = "O Codex não preservou a escolha Fast ao retomar";
                    tracing::warn!(session = %self.metadata["name"].as_str().unwrap_or("-"), method = %rpc.method, "{DROPPED}");
                    effects.push(Effect::Diag { event:DiagEvent::CodexBootstrap,code:rpc.method.clone() });
                    self.state.problema = Some("codex_conversa_nao_abriu".into());
                    self.state.problema_detalhe = Some(DROPPED.into());
                    effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Rejected,payload:json!({"error":DROPPED}) });
                    self.changed(effects,true);
                    return Ok(());
                }
                let Some(response) = opened.take() else { return Err(error(UNPROVEN_THREAD)) };
                if rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "clear_thread") {
                    self.async_questions = AsyncQuestions::default();
                    self.token_usage = Value::Null;
                    self.state.status_line = None;
                    self.first_response_start = None;
                    self.response_started = false;
                }
                if response.thread.id != self.thread_id {
                    self.cancel_subagent_calls(effects);
                    self.finish_service_tier(Disposition::Unknown,json!({"error":"A conversa mudou antes de confirmar Fast"}),effects);
                    self.clear_preview(effects); self.thread_id = response.thread.id.clone();
                    if !self.headless { crate::telemetry_hooks::terminal::codex_thread(&self.state.session, &self.thread_id); }
                    self.subagents.clear();
                    // O `item/completed` do comando da conversa anterior não chega mais a esta (filtro de thread).
                    self.running_commands.clear(); self.hook_streaks.clear(); self.notices_seen.clear(); self.publish_output(effects);
                    self.bind_interactions()?;
                }
                // A vista leva o rollout: o Python recusa como velho o patch que difere dela.
                self.rollout_path = response.thread.path.clone();
                let mut patch = json!({"thread_id":self.thread_id,"rollout_path":response.thread.path});
                if rpc.settings_revision == self.settings_revision {
                    self.model = response.model.clone().or(self.model.clone());
                    self.effort = response.reasoning_effort.clone().or(self.effort.clone());
                    // Fast vai no patch da thread: sozinho, o Python o recusa enquanto o arquivo tem a thread anterior.
                    if let Some(tier) = result.get("serviceTier").and_then(service_tier) {
                        patch["service_tier"] = json!(tier); self.service_tier = Some(tier);
                    }
                }
                self.restore_opened(&response,&result,&rpc);
                self.policy("session.patch_meta",patch,effects);
            }
            "turn/start" => {
                // Mesmo tardia (prazo vencido), a aceitação comprova a entrada reservada.
                if let Some(entry) = reserved_entry(&rpc) { self.finish_reservation(&entry); }
                if !rpc.operation_id.is_empty() {
                    effects.push(Effect::InputConsumed { operation_id: rpc.operation_id.clone() });
                }
                if rpc.state_revision == self.state_revision {
                    let response:wire::TurnStartResponse = self.decode_reply(&rpc.method,&result,effects);
                    self.turn_id = Some(response.turn.id).filter(|id|!id.is_empty()); self.in_progress = true; self.state_revision += 1;
                    self.last_turn_event = self.clock.monotonic_s;
                    if !self.headless { self.in_progress_since = Some(self.clock.monotonic_s); }
                }
            }
            "turn/steer" => {
                if let Some(entry) = reserved_entry(&rpc) { self.finish_reservation(&entry); }
                if self.headless {
                    if !rpc.operation_id.is_empty() {
                        let text = steer_text(&rpc.params);
                        if let Some(index) = self.read_texts.iter().position(|read|read.trim() == text.trim()) {
                            self.read_texts.remove(index);
                            effects.push(Effect::InputConsumed { operation_id: rpc.operation_id.clone() });
                        } else {
                            self.unread.push(Unread { operation_id:rpc.operation_id.clone(),text });
                        }
                    }
                } else if !rpc.operation_id.is_empty() {
                    effects.push(Effect::InputConsumed { operation_id: rpc.operation_id.clone() });
                }
                if self.ready_async_answer_entry().is_some() { effects.push(Effect::WakeQueue); }
            }
            "thread/compact/start" => {
                if rpc.state_revision == self.state_revision { self.in_progress = true; self.compacting = true; self.state_revision += 1; }
            }
            "thread/read" => {
                let response:wire::ThreadReadResponse = self.decode_reply(&rpc.method,&result,effects);
                let turns = rpc.params["includeTurns"] == true;
                self.restore_thread(&response.thread,turns.then_some(&response.thread.turns[..]),&rpc);
                if turns && !self.headless { crate::telemetry_hooks::terminal::codex_history(&self.state.session, &self.thread_id, &result["thread"]["turns"]); }
                if turns { self.async_questions.hydrate(&self.thread_id,&result["thread"]); }
                if turns { self.hydrate_agents(&result["thread"],rpc.subagent_revision); }
            }
            "thread/turns/list" => {
                let Some(response) = self.decode_checked::<wire::ThreadTurnsListResponse>(&rpc.method,&result,effects) else {
                    // Rodada ilegível não prova turno nenhum: Orientar e Parar recebem a falha, e o corte fica sem conferir.
                    let parent = rpc.continuation.as_ref().filter(|next|matches!(next["kind"].as_str(),Some("steer" | "interrupt")))
                        .and_then(|next|next["parent"].as_str()).map_or_else(||rpc.operation_id.clone(),str::to_owned);
                    effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Rejected,
                        payload:json!({"error":"o Codex respondeu a rodada mais recente fora do formato"}) });
                    self.changed(effects,false);
                    return Ok(());
                };
                let latest = response.data.first();
                // O estado da conversa já veio da retomada; a rodada só diz o id e se ela foi cortada.
                cut = !self.in_progress && latest.is_some_and(|turn|turn.status == "interrupted");
                if rpc.state_revision == self.state_revision && rpc.params["threadId"] == self.thread_id.as_str() {
                    self.turn_id = latest.filter(|turn|turn.status == "inProgress").map(|turn|turn.id.clone());
                    if self.turn_id.is_some() { self.in_progress = true; self.turn_known = true; }
                    // Rodada mais recente acabada: o fim dela se perdeu. Compactação em curso fica como está: a lista pode não trazê-la.
                    else if latest.is_some() && self.in_progress && !self.compacting {
                        self.in_progress = false; self.state.codex_buffering = false; self.turn_known = true;
                        // Resposta tardia de antes desta leitura não religa o turno acabado.
                        self.state_revision += 1;
                        self.changed(effects,true);
                        effects.push(Effect::WakeQueue);
                    }
                }
            }
            "thread/settings/update" => {
                if rpc.settings_revision == self.settings_revision && rpc.params["threadId"] == self.thread_id.as_str() {
                    if rpc.params.get("model").is_some() { self.model = string(&rpc.params["model"]); }
                    if rpc.params.get("effort").is_some() { self.effort = string(&rpc.params["effort"]); }
                    let mut patch = json!({"model":self.model,"effort":self.effort});
                    // O modo vai ao arquivo da sessão: a vida nova do processo nasce dele.
                    if let Some(mode) = rpc.params["collaborationMode"]["mode"].as_str() { self.mode = Some(mode.into()); patch["mode"] = json!(mode); }
                    self.settings_revision += 1;
                    self.policy("session.patch_meta",patch,effects);
                }
            }
            "account/rateLimits/read" => {
                let response:wire::GetAccountRateLimitsResponse = self.decode_reply(&rpc.method,&result,effects);
                if response.rate_limits.limit_id.as_deref().is_none_or(|id|id == "codex") { self.rate_limits = result["rateLimits"].clone(); }
            }
            _ => {},
        }
        if let Some(next) = rpc.continuation.clone() {
            // Mesmo após o prazo, a conversa que abriu precisa terminar de aplicar as escolhas e liberar o envio.
            // O nível fora de transferência já abriu a sessão no prazo: tardio, ele não a libera no meio de um `/clear`.
            let transfer = self.metadata["transfer_id"].as_str().is_some_and(|id|!id.is_empty());
            let opening = !self.ready && opening_rpc(&rpc) && (transfer || next["kind"] != "bootstrap_ready");
            if rpc.timed_out && !opening && !matches!(next["kind"].as_str(),Some("clear_thread" | "clear_ready")) {
                // O nível que passou do prazo valeu nesta conversa: o aviso dele já não é verdade. No `/clear`, a nova não o recebe.
                if next["kind"] == "bootstrap_ready" && self.ready && rpc.params["threadId"] == self.thread_id.as_str()
                    && self.state.problema.as_deref() == Some("codex_esforco_nao_aplicado") {
                    self.state.problema = None; self.state.problema_detalhe = None;
                }
                effects.push(Effect::Reply { operation_id:rpc.operation_id,disposition:Disposition::Accepted,payload:result });
                self.changed(effects,true); return Ok(());
            }
            match next["kind"].as_str() {
                Some("clear_thread") => {
                    let parent = next["parent"].as_str().unwrap_or("");
                    if next["mode"] == "plan" && self.model.is_none() {
                        self.fail_clear(parent,false,json!("Não consegui identificar o modelo para restaurar o modo Plan."),effects);
                        return Ok(());
                    }
                    let collaboration_mode = next["mode"].as_str().zip(self.model.clone()).map(|(mode,model)|wire::CollaborationMode {
                        mode:mode.into(),settings:wire::CollaborationSettings { model,reasoning_effort:string(&next["effort"]),developer_instructions:None } });
                    let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams {
                        thread_id:self.thread_id.clone(),effort:Some(string(&next["effort"])),collaboration_mode,..Default::default() });
                    self.send(format!("{parent}:settings"),request,Some(json!({"kind":"clear_ready","parent":parent})),effects);
                }
                Some("clear_ready") => {
                    self.ready = true;
                    effects.push(Effect::Reply { operation_id:next["parent"].as_str().unwrap_or("").into(),disposition:Disposition::Accepted,
                        payload:json!({"thread_id":self.thread_id}) });
                    effects.push(Effect::WakeQueue);
                }
                Some("bootstrap") if rpc.method == "initialize" => {
                    let parent = next["parent"].as_str().unwrap_or("");
                    let notification = format!("{parent}:initialized");
                    self.wires.insert(notification.clone(),Wire { interaction:None,request_id:None,server_request:None,server_epoch:None,final_result:false });
                    effects.push(Effect::Write { operation_id:Some(notification),
                        frame:json!({"jsonrpc":"2.0","method":"initialized","params":{}}) });
                    let request = if self.reconnect && !self.thread_id.is_empty() {
                        let params = if self.fresh_process {
                            wire::ThreadResumeParams { thread_id:self.thread_id.clone(),cwd:string(&self.metadata["cwd"]),
                                approval_policy:Some(approval(self.launch_mode()).into()),sandbox:Some(sandbox(self.launch_mode()).into()),
                                service_tier:self.service_tier.clone(),config:self.thread_config(),..Default::default() }
                        } else { wire::ThreadResumeParams { thread_id:self.thread_id.clone(),..Default::default() } };
                        ClientRequest::ThreadResume(self.paged(params))
                    } else { self.bootstrap_start() };
                    self.send(format!("{parent}:thread"),request,Some(json!({"kind":"bootstrap_thread","parent":parent})),effects);
                }
                Some("terminal_bootstrap") if rpc.method == "initialize" => {
                    let parent = next["parent"].as_str().unwrap_or("");
                    let notification = format!("{parent}:initialized");
                    self.wires.insert(notification.clone(),Wire { interaction:None,request_id:None,server_request:None,server_epoch:None,final_result:false });
                    effects.push(Effect::Write { operation_id:Some(notification),
                        frame:json!({"jsonrpc":"2.0","method":"initialized","params":{}}) });
                    // Conectado já envia: a assinatura corre ao lado e não segura o primeiro turno.
                    self.connected = true;
                    if matches!(self.state.problema.as_deref(),Some(super::codex_terminal::DISCONNECTED | super::codex_terminal::CONTROL_LOST)) { self.state.problema = None; self.state.problema_detalhe = None; }
                    effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Accepted,payload:json!({"connected":true,"subscribed":false}) });
                    effects.push(Effect::WakeQueue);
                    self.subscribe(effects);
                }
                Some("bootstrap_thread") => self.thread_opened(next["parent"].as_str().unwrap_or(""),effects),
                Some("bootstrap_ready") => {
                    self.ready = true; self.opening_recovered();
                    effects.push(Effect::Reply { operation_id:next["parent"].as_str().unwrap_or("").into(),disposition:Disposition::Accepted,payload:json!({"ready":true}) });
                    effects.push(Effect::WakeQueue);
                }
                Some("set_mode") => {
                    let Some(model) = self.model.clone() else { return Err(error("modelo atual indisponível")); };
                    let mode = wire::CollaborationMode { mode:next["mode"].as_str().unwrap_or("").into(),
                        settings:wire::CollaborationSettings { model,reasoning_effort:self.effort.clone(),developer_instructions:None } };
                    let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:self.thread_id.clone(),
                        collaboration_mode:Some(mode),..Default::default() });
                    self.send(next["parent"].as_str().unwrap_or("").into(),request,None,effects);
                }
                Some("set_mode_default_model") => {
                    let parent = next["parent"].as_str().unwrap_or("");
                    let from_default = result.get("data").and_then(Value::as_array).and_then(|items| {
                        items.iter()
                            .find(|item| item["isDefault"] == true && item["hidden"] != true)
                            .and_then(|item| item["model"].as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    });
                    let catalog:wire::ModelListResponse = self.decode_reply("model/list",&result,effects);
                    let model = self.model.clone()
                        .or(from_default)
                        .or_else(|| catalog.data.into_iter().find(|m| !m.hidden && !m.model.is_empty()).map(|m| m.model));
                    let Some(model) = model else {
                        effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Rejected,payload:json!({"error":"modelo atual indisponível"}) });
                        self.changed(effects,false);
                        return Ok(());
                    };
                    let mode = wire::CollaborationMode { mode:next["mode"].as_str().unwrap_or("").into(),
                        settings:wire::CollaborationSettings { model,reasoning_effort:self.effort.clone(),developer_instructions:None } };
                    let request = ClientRequest::ThreadSettingsUpdate(wire::ThreadSettingsUpdateParams { thread_id:self.thread_id.clone(),
                        collaboration_mode:Some(mode),..Default::default() });
                    self.send(parent.into(),request,None,effects);
                }
                Some("steer") => {
                    let mut command:RuntimeCommand = serde_json::from_value(next["command"].clone()).map_err(|_|error("orientação inválida"))?;
                    command.payload["turn_read"] = json!(true);
                    let parent = command.operation_id.clone();
                    match self.command(command,self.clock) {
                        Ok(next) => effects.extend(next),
                        Err(failure) => effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Rejected,payload:json!({"error":failure.message}) }),
                    }
                }
                Some("interrupt") => {
                    let parent = next["parent"].as_str().unwrap_or("");
                    if let Some(turn) = self.turn_id.clone() {
                        let after = self.terminate_after(&turn);
                        self.send(parent.into(),ClientRequest::TurnInterrupt(wire::TurnInterruptParams { thread_id:self.thread_id.clone(),turn_id:turn }),after,effects);
                    }
                    else { effects.push(Effect::Reply { operation_id:parent.into(),disposition:Disposition::Accepted,payload:json!({"interrupted":false}) }); }
                }
                Some("terminate_after") => {
                    // O interrupt fecha o turno mas deixa vivo o comando que ele rodava.
                    // O comando sai da lista no `item/completed` dele: se o encerramento falhar, ele segue à vista.
                    for process in next["processes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        self.counter += 1;
                        let operation_id = format!("terminate:{}:{}",self.generation,self.counter);
                        let request = ClientRequest::ThreadBackgroundTerminalsTerminate(wire::ThreadBackgroundTerminalsTerminateParams {
                            thread_id:self.thread_id.clone(),process_id:process.into() });
                        self.send(operation_id,request,None,effects);
                    }
                }
                // O turno que parecia rodando já acabou: a fila não espera um `turn/completed` que não vem.
                Some("turn_probe") => if !self.in_progress { effects.push(Effect::WakeQueue); },
                Some("cut_check") => {
                    if cut {
                        self.state.problema = Some("codex_turno_cortado".into()); self.state.problema_detalhe = None;
                    }
                }
                Some("async_answer") if next["reserved"] != true => self.async_questions.record_answer(next["request_id"].as_str().unwrap_or(""),next["text"].as_str().unwrap_or("")),
                Some("skill_lookup") => {
                    let command:RuntimeCommand = serde_json::from_value(next["command"].clone()).map_err(|_|error("preparação de skill inválida"))?;
                    self.counter += 1;
                    let request_id = RequestId::String(format!("policy:{}:{}",self.generation,self.counter));
                    let name = command.payload["skill_name"].clone();
                    self.skill_preparations.insert(request_id.clone(),command);
                    effects.push(Effect::Policy { kind:"skill_catalog".into(),request_id,payload:json!({"catalog":result,"name":name}) });
                    effects.push(Effect::Reply { operation_id:rpc.operation_id,disposition:Disposition::Accepted,payload:json!({"prepared":true}) });
                    self.changed(effects,false);
                    return Ok(());
                }
                _ => {},
            }
        }
        let payload = if rpc.method == "model/list" {
            json!(self.decode_reply::<wire::ModelListResponse>(&rpc.method,&result,effects).data.into_iter().filter(|model|!model.hidden).map(|model|json!({
                "model":model.model,"displayName":model.display_name,"description":model.description,
                "efforts":model.supported_reasoning_efforts.into_iter().map(|e|json!({"value":e.reasoning_effort,"description":e.description})).collect::<Vec<_>>(),
                "defaultEffort":model.default_reasoning_effort,"serviceTiers":model.service_tiers.unwrap_or_default(),
                "defaultServiceTier":model.default_service_tier})).collect::<Vec<_>>())
        } else if rpc.continuation.is_none() && matches!(rpc.method.as_str(),"thread/read" | "thread/settings/update") {
            // Ler ou trocar a configuração responde com a configuração que vale depois dela, como o adapter Python.
            json!({"model":self.model,"effort":self.effort,"service_tier":self.service_tier,"mode":self.mode})
        } else { result };
        effects.push(Effect::Reply { operation_id:rpc.operation_id,disposition:Disposition::Accepted,payload });
        self.changed(effects,true);
        Ok(())
    }

    /// `turns` em ordem, só quando a resposta trouxe as rodadas: sem elas o id do turno fica como estava.
    fn restore_thread(&mut self,thread:&wire::Thread,turns:Option<&[wire::Turn]>,rpc:&Rpc) {
        if rpc.state_revision == self.state_revision {
            if matches!(thread.status,wire::ThreadStatus::Active | wire::ThreadStatus::Idle) { self.turn_known = true; }
            match thread.status {
                wire::ThreadStatus::Active => {
                    self.in_progress = true;
                    if let Some(turns) = turns {
                        self.turn_id = turns.iter().rev().find(|turn|turn.status == "inProgress").map(|turn|turn.id.clone());
                    }
                }
                wire::ThreadStatus::Idle => { self.in_progress = false; self.turn_id = None; self.state.codex_buffering = false; },
                _ => {},
            }
        }
        if rpc.settings_revision == self.settings_revision {
            if let Some(Some(model)) = &thread.model { self.model = Some(model.clone()); }
            if let Some(effort) = &thread.reasoning_effort { self.effort = effort.clone(); }
        }
    }

    fn notification(&mut self,line:Value,effects:&mut Vec<Effect>) -> Result<(),RuntimeError> {
        let method = line["method"].as_str().unwrap_or("");
        let params = &line["params"];
        let child_event = params["threadId"].as_str().is_some_and(|id| self.subagents.contains_key(id))
            || (method == "thread/started" && params["thread"]["parentThreadId"].as_str()
                .is_some_and(|parent| parent == self.thread_id || self.subagents.contains_key(parent)));
        let subagent_revision = self.subagent_revision;
        self.observe_subagent(method,params);
        if child_event && self.subagent_revision != subagent_revision { effects.push(Effect::StateChanged); }
        // Pedido de outra thread (subagente) entra na fila como os da principal; só o "resolvido" dele
        // também passa, para o pedido sair da fila. O resto vindo de outra thread é descartado.
        let foreign = params["threadId"].as_str().filter(|thread|*thread != self.thread_id);
        if foreign.is_some() && !line.get("id").is_some_and(|id|!id.is_null()) && method != "serverRequest/resolved" { return Ok(()); }
        self.last_event = self.clock.monotonic_s;
        // O aviso da conta que o processo compartilhado repassa a todas as sessões não é evento desta conversa.
        if params["threadId"].as_str() == Some(self.thread_id.as_str()) { self.last_turn_event = self.clock.monotonic_s; }
        if let Some(id) = line.get("id").filter(|id|!id.is_null()) {
            let request_id:RequestId = serde_json::from_value(id.clone()).map_err(|_|error("ID de pedido do servidor inválido"))?;
            if self.server_requests.iter().any(|(id,request)|id == &request_id && request == &line) { return Ok(()); }
            self.counter += 1;
            self.request_epochs.insert(request_id.clone(),self.counter);
            self.answering.remove(&request_id);
            // Reapresentado pela conexão nova: volta a ser pedido mostrável, com identidade nova.
            self.lost_requests.remove(&request_id);
            if let Some((_,request)) = self.server_requests.iter_mut().find(|(id,_)|id == &request_id) { *request = line.clone(); }
            else { self.server_requests.push((request_id.clone(),line.clone())); }
            // Avisa aqui, uma vez por pedido: a tela relê o pedido a cada estado.
            if let Err(failure) = wire::ServerRequest::decode(method,params) {
                tracing::warn!(session=%self.state.session,method=%failure.method,error=wire::error_kind(&failure.error),"pedido do Codex fora do formato");
                effects.push(Effect::Diag { event:DiagEvent::CodexDecode,code:decode_code(&failure.method) });
            }
            let operation_id = format!("server:{}:{}",self.generation,self.counter);
            if !self.headless {
                // Com terminal a TUI também recebe o pedido: o Hangar não responde sozinho nem recusa. Do que
                // ele não mostra, só o método vai ao log, nunca os parâmetros.
                if !is_card(&line) && method != "item/tool/requestUserInput" && form_fields(&line).is_none()
                    && crate::warn_limit::allow(Some(&self.state.session),&format!("codex_tui_request:{}",decode_code(method))) {
                    tracing::info!(session=%self.state.session,method,"pedido do Codex fica com a TUI");
                }
            } else if method == "currentTime/read" {
                self.answer(operation_id,request_id,json!({"currentTimeAt":self.clock.epoch_s as i64}),None,effects)?;
            } else if method == ELICITATION {
                if !is_url_elicitation(&line) && form_fields(&line).is_none() {
                    self.answer(operation_id,request_id,json!({"action":"decline"}),None,effects)?;
                    let server = params["serverName"].as_str().unwrap_or("");
                    self.policy("local_output",json!({"text":format!("O servidor MCP `{server}` pediu um formulário que o Hangar não sabe mostrar; o pedido foi recusado.")}),effects);
                }
            } else if !is_card(&line) && method != "item/tool/requestUserInput" {
                self.answer(operation_id,request_id,Value::Null,
                    Some(json!({"code":-32601,"message":format!("{method} não é atendido pelo Hangar sem terminal")})),effects)?;
                self.policy("unknown_private",json!({"kind":method,"event":line}),effects);
            }
            self.changed(effects,true); return Ok(());
        }
        if method == "thread/started" && !self.headless { self.thread_started(params,effects); return Ok(()); }
        let mut from_raw = false;
        let notification = match wire::ServerNotification::decode(method,params) {
            Ok(notification) => notification,
            Err(failure) => {
                // Formato inesperado num método conhecido: a linha é ignorada e fica registrada.
                tracing::warn!(session=%self.state.session,method=%failure.method,error=wire::error_kind(&failure.error),"notificação do Codex fora do formato");
                effects.push(Effect::Diag { event:DiagEvent::CodexDecode,code:decode_code(&failure.method) });
                self.report_format(format!("decode:{}",failure.method),||line.clone(),effects);
                // Ciclo de vida não pode ser ignorado: a sessão ficaria `working` para sempre.
                from_raw = true;
                match lifecycle_from_raw(method,params) { Some(notification) => notification, None => return Ok(()) }
            }
        };
        use wire::ServerNotification as N;
        match notification {
            N::ServerRequestResolved(n) => {
                let request_id = n.request_id.ok_or_else(||error("ID de resolução inválido"))?;
                // Com terminal ninguém aqui recusou: o aviso de recusa é só do sem-terminal.
                let notice = self.server_requests.iter().find(|(key,_)|key == &request_id).filter(|_|self.headless).and_then(|(_,request)|unsupported_notice(request));
                if let Some(text) = notice { self.policy("local_output",json!({"text":text}),effects); }
                // Encerra só a pendência indicada; a resolução não diz quem respondeu nem o quê.
                self.server_requests.retain(|(id,_)|id != &request_id); self.answering.remove(&request_id); self.request_epochs.remove(&request_id);
                self.lost_requests.remove(&request_id);
                if self.ready_async_answer_entry().is_some() { effects.push(Effect::WakeQueue); }
            }
            N::TurnStarted(n) => {
                self.in_progress = true; self.turn_known = true; self.turn_id = Some(n.turn.id).filter(|id|!id.is_empty()); self.state_revision += 1;
                self.first_response_start = self.turn_id.clone().map(|id|(id,self.clock.monotonic_s));
                self.response_started = false; self.state.codex_buffering = false; self.clear_preview(effects);
                self.state.problema = None; self.state.problema_detalhe = None;
                self.open_items.clear(); self.stall_stopped = None; self.read_texts.clear();
                // Sem limpar `running_commands`: o comando que sobra do turno só recebe `item/completed` quando sai.
                self.lost_requests.clear();
                self.usage_limited = false;
            }
            N::TurnCompleted(n) => {
                if !n.turn.id.is_empty() && self.turn_id.as_deref().is_some_and(|current|current != n.turn.id) { return Ok(()); }
                self.in_progress = false; self.turn_id = None; self.state_revision += 1; self.compacting = false; self.turn_known = true;
                self.lost_requests.clear();
                self.first_response_start = None;
                self.state.codex_buffering = false; self.response_started = false; self.finish_live_text(effects);
                self.flush_hook_streaks(None,effects); self.hook_trust_settled = false;
                // Só os pedidos desta conversa: o subagente segue com o dele, como no Python.
                let ended:Vec<RequestId> = self.server_requests.iter().filter(|(_,request)|request["params"]["threadId"].as_str().is_none_or(|thread|thread == self.thread_id))
                    .map(|(id,_)|id.clone()).collect();
                for id in &ended { self.answering.remove(id); self.request_epochs.remove(id); }
                self.server_requests.retain(|(id,_)|!ended.contains(id));
                // O porquê do fim vai à agenda de continuar. Lido cru não tem o detalhe: nunca continua nem zera a corrente.
                let stop = if from_raw { hangar_auto_continue::StopKind::Other } else {
                    hangar_auto_continue::classify_codex_turn(&n.turn.status,n.turn.error.as_ref().and_then(|error|error.codex_error_info.as_ref()))
                };
                let stop_turn = Some(n.turn.id.clone()).filter(|id|!id.is_empty());
                // Status lido cru não é confiável: não apaga nem cria problema, só fecha o turno.
                if from_raw {
                    // Sem o detalhe (não decodificou), mas um turno que falhou não pode parecer concluído.
                    if n.turn.status == "failed" && !matches!(self.state.problema.as_deref(),Some("codex_limite_uso" | "codex_sem_login")) {
                        self.state.problema = Some("headless_turno_erro".into()); self.state.problema_detalhe = None;
                    }
                } else if n.turn.status == "failed" {
                    let error = n.turn.error.unwrap_or_default();
                    if error.codex_error_info.as_ref().and_then(error_info) == Some("usageLimitExceeded") { self.usage_limited = true; }
                    let class = error.codex_error_info.as_ref().and_then(error_class);
                    // O `turn.error` pode vir sem `codexErrorInfo`; a causa já veio no `error` anterior.
                    if class.is_some() || !matches!(self.state.problema.as_deref(),Some("codex_limite_uso" | "codex_sem_login")) {
                        self.state.problema = Some(class.unwrap_or("headless_turno_erro").into());
                        self.state.problema_detalhe = error_detail(&error);
                    }
                } else if retry_problem(self.state.problema.as_deref()) { self.state.problema = None; self.state.problema_detalhe = None; }
                if std::mem::take(&mut self.usage_limited) && n.turn.status == "failed" {
                    effects.push(Effect::UsageLimit { limit:codex_usage_limit(&self.rate_limits) });
                }
                // O fim do turno apaga o buffer: a entrada que o Codex não leu volta para a fila e sai depois.
                for unread in std::mem::take(&mut self.unread) { effects.push(Effect::Redeliver { operation_id:unread.operation_id,text:unread.text }); }
                self.open_items.clear(); self.stall_stopped = None; self.read_texts.clear();
                effects.push(Effect::TurnStopped { kind:stop,line_id:stop_turn,at:self.clock.epoch_s });
                self.changed(effects,true); effects.push(Effect::WakeQueue); return Ok(());
            }
            N::ThreadStatusChanged(n) => {
                match n.status {
                    wire::ThreadStatus::Active => { self.in_progress = true; self.turn_known = true; },
                    wire::ThreadStatus::Idle => {
                        self.in_progress = false; self.turn_id = None; self.state.codex_buffering = false; self.turn_known = true;
                        // Ocioso sem `turn/completed` também libera a fila.
                        effects.push(Effect::WakeQueue);
                    },
                    _ => return Ok(()),
                }
                self.state_revision += 1;
            }
            N::ThreadSettingsUpdated(n) => {
                if n.thread_id != self.thread_id { return Ok(()); }
                let settings = n.thread_settings;
                if let Some(model) = settings.model { self.model = Some(model); }
                if let Some(effort) = settings.effort { self.effort = effort; }
                if let Some(mode) = settings.collaboration_mode {
                    self.mode = Some(mode.map(|m|m.mode).filter(|m|!m.is_empty()).unwrap_or_else(||"default".into()));
                }
                self.settings_revision += 1;
                if let Some(tier) = settings.service_tier.map(|t|t.unwrap_or_else(||"default".into())).filter(|t|["priority","default"].contains(&t.as_str())) {
                    self.service_tier = Some(tier.clone());
                    self.policy("session.patch_meta",json!({"service_tier":tier}),effects);
                    if let Some(pending) = self.service_tier_pending.as_mut() {
                        if pending.tier == tier { pending.candidate = true; }
                    }
                    self.verify_service_tier(effects);
                }
            }
            N::AgentMessageDelta(n) => {
                if !n.turn_id.is_empty() && self.turn_id.as_deref().is_some_and(|current|current != n.turn_id) { return Ok(()); }
                if !n.delta.is_empty() && self.first_response_start.as_ref().is_some_and(|(id,_)|*id == n.turn_id) {
                    if let Some((_,started)) = self.first_response_start.take() {
                        effects.push(Effect::Publish { channel:"rate".into(),data:json!({"first_response":true,
                            "seconds":self.clock.monotonic_s-started,"conversation":self.thread_id}) });
                    }
                }
                // Delta vazio não é resposta: não tira o aviso de espera nem o problema do turno.
                if !n.delta.is_empty() {
                    self.response_started = true; self.state.codex_buffering = false;
                    if turn_problem(self.state.problema.as_deref()) {
                        self.state.problema = None; self.state.problema_detalhe = None;
                        self.changed(effects,false);
                    }
                }
                if let Some(text) = self.preview.append(&n.delta,self.clock.monotonic_s) { self.publish(text,effects); }
                return Ok(());
            }
            N::ReasoningSummaryTextDelta(wire::ReasoningSummaryTextDeltaNotification { turn_id,delta,.. })
            | N::ReasoningTextDelta(wire::ReasoningTextDeltaNotification { turn_id,delta,.. }) => {
                if !turn_id.is_empty() && self.turn_id.as_deref().is_some_and(|current|current != turn_id) { return Ok(()); }
                if let Some(text) = self.thinking.append(&delta,self.clock.monotonic_s) { self.publish_on("thinking",text,effects); }
                return Ok(());
            }
            N::ReasoningSummaryPartAdded(n) => {
                if !n.turn_id.is_empty() && self.turn_id.as_deref().is_some_and(|current|current != n.turn_id) { return Ok(()); }
                let piece = if n.summary_index > 0 { "\n\n" } else { "" };
                if let Some(text) = self.thinking.append(piece,self.clock.monotonic_s) { self.publish_on("thinking",text,effects); }
                return Ok(());
            }
            N::ModelRerouted(n) => {
                if n.thread_id != self.thread_id { return Ok(()); }
                self.model = n.to_model.or(self.model.clone());
                self.settings_revision += 1;
            }
            N::ItemStarted(n) | N::ItemCompleted(n) => {
                let started = method == "item/started";
                let current = n.turn_id.is_empty() || self.turn_id.as_deref().is_none_or(|turn|turn == n.turn_id);
                // Mensagem completa com texto é resposta, como o delta não vazio.
                let answered = !started && current && matches!(&n.item,wire::ThreadItem::AgentMessage { text,.. } if !text.is_empty());
                if answered { self.response_started = true; self.state.codex_buffering = false; }
                if !self.headless && !started && current && matches!(n.item, wire::ThreadItem::UserMessage { .. }) {
                    crate::telemetry_hooks::terminal::codex(&self.state.session, &self.thread_id, &line);
                }
                self.async_questions.observe(&self.thread_id,&n.item,&params["item"]);
                if self.headless && current && let wire::ThreadItem::UserMessage { content,.. } = &n.item {
                    let text = user_text(content);
                    if let Some(index) = self.unread.iter().position(|unread|unread.text.trim() == text.trim()) {
                        effects.push(Effect::InputConsumed { operation_id:self.unread.remove(index).operation_id });
                    } else if started && self.rpc.values().any(|rpc|rpc.method == "turn/steer" && !rpc.timed_out && steer_text(&rpc.params).trim() == text.trim()) {
                        // Só a leitura de um steer ainda sem ok: a mensagem que abriu o turno não é a dele.
                        self.read_texts.push(text);
                    }
                }
                let kind = params["item"]["type"].as_str().unwrap_or("");
                if current && !matches!(kind,"agentMessage" | "reasoning" | "userMessage") && let Some(id) = params["item"]["id"].as_str() {
                    if started { self.open_items.insert(id.into()); } else { self.open_items.remove(id); }
                }
                match &n.item {
                    wire::ThreadItem::ContextCompaction { .. } => self.compacting = started,
                    wire::ThreadItem::AgentMessage { .. } => self.finish_live_text(effects),
                    wire::ThreadItem::Reasoning { .. } if started => {
                        if let Some(text) = self.thinking.finish() { self.publish_end("thinking",text,effects); }
                    }
                    wire::ThreadItem::CommandExecution { id,process_id,command,command_actions } => {
                        match (started,process_id,n.turn_id.is_empty()) {
                            (true,Some(process),false) => {
                                // O `command` cru vem embrulhado em `bash -lc '…'`; a ação traz o que o modelo pediu.
                                let shown = command_actions.iter().find_map(|action|action.command.clone().filter(|c|!c.is_empty())).unwrap_or_else(||command.clone());
                                self.running_commands.insert(id.clone(),RunningCommand { turn:n.turn_id.clone(),process:process.clone(),
                                    command:shown,started_at:self.clock.epoch_s,tail:String::new() });
                            }
                            _ => { self.running_commands.remove(id); }
                        }
                        self.publish_output(effects);
                    }
                    _ => {},
                }
                let new_item = started && current && !matches!(n.item,wire::ThreadItem::UserMessage { .. });
                if (new_item || answered) && turn_problem(self.state.problema.as_deref()) {
                    self.state.problema = None; self.state.problema_detalhe = None;
                }
            }
            N::ModelSafetyBufferingUpdated(n) => {
                if !self.in_progress || self.response_started || n.thread_id != self.thread_id { return Ok(()); }
                if self.turn_id.as_deref().is_some_and(|turn|n.turn_id != turn) { return Ok(()); }
                if let Some(buffering) = n.show_buffering_ui { self.state.codex_buffering = buffering; }
            }
            // Uso e cota seguem crus para a linha de status; o tipo só confere o formato.
            N::ThreadTokenUsageUpdated(_) => { if params["tokenUsage"].is_object() { self.token_usage = params["tokenUsage"].clone(); } }
            N::AccountRateLimitsUpdated(n) => {
                if n.rate_limits.as_ref().is_some_and(|r|r.limit_id.as_deref().is_none_or(|id|id == "codex")) { self.rate_limits = params["rateLimits"].clone(); }
                else { return Ok(()); }
            }
            N::Error(n) => {
                if !n.will_retry && n.error.codex_error_info.as_ref().and_then(error_info) == Some("usageLimitExceeded") { self.usage_limited = true; }
                let code = n.error.codex_error_info.as_ref().and_then(error_class)
                    .unwrap_or(if n.will_retry { "codex_sem_conexao" } else { "headless_turno_erro" });
                self.put_problem(code,error_detail(&n.error));
            }
            // Só a recusa do próprio Codex (`failed` com a entrada de erro dele), não um texto que o hook escreveu.
            N::HookCompleted(n) if !self.hook_trust_settled && n.run.status == "failed" && n.run.entries.iter()
                .any(|entry|entry.kind == "error" && entry.text.as_deref().is_some_and(|text|text.contains(HOOK_APPROVAL_REQUIRED))) => {
                self.trust_synced_hooks(None,false,effects);
                return Ok(());
            }
            N::HookCompleted(n) if n.run.event_name == "userPromptSubmit" && ["blocked","stopped"].contains(&n.run.status.as_str()) => {
                let origin = hook_origin(n.run.source_path.as_deref().unwrap_or("hook"));
                let reason = n.run.entries.iter().find(|entry|["stop","feedback","error"].contains(&entry.kind.as_str()) && entry.text.is_some())
                    .and_then(|entry|entry.text.as_deref()).unwrap_or("");
                self.state.problema = Some("codex_prompt_bloqueado".into());
                self.state.problema_detalhe = Some(format!("{origin}: {reason}").trim_matches([' ',':']).chars().take(300).collect());
            }
            N::HookCompleted(n) if n.thread_id == self.thread_id && ["failed","blocked","stopped"].contains(&n.run.status.as_str()) => {
                self.hook_failed(&n.run,effects);
                return Ok(());
            }
            N::HookCompleted(n) => {
                self.flush_hook_streaks(Some(&hook_streak_prefix(&n.run)),effects);
                return Ok(());
            }
            N::CommandExecutionOutputDelta(n) => {
                let Some(command) = self.running_commands.get_mut(&n.item_id) else { return Ok(()) };
                command.tail.push_str(&n.delta);
                if command.tail.len() > OUTPUT_TAIL {
                    let cut = (command.tail.len() - OUTPUT_TAIL..).find(|&at|command.tail.is_char_boundary(at)).unwrap_or(0);
                    command.tail.drain(..cut);
                }
                // O delta chega sem limite de ritmo: o rabo sai no Tick, no máximo a cada `OUTPUT_EVERY`.
                if self.output_due.is_none() { self.output_due = Some(self.clock.monotonic_s + OUTPUT_EVERY); }
                return Ok(());
            }
            N::Warning(n) | N::GuardianWarning(n) if n.thread_id.as_deref().is_none_or(|thread|thread == self.thread_id) => {
                self.codex_notice(format!("Aviso do Codex: {}",n.message),n.thread_id.is_none(),effects);
                return Ok(());
            }
            // Não são falha e o app-server os repete a cada subida: vão ao diário, não à conversa.
            N::ConfigWarning(_) | N::DeprecationNotice(_) => {
                self.policy("unknown_private",json!({"kind":"codex_startup_warning","event":{"method":method,"params":params}}),effects);
                return Ok(());
            }
            N::McpServerStatusUpdated(n) if n.status == "failed" && n.thread_id.as_deref().is_none_or(|thread|thread == self.thread_id) => {
                let why = n.error.map(|error|format!(": {error}")).unwrap_or_default();
                // A falha de subida vem também com o `threadId` da conversa, a cada retomada dela: é configuração, não ocorrência.
                self.codex_notice(format!("O servidor MCP `{}` não subiu{why}",n.name),true,effects);
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.changed(effects,true);
        Ok(())
    }

    pub fn next_deadline(&self) -> Option<f64> {
        self.preview.deadline().into_iter().chain(self.thinking.deadline()).chain(self.rpc.values().filter(|rpc|!rpc.timed_out).map(|rpc|rpc.deadline))
            .chain(self.service_tier_pending.as_ref().map(|pending|pending.deadline)).chain(self.subscribe_due).chain(self.unsubscribed_turn_due())
            .chain(self.turn_probe_due()).chain(self.stall_due()).chain(self.output_due).chain(self.permission_resync_due()).min_by(f64::total_cmp)
    }

    /// Reaplicação pendente e enviável vence já: sessão parada não teria outro `Tick` para fazê-la.
    fn permission_resync_due(&self) -> Option<f64> {
        (self.permission_resync && self.headless && self.sendable() && !self.in_progress).then_some(self.permission_resync_at)
    }

    /// Reaplicação que falhou não libera os turnos: tenta de novo com espera crescente e, na terceira, sobe o
    /// processo de novo, que nasce com o modo gravado no arquivo da sessão.
    fn permission_resync_failed(&mut self,effects:&mut Vec<Effect>) {
        self.permission_resync_failures += 1;
        if self.permission_resync_failures < 3 {
            self.permission_resync = true;
            self.permission_resync_at = self.clock.monotonic_s + 2.0 * f64::from(self.permission_resync_failures);
            return;
        }
        tracing::warn!(session=%self.state.session,"codex: modo gravado não reaplicado em 3 tentativas; o processo sobe de novo com ele");
        // Até o processo novo subir, nenhum turno sai pelo antigo, que segue com o sandbox incerto.
        self.permission_resync = false;
        self.permission_resync_failures = 0;
        self.permission_restarting = true;
        self.counter += 1;
        effects.push(Effect::Respawn { operation_id:format!("permission_resync:{}:{}",self.generation,self.counter),reason:"restart".into(),
            patch:Value::Null,reply:json!({}) });
    }

    /// Turno sem terminal calado sem nada legítimo esperando (comando, ferramenta, pedido, compactação).
    fn stall_due(&self) -> Option<f64> {
        let waiting = self.compacting || !self.server_requests.is_empty() || !self.open_items.is_empty()
            || self.running_commands.values().any(|command|self.turn_id.as_deref() == Some(command.turn.as_str()));
        (self.headless && self.alive && self.in_progress && !waiting && self.turn_id.is_some() && self.stall_stopped != self.turn_id)
            .then_some(self.last_turn_event + TURN_STALL_AFTER)
    }

    /// Conferência do turno calado: só com a assinatura (ou o cano) entregando eventos e nenhuma em voo.
    fn turn_probe_due(&self) -> Option<f64> {
        let listening = if self.headless { self.ready } else { self.subscribed };
        let probing = self.rpc.values().any(|rpc|!rpc.timed_out && rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "turn_probe"));
        (self.alive && listening && self.in_progress && !probing).then_some(self.last_event + TURN_PROBE_AFTER)
    }

    /// Só vale sem assinatura: assinada, quem fecha o turno é o `turn/completed`.
    fn unsubscribed_turn_due(&self) -> Option<f64> {
        if self.headless || self.subscribed || !self.in_progress { return None; }
        self.in_progress_since.map(|since|since + UNSUBSCRIBED_TURN_TTL)
    }

    pub fn confirm_input(&mut self,operation_id:&str) -> Vec<Effect> {
        let ids:Vec<_> = self.rpc.iter().filter(|(_,rpc)|rpc.operation_id == operation_id
            && ["turn/start","turn/steer"].contains(&rpc.method.as_str())).map(|(id,_)|id.clone()).collect();
        for id in ids { self.rpc.remove(&id); }
        if let Some(wire) = self.wires.get_mut(operation_id) { wire.final_result = true; }
        let mut effects = vec![Effect::Reply { operation_id:operation_id.into(),disposition:Disposition::Accepted,payload:json!({"confirmed":true}) }];
        // O recibo no transcript prova a resposta reservada, inclusive a que ficou incerta.
        if let Some(entry) = self.reservations.iter().find(|r|r.reservation.operation_id == operation_id).map(|r|r.reservation.entry_id.clone()) {
            self.finish_reservation(&entry);
            effects.push(Effect::StateChanged);
        }
        effects
    }

    /// Pergunta da resposta reservada que esta operação escreve; a guarda do escritor só confere se ela segue aberta.
    pub fn reserved_question(&self,operation_id:&str) -> Option<String> {
        self.rpc.values().find(|rpc|rpc.operation_id == operation_id).and_then(|rpc|rpc.continuation.as_ref())
            .filter(|next|next["kind"] == "async_answer" && next["reserved"] == true)
            .and_then(|next|next["request_id"].as_str()).map(str::to_owned)
    }

    pub fn async_question_pending(&self,request_id:&str) -> bool { self.async_pending(request_id) }

    /// Assinatura da TUI fica fora do diário: repetir é inofensivo, a resposta só vale nesta conexão e,
    /// enquanto o rollout não existe, cada tentativa gravaria a fila inteira.
    pub fn volatile_write(&self,operation_id:&str) -> bool {
        !self.headless && self.rpc.values().any(|rpc|rpc.operation_id == operation_id && subscribe_rpc(rpc) && !rpc.timed_out)
    }

    pub fn write_is_current(&self,operation_id:&str) -> bool {
        self.wires.get(operation_id).is_none_or(|wire|(wire.request_id.is_none() || !wire.final_result)
            && wire.server_request.as_ref().is_none_or(|id|self.request_epochs.get(id).copied() == wire.server_epoch)
            // Resposta reservada só sai enquanto a pergunta dela continua aberta.
            && wire.request_id.as_ref().and_then(|id|self.rpc.get(id)).and_then(|rpc|rpc.continuation.as_ref())
                .filter(|next|next["kind"] == "async_answer" && next["reserved"] == true)
                .is_none_or(|next|next["request_id"].as_str().is_some_and(|id|self.async_pending(id)))
            && wire.request_id.as_ref().and_then(|id|self.rpc.get(id))
                .filter(|rpc|is_slash_rpc(rpc))
                .is_none_or(|rpc|!rpc.timed_out && rpc.params["threadId"] == self.thread_id.as_str())
            && wire.request_id.as_ref().and_then(|id|self.rpc.get(id))
                .filter(|rpc|rpc.continuation.as_ref().is_some_and(|next|next["kind"].as_str().is_some_and(|kind|kind.starts_with("subagent_"))))
                .is_none_or(|rpc|!rpc.timed_out && self.alive && rpc.continuation.as_ref().is_some_and(|next|next["root"]==self.thread_id)))
    }
}

fn is_slash_rpc(rpc:&Rpc) -> bool {
    rpc.continuation.as_ref().is_some_and(|next|matches!(next["kind"].as_str(),Some("slash_goal" | "slash_pwd")))
}

fn bootstrap_thread(rpc:&Rpc) -> bool { rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "bootstrap_thread") }

/// Passo da abertura sem terminal: sem a resposta dele a sessão não fica pronta.
fn opening_rpc(rpc:&Rpc) -> bool {
    rpc.continuation.as_ref().is_some_and(|next|matches!(next["kind"].as_str(),Some("bootstrap" | "bootstrap_thread" | "bootstrap_ready")))
}

/// Retomada sem terminal que ainda pede rodadas: a enxuta já não tem o que tirar.
fn can_resume_lean(rpc:&Rpc) -> bool {
    rpc.method == "thread/resume" && bootstrap_thread(rpc)
        && (rpc.params["excludeTurns"] != true || rpc.params.get("initialTurnsPage").is_some())
}

fn subscribe_rpc(rpc:&Rpc) -> bool { rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "subscribe") }

/// A reaprovação antecipada vencida fica para receber a resposta tardia. Ela só mexe nos hooks da
/// configuração, enquanto pedidos de turno continuam exigindo confirmação. O nível de esforço vencido da abertura
/// também não segura a sessão, que já abriu sem ele.
fn idle_rpc(rpc:&Rpc) -> bool {
    rpc.timed_out && rpc.continuation.as_ref().is_some_and(|next|next["kind"] == "bootstrap_ready"
        || next["kind"] == "hook_trust" && next["early"] == true && matches!(rpc.method.as_str(),"hooks/list" | "config/batchWrite"))
}
/// O `turn/start` de uma mensagem comum (a resposta assíncrona tem continuação).
fn input_turn(rpc:&Rpc) -> bool { rpc.method == "turn/start" && rpc.continuation.is_none() }
/// Operação de cima de uma leitura de catálogo de skills: sem ela nada foi escrito no turno.
fn skill_parent(rpc:&Rpc) -> Option<String> {
    rpc.continuation.as_ref().filter(|next|next["kind"] == "skill_lookup").and_then(|next|next["parent"].as_str()).map(str::to_owned)
}
/// A reaprovação de hooks nasce do motor, sem operação na fila: responder a ela derruba o ator.
fn in_queue(rpc:&Rpc) -> bool { !rpc.continuation.as_ref().is_some_and(|next|matches!(next["kind"].as_str(),Some("hook_trust" | "permission_resync"))) }
fn reserved_entry(rpc:&Rpc) -> Option<String> {
    rpc.continuation.as_ref().filter(|next|next["kind"] == "async_answer" && next["reserved"] == true)
        .and_then(|next|next["entry_id"].as_str()).map(str::to_owned)
}

/// O id da operação é o marcador gravado na fila: `subscribe:<geração>:<n>`, formato que só `subscribe` produz.
/// Registro anterior a ele não tem esse id e continua sendo restaurado como antes.
fn subscribe_operation(operation_id:&str) -> bool {
    let mut parts = operation_id.split(':');
    parts.next() == Some("subscribe") && parts.next().is_some_and(|n|n.parse::<u64>().is_ok())
        && parts.next().is_some_and(|n|n.parse::<u64>().is_ok()) && parts.next().is_none()
}

fn question_response(question:&Value,answers:&Value) -> Result<Value,RuntimeError> {
    let questions = question["questions"].as_array().ok_or_else(||invalid_answer("perguntas inválidas"))?;
    let answers = answers.as_array().filter(|answers|answers.len() == questions.len()).ok_or_else(||invalid_answer("responda a todas as perguntas"))?;
    let mut result = serde_json::Map::new();
    for answer in answers {
        let id = answer["question_id"].as_str().ok_or_else(||invalid_answer("a resposta não corresponde às perguntas pendentes"))?;
        let question = questions.iter().find(|q|q["id"] == id).ok_or_else(||invalid_answer("a resposta não corresponde às perguntas pendentes"))?;
        if result.contains_key(id) { return Err(invalid_answer("pergunta respondida duas vezes")); }
        let value = match answer["kind"].as_str() {
            Some("text") => {
                if question["options"].as_array().is_some_and(|o|!o.is_empty()) && question["isOther"] != true { return Err(invalid_answer("esta pergunta não aceita resposta em texto")); }
                answer["value"].as_str().filter(|s|!s.trim().is_empty()).ok_or_else(||invalid_answer("resposta vazia"))?.to_owned()
            }
            Some("option") => {
                let indices = answer["indices"].as_array().filter(|i|i.len() == 1).ok_or_else(||invalid_answer("escolha uma opção válida"))?;
                let index = indices[0].as_u64().ok_or_else(||invalid_answer("opção inválida"))?;
                question["options"].as_array().and_then(|options|options.get(index as usize)).and_then(|option|option["label"].as_str()).ok_or_else(||invalid_answer("opção inválida"))?.into()
            }
            _ => return Err(invalid_answer("responda à pergunta antes de enviar")),
        };
        result.insert(id.into(),json!({"answers":[value]}));
    }
    Ok(json!({"answers":result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn awaiting_hook_trust() -> Engine {
        let mut engine = Engine::new(json!({"name":"s","thread_id":"t","headless":true,"initialized":true,"ready":true,"cwd":"/w"}),
            1,ClockSample { monotonic_s:10.0,epoch_s:1.0 });
        assert!(!engine.plugins_changed().is_empty(),"a reaprovação saiu");
        engine
    }

    fn replies_to_hook_trust(effects:&[Effect]) -> usize {
        effects.iter().filter(|effect|matches!(effect,Effect::Reply { operation_id,.. } if operation_id.starts_with("hook_trust"))).count()
    }

    #[test]
    fn hook_trust_without_answer_replies_to_no_queue_operation() {
        let mut engine = awaiting_hook_trust();
        let effects = engine.apply(EngineInput::Tick,ClockSample { monotonic_s:41.0,epoch_s:32.0 }).unwrap();
        assert_eq!(replies_to_hook_trust(&effects),0,"{effects:?}");
    }

    #[test]
    fn hook_trust_on_a_lost_connection_replies_to_no_queue_operation() {
        let mut engine = awaiting_hook_trust();
        let written = engine.rpc.values().map(|rpc|rpc.operation_id.clone()).collect();
        let effects = engine.transport_lost("",&written);
        assert_eq!(replies_to_hook_trust(&effects),0,"{effects:?}");
    }

    #[test]
    fn shown_card_without_its_request_keeps_both_identity_errors() {
        let question = json!({"provider":"codex","request_id":"async:t:item:0","is_async":true,"questions":[{"id":"a","question":"Q?","options":[]}]});
        let mut engine = Engine::new(json!({"name":"s","thread_id":"t","headless":true,"initialized":true,"ready":true,
            "async_questions":[["async:t:item:0",question]],"async_seen":["item"]}),1,ClockSample { monotonic_s:10.0,epoch_s:1.0 });
        let store = Arc::new(InteractionStore::default());
        engine.set_interactions("key".into(),store.clone()).unwrap();
        // Outra vida tomou a chave: a pergunta assíncrona falha ao observar.
        store.bind(&InteractionBinding { key:"key".into(),conversation:"other".into(),generation:9 }).unwrap();
        let mut state = engine.shown_state();
        // Cartão de aprovação sem pedido do servidor por trás.
        state.options = Some(vec!["Permitir".into(),"Negar".into()]);
        engine.stamp_shown(&mut state);
        assert_eq!(state.problema.as_deref(),Some("runtime_falhou"));
        assert_eq!(state.problema_detalhe.as_deref(),Some("erro_interacao_indisponivel · erro_interacao_desatualizada"));
        assert!(state.options.is_none() && state.codex_question.is_none() && state.interaction_id.is_none());
    }

    #[test]
    fn accepted_turn_start_emits_input_consumed_before_rollout() {
        let clock = ClockSample { monotonic_s: 10.0, epoch_s: 1.0 };
        let mut engine = Engine::new(
            json!({"name":"s","thread_id":"t","headless":true,"initialized":true,"ready":true,"cwd":"/w"}),
            1,
            clock,
        );
        let effects = engine.command(RuntimeCommand {
            operation_id: "op-fast".into(),
            kind: OperationKind::Input,
            payload: json!({"text":"oi"}),
        }, clock).unwrap();
        let req_id = effects.iter().find_map(|e| match e {
            Effect::Write { frame, .. } if frame["method"] == "turn/start" => Some(frame["id"].clone()),
            _ => None,
        }).expect("turn/start enviado");
        let reply = engine.apply(EngineInput::Line(json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"turn": {"id": "turn-1", "status": "inProgress"}}
        })), ClockSample { monotonic_s: 10.1, epoch_s: 1.1 }).unwrap();
        assert!(
            reply.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-fast")),
            "aceite de turn/start deve emitir InputConsumed imediatamente: {reply:?}"
        );
    }
}
