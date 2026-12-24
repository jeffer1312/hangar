//! Motor do Antigravity sem terminal: o `agy acp` (Agent Client Protocol, JSON-RPC por linha) atrás do cano.
//! O `acp::Session` do crate só decodifica o que o agente manda (atualizações e pedidos); os pedidos do
//! cliente e as respostas são daqui, com id próprio por geração, para a resposta de uma vida nunca casar com a outra.
//! A resposta do `session/prompt` só chega no fim do turno: a mensagem se resolve pela escrita, e o turno pela resposta.
use super::{LiveBuffer, ended_payload};
use super::protocol::*;
use crate::interactions::{ExpectedInteraction,InteractionBinding,InteractionError,InteractionKind,InteractionStore,native_target,runtime_error};
use crate::session_open::PermissionMode;
use hangar_antigravity::{acp,form};
use hangar_api::state::StateEvent;
use serde_json::{Value,json};
use std::collections::{BTreeMap,BTreeSet};
use std::sync::Arc;

/// Pedido do cliente sem resposta neste prazo vira incerto (o prompt não tem prazo: dura o turno).
const RPC_LIMIT:f64 = 30.0;
/// O `session/cancel` que não fecha o turno neste prazo: o processo sobe de novo (como o T3 Code).
const CANCEL_LIMIT:f64 = 15.0;
/// Turno sem nenhuma saída do agy por este tempo, sem ferramenta, pergunta ou abertura pendente, é dado por perdido
/// (o agy deixa o `session/prompt` aberto enquanto acha que tem subagente vivo): o turno é cancelado, como no T3 Code.
const INACTIVITY_LIMIT:f64 = 15.0 * 60.0;
const SETTLE_DEBOUNCE:f64 = 3.0;
const REPLY_QUIET_LIMIT:f64 = 120.0;
const COMMAND_HOLD_LIMIT:f64 = 30.0 * 60.0;

#[derive(Clone,Debug,PartialEq)]
enum Call { Initialize, Authenticate, Open { resumed:bool }, BootMode, BootModel(String), ClearOpen, ClearMode, ClearModel(String), Prompt, SetModel(String), SetMode(PermissionMode) }

struct ClearState {
    operation_id:String,
    previous_conversation:String,
    wanted_permission:PermissionMode,
    wanted_model:Option<String>,
    opened:bool,
    mode_tried:bool,
    model_tried:bool,
}

struct Rpc { operation_id:Option<String>, parent:Option<String>, call:Call, deadline:Option<f64>, timed_out:bool }

#[derive(Clone,Copy,PartialEq)]
enum WireKind { Prompt { steer:bool }, Answer, Cancel, Rpc }

struct Wire { kind:WireKind, request_id:Option<String>, server_request:Option<RequestId>, server_epoch:Option<u64>, interaction:Option<ExpectedInteraction>, final_result:bool }

fn error(code:&str,message:&str) -> RuntimeError { RuntimeError::new(code,message) }
fn unsupported() -> RuntimeError { error("antigravity_unsupported","o Antigravity sem terminal não atende esta operação") }
fn text(value:&Value) -> Option<String> { value.as_str().filter(|s|!s.is_empty()).map(str::to_owned) }

/// Pergunta do agente: vem pelo mesmo pedido da permissão, mas as opções são respostas, não aprovações.
fn is_question(request:&Value) -> bool {
    form::is_form(request) || request["params"]["toolCall"]["toolCallId"].as_str().is_some_and(|id|id.starts_with("interaction_"))
}

/// Pedido do agy que espera a escolha da pessoa: a permissão ou o formulário de perguntas.
fn is_agent_request(line:&Value) -> bool { line["method"] == "session/request_permission" || form::is_form(line) }

/// A resposta que fecha um pedido aberto sem escolha: o formulário e a permissão têm formatos próprios.
fn cancel_reply(id:&impl serde::Serialize,request:&Value) -> Value {
    let result = if form::is_form(request) { form::cancel() } else { json!({"outcome":{"outcome":"cancelled"}}) };
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn request_kind(request:&Value) -> InteractionKind {
    if is_question(request) { InteractionKind::Question } else { InteractionKind::Approval }
}

enum Answer { Option(String), Cancel }

const SCHEDULE_TITLES:[&str;2] = ["Run schedule","Running schedule"];
const LIVE_TOOL_TEXT_LIMIT:usize = 8_000;

/// A ferramenta do `agy` na faixa ao vivo, com e sem terminal. Arquivo inteiro escrito pela ferramenta não vai ao vivo
/// para todos os clientes: fica o rabo, e o definitivo vem do transcript.
pub(crate) fn live_tool(name:&str,mut input:serde_json::Map<String,Value>) -> String {
    for value in input.values_mut() {
        if let Some(text) = value.as_str().filter(|t|t.chars().count() > LIVE_TOOL_TEXT_LIMIT) {
            let tail:String = text.chars().rev().take(LIVE_TOOL_TEXT_LIMIT).collect::<Vec<_>>().into_iter().rev().collect();
            *value = Value::String(format!("[…] {tail}"));
        }
    }
    super::live_tool_text(name,&Value::Object(input))
}
const KNOWN_KINDS:[&str;4] = ["allow_once","allow_always","reject_once","reject_always"];

fn not_found(detail:&str) -> bool { detail.contains("(code 404)") || detail.contains("Error 404,") || detail.contains("HTTP 404") }

/// Comando que não é servidor e agendamento seguem depois do prompt e avisam sozinhos quando acabam.
fn outlives_prompt(kind:Option<&str>,title:Option<&str>,input:Option<&Value>) -> bool {
    // Sem a entrada ainda não se sabe se é servidor: não segura o turno por um comando que pode nunca acabar.
    title.is_some_and(|t|SCHEDULE_TITLES.contains(&t)) || (kind == Some("execute") && input.is_some_and(|i|i["IsDaemon"] != true))
}

/// O aviso do "permitir sempre" vale só para essa opção.
fn option_warning(option:&Value) -> Option<String> {
    let warning = &option["_meta"]["agy.security.warning"];
    let text = warning.as_str().or_else(||warning["message"].as_str()).or_else(||warning["title"].as_str())?.trim();
    (!text.is_empty()).then(||text.chars().take(512).collect())
}

/// O que o cartão mostra, na ordem em que a escolha da pessoa volta: a permissão por tipo de opção, com Cancelar.
fn answers(request:&Value) -> Vec<(String,Answer)> {
    let options = request["params"]["options"].as_array().cloned().unwrap_or_default();
    let id = |option:&Value| option["optionId"].as_str().filter(|id|!id.trim().is_empty()).map(str::to_owned);
    let named = |option:&Value| Some((option["name"].as_str().map(str::trim).filter(|n|!n.is_empty()).map(str::to_owned).or_else(||id(option))?,Answer::Option(id(option)?)));
    if is_question(request) { return options.iter().filter_map(named).collect(); }
    let of_kind = |kind:&str| options.iter().find(|option|option["kind"] == kind).and_then(|option|Some((option,id(option)?)));
    let mut out = Vec::new();
    if let Some((_,id)) = of_kind("allow_once") { out.push(("Permitir uma vez".to_owned(),Answer::Option(id))); }
    if let Some((option,id)) = of_kind("allow_always") {
        let label = option_warning(option).map_or_else(||"Permitir nesta conversa".to_owned(),|warning|format!("Permitir nesta conversa ({warning})"));
        out.push((label,Answer::Option(id)));
    }
    if let Some((_,id)) = of_kind("reject_once") { out.push(("Negar".to_owned(),Answer::Option(id))); }
    if let Some((_,id)) = of_kind("reject_always") { out.push(("Negar sempre".to_owned(),Answer::Option(id))); }
    // Tipo que o agy ainda não usava: a opção aparece com o nome dele em vez de sumir.
    out.extend(options.iter().filter(|option|!option["kind"].as_str().is_some_and(|kind|KNOWN_KINDS.contains(&kind))).filter_map(named));
    out.push(("Cancelar".to_owned(),Answer::Cancel));
    out
}

/// Sufixos de esforço nos ids do `agy models` (`gemini-4-neon-high`): o app manda modelo e esforço separados.
const EFFORTS:[&str;4] = ["low","medium","high","xhigh"];

/// O id do `session/set_model`: o modelo pedido (ou o atual) sem o esforço que tinha, com o esforço pedido.
fn model_id(model:Option<&str>,effort:Option<&str>,current:Option<&str>) -> Option<String> {
    let base = model.or(current)?;
    let Some(effort) = effort else { return Some(base.to_owned()) };
    let bare = EFFORTS.iter().find_map(|e|base.strip_suffix(&format!("-{e}"))).unwrap_or(base);
    Some(format!("{bare}-{effort}"))
}

pub struct Engine {
    interactions:Option<(String,Arc<InteractionStore>)>,
    generation:u64,
    clock:ClockSample,
    counter:u64,
    alive:bool,
    initialized:bool,
    ready:bool,
    booting:Option<String>,
    clearing:Option<ClearState>,
    /// Conversas encerradas por `/clear` nesta vida do processo: notificações atrasadas delas são ignoradas.
    closed_conversations:BTreeSet<String>,
    /// `session/close` em voo: fora de `rpc`, a resposta só registra a recusa.
    closing:BTreeSet<String>,
    in_progress:bool,
    turn_id:Option<String>,
    conversation:String,
    cwd:String,
    brain_dir:Option<String>,
    model:Option<String>,
    wanted_model:Option<String>,
    mode:Option<String>,
    permission_mode:PermissionMode,
    models:Vec<acp::Choice>,
    modes:Vec<acp::Choice>,
    tier:Option<String>,
    token_usage:Value,
    state:StateEvent,
    preview:LiveBuffer,
    thinking:LiveBuffer,
    tool:Option<String>,
    /// A mesma chamada da faixa, saneada para a linha da lista.
    current_tool:Option<hangar_transcript::current_tool::CurrentTool>,
    rpc:BTreeMap<String,Rpc>,
    server_requests:Vec<(RequestId,Value)>,
    request_epochs:BTreeMap<RequestId,u64>,
    answering:BTreeSet<RequestId>,
    wires:BTreeMap<String,Wire>,
    policies:BTreeMap<RequestId,String>,
    cancel_due:Option<f64>,
    /// Consulta assíncrona de atividade recente em subagentes antes de cancelar o turno por silêncio.
    subagent_probe:Option<RequestId>,
    subagent_probe_started:Option<f64>,
    subagent_probe_due:Option<f64>,
    /// Ferramentas do turno (do agy ou de subagente) ainda sem fim: seguram o relógio do silêncio.
    /// `true` = continua depois do prompt (comando que não é servidor, agendamento) e avisa sozinha quando acaba.
    open_tools:BTreeMap<String,bool>,
    /// Prompt já respondido, mas o agy segue: comando de fundo rodando ou resposta sem prompt (acordou sozinho).
    held:bool,
    /// Resposta que o agy começou sem prompt aberto; termina no `usage_update` dela.
    reply_open:bool,
    /// Nada mais segura o turno: ele fecha nesta hora se nada recomeçar antes.
    settle_at:Option<f64>,
    /// Última saída do turno (texto, pensamento, ferramenta, pergunta); metadado não conta.
    progress_at:f64,
    /// O modelo já respondeu algo neste pedido: um 404 depois disso é passageiro.
    turn_output:bool,
    /// Comandos de barra que o agy anunciou (`available_commands_update`).
    commands:Vec<String>,
    /// O pedido da pessoa já recebeu o "continue" automático uma vez.
    resumed:bool,
    /// O turno foi cancelado (Parar ou silêncio): não recomeça sozinho nem segura comando de fundo.
    stopping:bool,
    /// Falha do modelo que o agy manda como texto: vira o aviso do turno quando ele termina. Com a hora em que chegou:
    /// o prazo da cota conta dela, não do fim do turno, que pode vir bem depois.
    turn_failure:Option<(String,f64)>,
    /// A abertura já pediu o modo uma vez nesta vida: recusado, segue sem ele (com nota).
    boot_mode_tried:bool,
    /// Prompt inicial escrito no fio (`!steer` após `WriteOutcome::Written`) aguardando a primeira saída do turno para marcar `consumed`.
    active_prompt_op:Option<String>,
    last_event:f64,
    decoder:acp::Session,
}

impl Engine {
    /// Abertura pelo ator: modo gravado desconhecido recusa antes do motor existir.
    pub fn new_checked(metadata:Value,generation:u64,clock:ClockSample) -> Result<Self,RuntimeError> {
        let mode = super::antigravity_launch::stored_mode(&metadata)?;
        Ok(Self::new(metadata,generation,clock,mode))
    }

    fn new(metadata:Value,generation:u64,clock:ClockSample,permission_mode:PermissionMode) -> Self {
        let conversation = metadata["conversation_id"].as_str().filter(|id|hangar_antigravity::paths::valid_conversation_id(id)).unwrap_or("").to_owned();
        Self { interactions:None,generation,clock,counter:metadata["runtime_counter"].as_u64().unwrap_or(0),
            alive:true,initialized:metadata["initialized"] == true,ready:metadata["ready"] == true,booting:None,clearing:None,closed_conversations:BTreeSet::new(),closing:BTreeSet::new(),in_progress:false,turn_id:None,
            cwd:metadata["cwd"].as_str().unwrap_or("").into(),brain_dir:text(&metadata["brain_dir"]),
            model:text(&metadata["current_model"]),wanted_model:text(&metadata["model"]),mode:text(&metadata["mode"]),permission_mode,
            models:Vec::new(),modes:Vec::new(),tier:None,token_usage:Value::Null,
            state:StateEvent { session:metadata["name"].as_str().unwrap_or("").into(),state:"idle".into(),headless:true,..StateEvent::default() },
            preview:LiveBuffer::default(),thinking:LiveBuffer::default(),tool:None,current_tool:None,
            rpc:BTreeMap::new(),server_requests:Vec::new(),request_epochs:BTreeMap::new(),answering:BTreeSet::new(),
            wires:BTreeMap::new(),policies:BTreeMap::new(),cancel_due:None,subagent_probe:None,subagent_probe_started:None,subagent_probe_due:None,open_tools:BTreeMap::new(),held:false,reply_open:false,settle_at:None,progress_at:clock.monotonic_s,turn_output:false,commands:Vec::new(),resumed:false,stopping:false,
            turn_failure:None,boot_mode_tried:false,active_prompt_op:None,last_event:clock.monotonic_s,
            decoder:acp::Session::new(String::new(),None),conversation }
    }

    pub(super) fn conversation(&self) -> &str { &self.conversation }
    pub fn problem(&self) -> Option<&str> { self.state.problema.as_deref() }

    /// O transcript da conversa: só existe depois que o `agy` a abriu.
    fn transcript(&self) -> Option<String> {
        let dir = self.brain_dir.as_deref()?;
        hangar_antigravity::paths::valid_conversation_id(&self.conversation).then(||
            std::path::Path::new(dir).join(&self.conversation).join(".system_generated").join("logs").join("transcript_full.jsonl")
                .to_string_lossy().into_owned())
    }

    fn prompt_open(&self) -> bool { self.rpc.values().any(|rpc|rpc.call == Call::Prompt) }

    /// Um prompt por vez: o agy trata o segundo como orientação do turno, e a fila só manda turno novo.
    pub(super) fn deliverable(&self) -> bool {
        self.alive && self.ready && self.booting.is_none() && self.clearing.is_none() && !self.in_progress && !self.prompt_open() && self.server_requests.is_empty()
    }

    pub fn park_idle(&self,now:f64) -> Option<f64> {
        let open = !self.alive || self.in_progress || self.held || self.booting.is_some() || self.clearing.is_some() || !self.server_requests.is_empty()
            || self.rpc.values().any(|rpc|!rpc.timed_out);
        (!open).then(||now - self.last_event)
    }

    pub fn next_deadline(&self) -> Option<f64> {
        self.preview.deadline().into_iter().chain(self.thinking.deadline())
            .chain(self.rpc.values().filter(|rpc|!rpc.timed_out).filter_map(|rpc|rpc.deadline))
            .chain(self.cancel_due.filter(|_|self.in_progress))
            // Prazo que o `tick` não consome nesse estado não entra: vencido, faria o ator girar sem parar.
            .chain(self.subagent_probe_due.filter(|_|self.in_progress && self.cancel_due.is_none()))
            .chain(self.silence_limit().filter(|_|self.in_progress && self.cancel_due.is_none() && self.subagent_probe.is_none()).map(|limit|self.progress_at + limit))
            .chain(self.settle_at.filter(|_|!self.in_progress))
            .chain((self.held && !self.in_progress && self.reply_open).then_some(self.progress_at + REPLY_QUIET_LIMIT))
            .chain((self.held && !self.in_progress && self.open_tools.values().any(|outlives|*outlives)).then_some(self.progress_at + COMMAND_HOLD_LIMIT))
            .min_by(f64::total_cmp)
    }

    /// O que ainda segura um turno cujo prompt já foi respondido.
    fn holding(&self) -> bool { self.reply_open || !self.server_requests.is_empty() || self.open_tools.values().any(|outlives|*outlives) }

    fn arm_settle(&mut self,now:f64) {
        if self.held && !self.in_progress && !self.holding() { self.settle_at = Some(now + SETTLE_DEBOUNCE); }
    }

    fn release_hold(&mut self,effects:&mut Vec<Effect>) {
        if !self.held { return; }
        self.held = false; self.reply_open = false; self.settle_at = None;
        self.open_tools.clear();
        self.clear_live(effects);
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    fn pending_reply(&self) -> bool {
        self.brain_dir.as_deref().is_some_and(|dir|hangar_antigravity::inbox::pending_reply(std::path::Path::new(dir),&self.conversation))
    }

    /// Silêncio que encerra o turno: pergunta aberta e abertura seguram sem prazo (esperam a pessoa); ferramenta
    /// aberta segura até o teto dos comandos, porque o agy às vezes perde o aviso de fim.
    fn silence_limit(&self) -> Option<f64> {
        if self.booting.is_some() || !self.server_requests.is_empty() { return None; }
        Some(if self.open_tools.is_empty() { INACTIVITY_LIMIT } else { COMMAND_HOLD_LIMIT })
    }

    pub(super) fn input_frame_template(&self) -> Value {
        json!({"jsonrpc":"2.0","id":format!("agy:{}:{}",self.generation,u64::MAX),"method":"session/prompt",
            "params":{"sessionId":self.conversation,"prompt":[]}})
    }

    pub fn view(&self) -> Value {
        let mut state = self.shown_state();
        self.stamp_shown(&mut state);
        serde_json::to_value(state).unwrap_or(Value::Null)
    }

    /// A ferramenta em uso para a linha da lista, só com o turno rodando.
    pub fn current_tool(&self) -> Option<hangar_transcript::current_tool::CurrentTool> {
        self.current_tool.clone().filter(|_|self.alive && (self.in_progress || self.held))
    }

    pub fn control_view(&self) -> Value {
        json!({"alive":self.alive,"initialized":self.initialized,"ready":self.ready,"in_progress":self.in_progress,"iniciando":self.booting.is_some(),
            "headless":true,"connected":false,"conversation_id":self.conversation,"rollout_path":self.transcript(),"turn_id":self.turn_id,
            "current_model":self.model,"mode":self.mode,"permission_mode":self.permission_mode.name(),"tier":self.tier,
            "models":self.models.iter().map(|m|json!({"id":m.id,"name":m.name})).collect::<Vec<_>>(),
            "token_usage":self.token_usage,"runtime_counter":self.counter,"deliverable":self.deliverable(),
            "pending":self.server_requests.iter().map(|(id,request)|json!({"request_id":id,"request":request})).collect::<Vec<_>>()})
    }

    fn shown_state(&self) -> StateEvent {
        let mut state = self.state.clone();
        let asked = self.server_requests.first();
        state.state = if !self.alive { "dead" } else if asked.is_some() { "awaiting_input" } else if self.in_progress || self.held { "working" } else { "idle" }.into();
        state.label = self.booting.as_ref().map(|_|"Abrindo a conversa…".into());
        // A pílula de modo lê o campo do Claude, como no Antigravity com terminal.
        state.claude_permission_mode = Some(self.permission_mode.name().into());
        state.question = None; state.options = None; state.codex_question = None;
        if let Some(questions) = asked.and_then(|(_,request)|form::questions(request)) {
            // Várias perguntas vão só no formulário, como no Codex: a lista simples de opções serve a uma escolha.
            state.question = questions.first().map(|q|q.question.clone());
            // `form`: a resposta volta pelo formulário, que aceita texto livre também na múltipla escolha (na TUI, Enter
            // em "Other" de uma múltipla escolha envia o menu inteiro).
            state.codex_question = json!({"provider":"antigravity","form":true,"questions":form::card(&questions)}).as_object().cloned();
        } else if let Some((_,request)) = asked {
            let params = &request["params"];
            let title = params["toolCall"]["title"].as_str().map(str::trim).filter(|t|!t.is_empty());
            let question_text = if is_question(request) { title.unwrap_or("Escolha uma opção.").to_owned() }
                else { title.map_or_else(||"O Antigravity pede permissão para agir".to_owned(),|title|format!("Permitir: {title}?")) };
            let option_labels: Vec<String> = answers(request).into_iter().map(|(label,_)|label).collect();
            if is_question(request) && !option_labels.is_empty() {
                let ask_options: Vec<Value> = option_labels.iter().map(|label| json!({
                    "label": label, "description": "", "preview": ""
                })).collect();
                state.codex_question = json!({
                    "provider": "antigravity",
                    "questions": [{
                        "header": "",
                        "question": question_text,
                        "multiSelect": false,
                        "isOther": false,
                        "options": ask_options
                    }]
                }).as_object().cloned();
            }
            state.question = Some(question_text);
            state.options = Some(option_labels);
        }
        state
    }

    /// A escolha da pergunta de uma opção só (`session/request_permission` com `interaction_*`).
    fn single_answer(request:&Value,payload:&Value) -> Result<Value,RuntimeError> {
        let list = payload["answers"].as_array().filter(|a| a.len() == 1)
            .ok_or_else(||error("antigravity_answer_invalid","resposta inválida para a pergunta"))?;
        let first = &list[0];
        let index = first["indices"].as_array()
            .filter(|indices| first["kind"] == "option" && indices.len() == 1)
            .and_then(|indices| indices[0].as_u64())
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(||error("antigravity_answer_invalid","opção fora da pergunta"))?;
        match answers(request).into_iter().nth(index) {
            Some((_,Answer::Option(option_id))) => Ok(json!({"outcome":"selected","optionId":option_id})),
            Some((_,Answer::Cancel)) => Ok(json!({"outcome":"cancelled"})),
            None => Err(error("antigravity_answer_invalid","opção fora da pergunta")),
        }
    }

    fn binding(&self,key:&str) -> InteractionBinding { InteractionBinding { key:key.into(),conversation:self.conversation.clone(),generation:self.generation } }

    fn stamp_shown(&self,state:&mut StateEvent) {
        if state.options.is_none() && state.codex_question.is_none() { return; }
        let id = (|| -> Result<String,InteractionError> {
            let (key,store) = self.interactions.as_ref().filter(|_|!self.conversation.is_empty()).ok_or(InteractionError::Unavailable)?;
            let (id,request) = self.server_requests.first().ok_or(InteractionError::Unavailable)?;
            let revision = self.request_epochs.get(id).ok_or(InteractionError::Unavailable)?.to_string();
            store.observe_revision(&self.binding(key),&native_target(request_kind(request),&self.conversation,&json!(id)),Some(request.clone()),Some(revision))?
                .ok_or(InteractionError::Unavailable)
        })();
        match id {
            Ok(id) => {
                if let Some(question) = state.codex_question.as_mut() {
                    question.insert("interaction_id".into(), json!(id));
                }
                state.interaction_id = Some(id);
            }
            Err(error) => { crate::interactions::mark_unidentified(state,error); state.options = None; state.codex_question = None; state.interaction_id = None; }
        }
    }

    pub fn set_interactions(&mut self,key:String,store:Arc<InteractionStore>) -> Result<(),RuntimeError> {
        self.interactions = Some((key,store));
        self.bind_interactions()
    }

    fn bind_interactions(&self) -> Result<(),RuntimeError> {
        if !self.conversation.is_empty() && let Some((key,store)) = &self.interactions { store.bind(&self.binding(key)).map_err(runtime_error)?; }
        Ok(())
    }

    fn expected(&self,payload:&Value) -> Result<ExpectedInteraction,RuntimeError> {
        let supplied = payload["interaction_id"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Missing))?;
        let (key,store) = self.interactions.as_ref().filter(|_|!self.conversation.is_empty()).ok_or_else(||runtime_error(InteractionError::Unavailable))?;
        store.expected(&self.binding(key),Some(supplied)).map_err(runtime_error)
    }

    fn check_request(&self,expected:&ExpectedInteraction,id:&RequestId,request:&Value) -> Result<(),RuntimeError> {
        if self.answering.contains(id) { return Err(runtime_error(InteractionError::Changed)); }
        let revision = self.request_epochs.get(id).ok_or_else(||runtime_error(InteractionError::Unavailable))?.to_string();
        expected.check(&native_target(request_kind(request),&self.conversation,&json!(id)),request,Some(&revision)).map_err(runtime_error)
    }

    pub fn write_interaction(&self,id:&str) -> Option<&ExpectedInteraction> { self.wires.get(id)?.interaction.as_ref() }

    pub fn interaction_source(&self,expected:&ExpectedInteraction) -> Option<ExpectedInteraction> {
        let native = expected.native_id(None).ok()?;
        let (id,request) = self.server_requests.iter().find(|(id,_)|json!(id) == native)?;
        let (key,_) = self.interactions.as_ref()?;
        Some(ExpectedInteraction { binding:self.binding(key),target:native_target(request_kind(request),&self.conversation,&native),
            interaction_id:expected.interaction_id.clone(),semantic:request.clone(),source_revision:Some(self.request_epochs.get(id)?.to_string()) })
    }

    pub fn interaction_write_error(&self,id:&str) -> Option<RuntimeError> {
        let expected = self.wires.get(id)?.interaction.as_ref()?;
        let check = || -> Result<(),RuntimeError> {
            if self.expected(&json!({"interaction_id":expected.interaction_id}))? != *expected { return Err(runtime_error(InteractionError::Changed)); }
            let native = expected.native_id(None).map_err(runtime_error)?;
            let (id,request) = self.server_requests.iter().find(|(id,_)|json!(id) == native).ok_or_else(||runtime_error(InteractionError::Changed))?;
            let revision = self.request_epochs.get(id).ok_or_else(||runtime_error(InteractionError::Changed))?.to_string();
            expected.check(&native_target(request_kind(request),&self.conversation,&native),request,Some(&revision)).map_err(runtime_error)
        };
        check().err()
    }

    pub fn write_is_current(&self,id:&str) -> bool {
        self.wires.get(id).is_none_or(|wire|!wire.final_result
            && wire.server_request.as_ref().is_none_or(|request|self.request_epochs.get(request).copied() == wire.server_epoch))
    }

    pub fn forget_policy(&mut self,request_id:&RequestId) {
        self.policies.remove(request_id);
        if self.subagent_probe.as_ref() == Some(request_id) {
            self.subagent_probe = None;
            self.subagent_probe_started = None;
            self.subagent_probe_due = None;
        }
    }

    fn clear_subagent_probe(&mut self) {
        if let Some(id) = self.subagent_probe.take() {
            self.policies.remove(&id);
        }
        self.subagent_probe_started = None;
        self.subagent_probe_due = None;
    }

    pub fn confirm_input(&mut self,operation_id:&str) -> Vec<Effect> {
        if let Some(wire) = self.wires.get_mut(operation_id) { wire.final_result = true; }
        vec![Effect::Reply { operation_id:operation_id.into(),disposition:Disposition::Accepted,payload:json!({"confirmed":true}) }]
    }

    pub(super) fn queue_problem(&mut self,detail:Option<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        if super::queue::queue_problem(&mut self.state,detail) { effects.push(Effect::StateChanged); }
        effects
    }

    pub fn set_problem(&mut self,code:&str,detail:Option<String>) -> Vec<Effect> {
        self.put_problem(code,detail.map(|d|d.chars().take(300).collect()));
        vec![Effect::StateChanged]
    }

    fn put_problem(&mut self,code:&str,detail:Option<String>) {
        if crate::problem_gate::keeps(self.state.problema.as_deref(),code) { return; }
        self.state.problema = Some(code.into());
        self.state.problema_detalhe = detail;
    }

    pub fn clear_problem(&mut self,code:&str) -> Vec<Effect> {
        if self.state.problema.as_deref() != Some(code) { return Vec::new(); }
        self.state.problema = None; self.state.problema_detalhe = None;
        vec![Effect::StateChanged]
    }

    fn policy(&mut self,kind:&str,payload:Value,effects:&mut Vec<Effect>) -> RequestId {
        self.counter += 1;
        let request_id = RequestId::String(format!("policy:{}:{}",self.generation,self.counter));
        self.policies.insert(request_id.clone(),kind.into());
        effects.push(Effect::Policy { kind:kind.into(),request_id:request_id.clone(),payload });
        request_id
    }

    /// Pede a cota da conta ao fim do turno; sem entrar em `policies`, porque o ator não responde.
    fn agy_quota(&mut self,effects:&mut Vec<Effect>) {
        self.counter += 1;
        effects.push(Effect::Policy { kind:"agy_quota".into(),request_id:RequestId::String(format!("policy:{}:{}",self.generation,self.counter)),payload:json!({}) });
    }

    fn note(&mut self,text:String,effects:&mut Vec<Effect>) { self.policy("local_output",json!({"text":text}),effects); }

    fn publish(&self,channel:&str,text:String,effects:&mut Vec<Effect>) {
        effects.push(Effect::Publish { channel:channel.into(),data:json!({"session":self.state.session,"text":text,"md":true,"full":true,"vivo":true}) });
    }

    fn publish_end(&self,channel:&str,ended:String,effects:&mut Vec<Effect>) {
        effects.push(Effect::Publish { channel:channel.into(),data:ended_payload(&self.state.session,ended) });
    }

    fn finish_live_text(&mut self,effects:&mut Vec<Effect>) {
        if let Some(text) = self.preview.finish() { self.publish_end("preview",text,effects); }
        if let Some(text) = self.thinking.finish() { self.publish_end("thinking",text,effects); }
    }

    fn clear_live_text(&mut self,effects:&mut Vec<Effect>) {
        if let Some(text) = self.preview.clear() { self.publish("preview",text,effects); }
        if let Some(text) = self.thinking.clear() { self.publish("thinking",text,effects); }
    }

    fn clear_live(&mut self,effects:&mut Vec<Effect>) {
        self.clear_live_text(effects);
        if self.tool.take().is_some() { self.publish("tool",String::new(),effects); }
        self.current_tool = None;
    }

    /// Pedido do cliente com id desta geração; a resposta chega por `reply`.
    fn send(&mut self,operation_id:Option<String>,parent:Option<String>,call:Call,method:&str,params:Value,effects:&mut Vec<Effect>) -> String {
        self.counter += 1;
        let id = format!("agy:{}:{}",self.generation,self.counter);
        let deadline = (call != Call::Prompt).then_some(self.clock.monotonic_s + RPC_LIMIT);
        if let Some(op) = &operation_id {
            let kind = if call == Call::Prompt { WireKind::Prompt { steer:false } } else { WireKind::Rpc };
            self.wires.insert(op.clone(),Wire { kind,request_id:Some(id.clone()),server_request:None,server_epoch:None,interaction:None,final_result:false });
        }
        self.rpc.insert(id.clone(),Rpc { operation_id:operation_id.clone(),parent,call,deadline,timed_out:false });
        effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),operation_id });
        id
    }

    /// `initialize` → `authenticate` → `session/resume` (conversa conhecida) ou `session/new` → modo e modelo → pronta.
    pub fn bootstrap(&mut self,operation_id:String) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        self.initialized = false; self.ready = false; self.boot_mode_tried = false;
        self.booting = Some(operation_id.clone());
        let params = json!({"protocolVersion":acp::PROTOCOL_VERSION,
            "clientCapabilities":acp::client_capabilities(),
            "clientInfo":{"name":"hangar","version":env!("CARGO_PKG_VERSION")}});
        self.send(Some(format!("{operation_id}:initialize")),Some(operation_id),Call::Initialize,"initialize",params,&mut effects);
        effects.push(Effect::StateChanged);
        Ok(effects)
    }

    fn boot_failed(&mut self,code:&str,detail:String,effects:&mut Vec<Effect>) {
        tracing::warn!(session=%self.state.session,code,"antigravity: a conversa não abriu");
        self.put_problem(code,Some(detail.chars().take(300).collect()));
        if let Some(parent) = self.booting.take() {
            effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Rejected,payload:json!({"error":detail}) });
        }
        effects.push(Effect::StateChanged);
    }

    /// O que falta da abertura depois da conversa aberta: o modo e o modelo pedidos, um de cada vez.
    fn boot_next(&mut self,effects:&mut Vec<Effect>) {
        let Some(parent) = self.booting.clone() else { return };
        let wanted_mode = super::antigravity_launch::acp_mode(self.permission_mode);
        // A retomada pode não listar os modos: o pedido vai assim mesmo, e a recusa só vira nota.
        if let Some(mode) = wanted_mode.filter(|m|self.mode.as_deref() != Some(*m) && (self.modes.is_empty() || self.modes.iter().any(|c|c.id == *m)))
            && !self.boot_mode_tried {
            self.boot_mode_tried = true;
            let params = json!({"sessionId":self.conversation,"modeId":mode});
            self.send(Some(format!("{parent}:mode")),Some(parent),Call::BootMode,"session/set_mode",params,effects);
            return;
        }
        if let Some(model) = self.wanted_model.clone().filter(|m|self.model.as_deref() != Some(m.as_str()))
            && !self.rpc.values().any(|rpc|matches!(rpc.call,Call::BootModel(_))) {
            // Uma tentativa por abertura: a recusa não repete o pedido.
            self.wanted_model = None;
            let params = json!({"sessionId":self.conversation,"modelId":model});
            self.send(Some(format!("{parent}:model")),Some(parent),Call::BootModel(model),"session/set_model",params,effects);
            return;
        }
        self.booting = None;
        self.initialized = true; self.ready = true;
        self.clear_problem_codes();
        effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Accepted,payload:json!({"ready":true}) });
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    fn clear_problem_codes(&mut self) {
        if matches!(self.state.problema.as_deref(),Some("antigravity_sem_login" | "antigravity_conversa_nao_abriu" | "headless_caiu")) {
            self.state.problema = None; self.state.problema_detalhe = None;
        }
    }

    fn clear_parent(&self) -> Option<&str> { self.clearing.as_ref().map(|c| c.operation_id.as_str()) }

    /// Aplica os campos comuns de `session/new` ou `session/resume` na abertura ou no `/clear`.
    fn apply_session_caps(&mut self,result:&Value) {
        let models:Vec<acp::Choice> = result["models"]["availableModels"].as_array().into_iter().flatten()
            .filter_map(|c|Some(acp::Choice { id:c["modelId"].as_str()?.into(),name:c["name"].as_str().unwrap_or_default().into() })).collect();
        let modes:Vec<acp::Choice> = result["modes"]["availableModes"].as_array().into_iter().flatten()
            .filter_map(|c|Some(acp::Choice { id:c["id"].as_str()?.into(),name:c["name"].as_str().unwrap_or_default().into() })).collect();
        if !models.is_empty() { self.models = models; }
        if !modes.is_empty() { self.modes = modes; }
        if let Some(model) = text(&result["models"]["currentModelId"]) { self.model = Some(model); }
        if let Some(mode) = text(&result["modes"]["currentModeId"]) { self.mode = Some(mode); }
    }

    /// Reaplica modo e modelo na conversa aberta pelo `/clear` e libera o envio ao terminar.
    fn clear_next(&mut self,effects:&mut Vec<Effect>) {
        let Some((parent,wanted_permission,mode_tried,model_tried,wanted_model)) = self.clearing.as_ref().map(|c| (
            c.operation_id.clone(),c.wanted_permission,c.mode_tried,c.model_tried,c.wanted_model.clone(),
        )) else { return };
        let wanted_mode = super::antigravity_launch::acp_mode(wanted_permission);
        let needs_mode = !mode_tried
            && wanted_mode.is_some_and(|m| self.mode.as_deref() != Some(m) && (self.modes.is_empty() || self.modes.iter().any(|c| c.id == m)));
        if needs_mode && let Some(mode) = wanted_mode {
            if let Some(c) = self.clearing.as_mut() { c.mode_tried = true; }
            let params = json!({"sessionId":self.conversation,"modeId":mode});
            self.send(Some(format!("{parent}:mode")),Some(parent),Call::ClearMode,"session/set_mode",params,effects);
            return;
        }
        if wanted_permission == PermissionMode::Plan && self.mode.as_deref() != Some("plan") {
            return self.fail_clear_plan("o Antigravity não ofereceu o modo Plan na conversa nova".into(),effects);
        }
        let next_model = (!model_tried).then_some(wanted_model.clone()).flatten()
            .filter(|m| self.model.as_deref() != Some(m.as_str()) && (self.models.is_empty() || self.models.iter().any(|c| c.id == *m)));
        if let Some(model) = next_model {
            if let Some(c) = self.clearing.as_mut() { c.model_tried = true; }
            let params = json!({"sessionId":self.conversation,"modelId":model});
            self.send(Some(format!("{parent}:model")),Some(parent),Call::ClearModel(model),"session/set_model",params,effects);
            return;
        }
        let state = self.clearing.take();
        // Modo recusado ou fora da lista: a tela e o sidecar mostram o que a conversa nova tem de fato.
        let restored = super::antigravity_launch::acp_mode(wanted_permission).is_none_or(|m| self.mode.as_deref() == Some(m));
        self.permission_mode = if restored { wanted_permission } else { self.acp_permission() };
        if self.permission_mode != wanted_permission {
            self.policy("session.patch_meta",json!({"permission_mode":self.permission_mode.name()}),effects);
        }
        if !model_tried && let Some(model) = wanted_model.filter(|m| self.model.as_deref() != Some(m.as_str())) {
            self.note(format!("O Antigravity não ofereceu o modelo {model} na conversa nova; ela segue no modelo atual."),effects);
        }
        self.ready = true;
        self.clear_problem_codes();
        if state.is_some() {
            effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Accepted,
                payload:json!({"conversation_id":self.conversation,"permission_mode":self.permission_mode.name(),"model":self.model}) });
        }
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    /// Falha ao abrir a conversa nova no `/clear`: a conversa anterior permanece intacta e pronta.
    fn fail_clear_open(&mut self,detail:String,effects:&mut Vec<Effect>) {
        let state = self.clearing.take();
        self.ready = true;
        if let Some(state) = state {
            effects.push(Effect::Reply { operation_id:state.operation_id,disposition:Disposition::Rejected,payload:json!({"error":detail}) });
        }
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    /// Trava o envio quando `plan` não pôde ser confirmado na conversa nova, mantendo o sidecar no modo real.
    fn lock_clear_plan(&mut self,effects:&mut Vec<Effect>) {
        self.ready = false;
        let actual = self.acp_permission();
        self.permission_mode = actual;
        self.policy("session.patch_meta",json!({"permission_mode":actual.name()}),effects);
        self.put_problem("antigravity_clear_settings_failed",
            Some("A conversa nova abriu, mas não consegui restaurar o modo Plan. Recarregue e confira o modo antes de enviar.".into()));
    }

    /// O modo que o agy anunciou para a conversa, no nome do Hangar; sem anúncio, o padrão dele.
    fn acp_permission(&self) -> PermissionMode {
        self.mode.as_deref().and_then(super::antigravity_launch::from_acp_mode).unwrap_or(PermissionMode::Manual)
    }

    /// `session/close` sem resposta esperada por ninguém: a recusa só vai ao log.
    fn close_conversation(&mut self,id:&str,effects:&mut Vec<Effect>) {
        self.counter += 1;
        let close_id = format!("agy:{}:{}",self.generation,self.counter);
        self.closing.insert(close_id.clone());
        effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","id":close_id,"method":"session/close","params":{"sessionId":id}}),operation_id:None });
    }

    /// `/clear` sem resposta: antes da conversa nova, o processo sobe de novo na conversa gravada (o `session/new`
    /// perdido morre com ele); depois dela, o ajuste que não veio conta como recusado.
    fn clear_timed_out(&mut self,call:Call,effects:&mut Vec<Effect>) {
        let wanted_permission = self.clearing.as_ref().map_or(self.permission_mode,|c| c.wanted_permission);
        match call {
            Call::ClearMode if wanted_permission == PermissionMode::Plan =>
                self.fail_clear_plan("o Antigravity não confirmou o modo Plan após o /clear".into(),effects),
            Call::ClearMode => {
                self.note("O Antigravity não confirmou o modo de permissão após o /clear.".into(),effects);
                self.clear_next(effects);
            }
            Call::ClearModel(_) => {
                self.note("O Antigravity não confirmou o modelo após o /clear.".into(),effects);
                self.clear_next(effects);
            }
            _ => {
                if let Some(state) = self.clearing.take() {
                    effects.push(Effect::Reply { operation_id:state.operation_id,disposition:Disposition::Unknown,payload:json!({"error":"o Antigravity não respondeu ao /clear"}) });
                }
                self.counter += 1;
                tracing::warn!(session=%self.state.session,"antigravity: o /clear ficou sem resposta; o processo sobe de novo");
                effects.push(Effect::Respawn { operation_id:format!("clear_restart:{}:{}",self.generation,self.counter),reason:"restart".into(),patch:Value::Null,reply:json!({}) });
                effects.push(Effect::StateChanged);
            }
        }
    }

    /// Falha ao restaurar o modo `plan` na conversa nova: não libera o envio silenciosamente em outro modo.
    fn fail_clear_plan(&mut self,detail:String,effects:&mut Vec<Effect>) {
        let state = self.clearing.take();
        self.lock_clear_plan(effects);
        if let Some(state) = state {
            effects.push(Effect::Reply { operation_id:state.operation_id,disposition:Disposition::Rejected,payload:json!({"error":detail}) });
        }
        effects.push(Effect::StateChanged);
    }

    fn clear_opened(&mut self,result:&Value,effects:&mut Vec<Effect>) {
        let Some(new_id) = text(&result["sessionId"]) else {
            return self.fail_clear_open("o agy não devolveu a conversa nova".into(),effects);
        };
        if !hangar_antigravity::paths::valid_conversation_id(&new_id) {
            return self.fail_clear_open(format!("o agy devolveu uma conversa fora do formato: {new_id}"),effects);
        }
        let old_id = self.clearing.as_ref().map(|c| c.previous_conversation.clone()).unwrap_or_default();
        if let Some(state) = self.clearing.as_mut() { state.opened = true; }
        // Cancela pedidos de permissão/pergunta que chegaram da conversa antiga enquanto `session/new` estava em voo.
        for (id,request) in std::mem::take(&mut self.server_requests) {
            self.request_epochs.remove(&id); self.answering.remove(&id);
            effects.push(Effect::Write { frame:cancel_reply(&id,&request),operation_id:None });
        }
        if !old_id.is_empty() && old_id != new_id {
            self.closed_conversations.insert(old_id.clone());
            self.close_conversation(&old_id,effects);
        }
        self.conversation = new_id;
        self.token_usage = Value::Null;
        self.turn_failure = None;
        self.turn_output = false;
        self.resumed = false;
        self.stopping = false;
        self.clear_subagent_probe();
        self.open_tools.clear();
        self.held = false;
        self.reply_open = false;
        self.settle_at = None;
        self.clear_live(effects);
        if self.state.problema.as_deref() == Some("headless_turno_erro") {
            self.state.problema = None;
            self.state.problema_detalhe = None;
        }
        // Zera antes de ler a resposta do `session/new` para não herdar modo/modelo da conversa antiga quando omitidos.
        self.mode = None;
        self.model = None;
        self.apply_session_caps(result);
        if let Err(error) = self.bind_interactions() { tracing::warn!(session=%self.state.session,code=%error.code,"antigravity: cartões sem vínculo"); }
        self.policy("session.patch_meta",json!({"conversation_id":self.conversation}),effects);
        self.clear_next(effects);
    }

    pub fn command(&mut self,command:RuntimeCommand,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        let mut effects = Vec::new();
        let RuntimeCommand { operation_id,kind,payload } = command;
        let reply = |disposition,payload| Effect::Reply { operation_id:operation_id.clone(),disposition,payload };
        type K = OperationKind;
        if self.clearing.is_some() && matches!(kind,K::Clear | K::SetModel | K::SetPermissionMode | K::Compact) {
            return Err(error("antigravity_clear_busy","Espere o /clear terminar antes de mudar a configuração da conversa."));
        }
        match kind {
            K::Input | K::Steer => {
                let steer = kind == K::Steer;
                if !steer && !self.deliverable() { return Ok(vec![reply(Disposition::Deferred,json!({}))]); }
                if steer && !(self.alive && self.ready && self.in_progress) { return Err(error("steer_no_turn","não há turno em andamento para orientar")); }
                let prompt = payload["prompt"].as_array().cloned().filter(|p|!p.is_empty())
                    .unwrap_or_else(||vec![json!({"type":"text","text":payload["text"].as_str().unwrap_or("")})]);
                let params = json!({"sessionId":self.conversation,"prompt":prompt});
                let id = self.send(Some(operation_id.clone()),None,Call::Prompt,"session/prompt",params,&mut effects);
                if let Some(wire) = self.wires.get_mut(&operation_id) { wire.kind = WireKind::Prompt { steer }; }
                if !steer {
                    self.turn_id = Some(id); self.turn_failure = None; self.turn_output = false; self.active_prompt_op = None; self.resumed = false; self.stopping = false;
                    // Descarta prévia ou pensamento residual de uma resposta espontânea anterior antes do novo turno.
                    self.clear_live_text(&mut effects);
                }
                self.in_progress = true;
                self.clear_subagent_probe();
                self.settle_at = None;
                self.last_event = clock.monotonic_s;
                self.progress_at = clock.monotonic_s;
                effects.push(Effect::StateChanged);
            }
            K::Interrupt => {
                if !self.in_progress && !self.held { return Ok(vec![reply(Disposition::Accepted,json!({"interrupted":false}))]); }
                if !self.in_progress {
                    // Sem prompt aberto ninguém responde ao cancelamento: ele só derruba o que o agy roda por fora.
                    for (id,request) in std::mem::take(&mut self.server_requests) {
                        self.request_epochs.remove(&id); self.answering.remove(&id);
                        effects.push(Effect::Write { frame:cancel_reply(&id,&request),operation_id:None });
                    }
                    effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.conversation}}),operation_id:None });
                    self.release_hold(&mut effects);
                    effects.push(reply(Disposition::Accepted,json!({"interrupted":true})));
                    return Ok(effects);
                }
                // O ACP pede que o cliente cancele as permissões abertas junto com o turno.
                for (id,request) in self.server_requests.clone() {
                    if self.answering.insert(id.clone()) {
                        effects.push(Effect::Write { frame:cancel_reply(&id,&request),operation_id:None });
                    }
                }
                self.stopping = true;
                self.clear_subagent_probe();
                self.wires.insert(operation_id.clone(),Wire { kind:WireKind::Cancel,request_id:None,server_request:None,server_epoch:None,interaction:None,final_result:false });
                effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.conversation}}),operation_id:Some(operation_id.clone()) });
                self.cancel_due = Some(clock.monotonic_s + CANCEL_LIMIT);
            }
            K::Select => {
                let expected = self.expected(&payload)?;
                let (id,request) = self.server_requests.iter()
                    .find(|(id,request)|native_target(request_kind(request),&self.conversation,&json!(id)) == expected.target)
                    .cloned().ok_or_else(||runtime_error(InteractionError::Changed))?;
                self.check_request(&expected,&id,&request)?;
                let outcome = match payload["option"].as_u64().and_then(|n|n.checked_sub(1)).and_then(|n|answers(&request).into_iter().nth(n as usize)) {
                    Some((_,Answer::Option(id))) => json!({"outcome":"selected","optionId":id}),
                    Some((_,Answer::Cancel)) => json!({"outcome":"cancelled"}),
                    None => return Err(error("antigravity_answer_invalid","opção fora da pergunta")),
                };
                self.answering.insert(id.clone());
                self.wires.insert(operation_id.clone(),Wire { kind:WireKind::Answer,request_id:None,server_request:Some(id.clone()),
                    server_epoch:self.request_epochs.get(&id).copied(),interaction:Some(expected),final_result:false });
                effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}}),
                    operation_id:Some(operation_id.clone()) });
            }
            K::AnswerQuestions => {
                let expected = self.expected(&payload)?;
                if expected.target.kind != InteractionKind::Question {
                    return Err(error("antigravity_answer_invalid","o pedido atual não é uma pergunta"));
                }
                let (id,request) = self.server_requests.iter()
                    .find(|(id,request)|native_target(request_kind(request),&self.conversation,&json!(id)) == expected.target)
                    .cloned().ok_or_else(||runtime_error(InteractionError::Changed))?;
                if !is_question(&request) { return Err(error("antigravity_answer_invalid","o pedido atual não é uma pergunta")); }
                self.check_request(&expected,&id,&request)?;
                let result = match form::questions(&request) {
                    Some(questions) => form::accept(&questions,&payload["answers"]).map_err(|message|error("antigravity_answer_invalid",message))?,
                    None => json!({"outcome":Self::single_answer(&request,&payload)?}),
                };
                self.answering.insert(id.clone());
                self.wires.insert(operation_id.clone(),Wire { kind:WireKind::Answer,request_id:None,server_request:Some(id.clone()),
                    server_epoch:self.request_epochs.get(&id).copied(),interaction:Some(expected),final_result:false });
                effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","id":id,"result":result}),
                    operation_id:Some(operation_id.clone()) });
            }
            K::SetModel => {
                let model = model_id(payload["model"].as_str().filter(|m|!m.is_empty()),payload["effort"].as_str().filter(|e|!e.is_empty()),self.model.as_deref())
                    .ok_or_else(||error("antigravity_model_invalid","modelo ausente"))?;
                if !self.ready { return Err(error("antigravity_not_ready","a conversa ainda não abriu")); }
                if !self.models.is_empty() && !self.models.iter().any(|m|m.id == model) {
                    return Err(error("antigravity_model_invalid","esse modelo não está na lista da conta"));
                }
                let params = json!({"sessionId":self.conversation,"modelId":model});
                self.send(Some(operation_id.clone()),None,Call::SetModel(model),"session/set_model",params,&mut effects);
            }
            K::SetPermissionMode => {
                let wanted = payload["mode"].as_str().and_then(PermissionMode::antigravity)
                    .ok_or_else(||error("erro_modo_desconhecido","modo desconhecido para o Antigravity"))?;
                // O bypass é flag do processo: entrar ou sair dele sobe o `agy acp` de novo.
                if wanted == PermissionMode::BypassPermissions || self.permission_mode == PermissionMode::BypassPermissions {
                    if self.in_progress { return Err(error("erro_permissao_ocupada","espere o turno acabar para trocar o modo")); }
                    effects.push(Effect::Respawn { operation_id:operation_id.clone(),reason:"restart".into(),
                        patch:json!({"permission_mode":wanted.name()}),reply:json!({"mode":wanted.name()}) });
                    return Ok(effects);
                }
                let mode = super::antigravity_launch::acp_mode(wanted).ok_or_else(unsupported)?;
                if !self.ready { return Err(error("antigravity_not_ready","a conversa ainda não abriu")); }
                let params = json!({"sessionId":self.conversation,"modeId":mode});
                self.send(Some(operation_id.clone()),None,Call::SetMode(wanted),"session/set_mode",params,&mut effects);
            }
            K::Restart | K::Reload => effects.push(Effect::Respawn { operation_id:operation_id.clone(),reason:"restart".into(),patch:Value::Null,reply:json!({}) }),
            // A compactação do agy é o comando de barra dele, mandado como mensagem.
            K::Compact => {
                if !self.commands.iter().any(|c|c == "compact") { return Err(unsupported()); }
                return self.command(RuntimeCommand { operation_id:operation_id.clone(),kind:K::Input,payload:json!({"text":"/compact"}) },clock);
            }
            K::Clear => {
                if !self.alive { return Err(error("antigravity_not_ready","o Antigravity sem terminal não está disponível")); }
                if !self.deliverable() || self.held {
                    return Err(error("antigravity_clear_busy","Espere o Antigravity terminar e responda às perguntas antes de limpar a conversa."));
                }
                // A troca de modo ou modelo ainda sem resposta seria copiada para a conversa nova antes de valer.
                if self.rpc.values().any(|rpc| !rpc.timed_out && matches!(rpc.call,Call::SetMode(_) | Call::SetModel(_))) {
                    return Err(error("antigravity_clear_busy","Espere a troca de modo ou de modelo terminar antes de limpar a conversa."));
                }
                let wanted_model = self.wanted_model.clone().or_else(|| self.model.clone());
                self.clearing = Some(ClearState {
                    operation_id:operation_id.clone(),
                    previous_conversation:self.conversation.clone(),
                    wanted_permission:self.permission_mode,
                    wanted_model,
                    opened:false,
                    mode_tried:false,
                    model_tried:false,
                });
                self.ready = false;
                self.send(Some(format!("{operation_id}:clear")),Some(operation_id),Call::ClearOpen,"session/new",json!({"cwd":self.cwd,"mcpServers":[]}),&mut effects);
                effects.push(Effect::StateChanged);
            }
            K::ListModels => effects.push(reply(Disposition::Accepted,json!({"models":self.models.iter().map(|m|json!({"id":m.id,"name":m.name})).collect::<Vec<_>>(),
                "current":self.model}))),
            K::ReadSettings => effects.push(reply(Disposition::Accepted,json!({"model":self.model,"mode":self.mode,"permission_mode":self.permission_mode.name()}))),
            _ => return Err(unsupported()),
        }
        Ok(effects)
    }

    pub fn apply(&mut self,input:EngineInput,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        let mut effects = Vec::new();
        match input {
            EngineInput::Line(line) => {
                if line["type"] == "cano_saiu" {
                    // A ferramenta que segue depois do fim do prompt (`held`) é trabalho em curso, como a tela mostra.
                    super::actor::report_crash("headless_caiu",&self.state.session,&line,self.in_progress || self.held);
                    self.alive = false; self.in_progress = false; self.ready = false; self.initialized = false; self.turn_id = None;
                    if let Some(state) = self.clearing.take() {
                        effects.push(Effect::Reply { operation_id:state.operation_id,disposition:Disposition::Unknown,payload:json!({"error":"o Antigravity encerrou durante o /clear"}) });
                    }
                    self.open_tools.clear(); self.clear_subagent_probe(); self.active_prompt_op = None; self.held = false; self.reply_open = false; self.settle_at = None;
                    self.clear_live(&mut effects);
                    self.state.problema = Some("headless_caiu".into());
                    effects.push(Effect::StateChanged);
                } else if line.get("method").is_some() {
                    self.agent_line(&line,&mut effects);
                } else if line.get("id").is_some() {
                    self.reply(&line,&mut effects);
                }
            }
            EngineInput::WriteAck { operation_id,outcome } => self.write_ack(&operation_id,outcome,&mut effects),
            EngineInput::PolicyResult { request_id,payload } => {
                if let Some(kind) = self.policies.remove(&request_id) {
                    if kind == "session.patch_meta" && payload["updated"] != true {
                        let code = payload["error"]["code"].as_str().unwrap_or("stale").to_owned();
                        tracing::warn!(session=%self.state.session,code=%code,"antigravity: o arquivo da sessão não aceitou a gravação");
                        effects.push(Effect::Diag { event:DiagEvent::AntigravitySidecarPatch,code });
                    } else if kind == "agy_subagents_active" && self.subagent_probe.as_ref() == Some(&request_id) {
                        let started = self.subagent_probe_started.take();
                        let due = self.subagent_probe_due.take();
                        self.subagent_probe = None;
                        if !self.in_progress || self.cancel_due.is_some() || self.stopping { return Ok(effects); }
                        let Some(limit) = self.silence_limit() else { return Ok(effects); };
                        let now = self.clock.monotonic_s;
                        if now < self.progress_at + limit { return Ok(effects); }
                        if due.is_some_and(|due| now >= due) {
                            self.cancel_for_inactivity(limit,&mut effects);
                            return Ok(effects);
                        }
                        if payload["active"] == true {
                            let age_s = payload.get("age_s").and_then(Value::as_f64).unwrap_or(0.0);
                            let reference = started.unwrap_or(now);
                            if age_s.is_finite() && age_s >= 0.0 && age_s < INACTIVITY_LIMIT {
                                // Adia o cancelamento contando a partir da última escrita medida no despacho da sonda.
                                let activity_at = (reference - age_s).min(reference);
                                if now < activity_at + limit {
                                    self.progress_at = activity_at.max(self.progress_at);
                                    return Ok(effects);
                                }
                            }
                        }
                        self.cancel_for_inactivity(limit,&mut effects);
                    }
                }
            }
            EngineInput::Tick => self.tick(&mut effects),
        }
        Ok(effects)
    }

    fn cancel_for_inactivity(&mut self,limit:f64,effects:&mut Vec<Effect>) {
        let now = self.clock.monotonic_s;
        self.clear_subagent_probe();
        self.progress_at = now;
        self.stopping = true;
        // O agy segura o prompt enquanto acha que tem subagente ou tarefa viva; o cancelamento fecha o turno
        // sem matar o processo, e o prazo do cancelamento sobe o processo de novo se nem isso responder.
        tracing::warn!(session=%self.state.session,code="agy_prompt_inactive","antigravity: turno aberto sem saída do agy; cancelado");
        let minutes = (limit / 60.0).round() as u64;
        self.note(format!("O Antigravity ficou {minutes} min sem mandar nada com o turno aberto; o Hangar cancelou o turno. Mande uma mensagem para continuar."),effects);
        effects.push(Effect::Write { frame:json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.conversation}}),operation_id:None });
        self.cancel_due = Some(now + CANCEL_LIMIT);
    }

    fn tick(&mut self,effects:&mut Vec<Effect>) {
        let now = self.clock.monotonic_s;
        if let Some(text) = self.preview.tick(now) { self.publish("preview",text,effects); }
        if let Some(text) = self.thinking.tick(now) { self.publish("thinking",text,effects); }
        let expired:Vec<String> = self.rpc.iter().filter(|(_,rpc)|!rpc.timed_out && rpc.deadline.is_some_and(|d|now >= d)).map(|(id,_)|id.clone()).collect();
        for id in expired {
            let Some(rpc) = self.rpc.get_mut(&id) else { continue };
            rpc.timed_out = true;
            let (op,parent,call) = (rpc.operation_id.clone(),rpc.parent.clone(),rpc.call.clone());
            if parent.is_some() && parent == self.booting {
                self.boot_failed("antigravity_conversa_nao_abriu","o agy não respondeu a abertura da conversa".into(),effects);
            } else if parent.is_some() && parent.as_deref() == self.clear_parent() {
                // A resposta tardia não volta a mexer no `/clear`, que já seguiu sem ela.
                self.rpc.remove(&id);
                if let Some(op) = &op { self.finalize(op,true); }
                self.clear_timed_out(call,effects);
            } else if let Some(op) = op {
                effects.push(Effect::Reply { operation_id:op,disposition:Disposition::Unknown,payload:json!({"error":"o Antigravity não respondeu"}) });
            }
        }
        if self.in_progress && self.cancel_due.is_some_and(|due|now >= due) {
            self.cancel_due = None;
            self.counter += 1;
            tracing::warn!(session=%self.state.session,"antigravity: o turno não parou depois do cancelamento; o processo sobe de novo");
            effects.push(Effect::Respawn { operation_id:format!("cancel_restart:{}:{}",self.generation,self.counter),reason:"restart".into(),patch:Value::Null,reply:json!({}) });
        }
        if self.in_progress && self.cancel_due.is_none() && let Some(limit) = self.silence_limit() {
            if self.subagent_probe.is_some() && self.subagent_probe_due.is_some_and(|due|now >= due) {
                self.cancel_for_inactivity(limit,effects);
                return;
            }
            if self.subagent_probe.is_none() && now >= self.progress_at + limit {
                if let Some(brain_dir) = self.brain_dir.clone().filter(|_|hangar_antigravity::paths::valid_conversation_id(&self.conversation)) {
                    // Enquanto subagentes trabalham o ACP do pai fica mudo: verifica atividade deles antes de cancelar.
                    let request_id = self.policy("agy_subagents_active",json!({
                        "brain_dir":brain_dir,
                        "conversation_id":self.conversation,
                        "window_s":INACTIVITY_LIMIT,
                    }),effects);
                    self.subagent_probe = Some(request_id);
                    self.subagent_probe_started = Some(now);
                    self.subagent_probe_due = Some(now + RPC_LIMIT);
                } else {
                    self.cancel_for_inactivity(limit,effects);
                }
                return;
            }
        }
        if !self.held || self.in_progress { return; }
        if self.settle_at.is_some_and(|at|now >= at) {
            self.settle_at = None;
            if self.holding() { return; }
            if self.pending_reply() { self.reply_open = true; self.progress_at = now; return; }
            return self.release_hold(effects);
        }
        if self.reply_open && now >= self.progress_at + REPLY_QUIET_LIMIT {
            self.reply_open = false;
            if !self.holding() { return self.release_hold(effects); }
            self.clear_live_text(effects);
        }
        // O agy às vezes perde o aviso de fim de um comando: sem saída por muito tempo, o turno solta.
        if self.open_tools.values().any(|outlives|*outlives) && now >= self.progress_at + COMMAND_HOLD_LIMIT {
            self.open_tools.retain(|_,outlives|!*outlives);
            if !self.holding() { self.release_hold(effects); }
        }
    }

    /// Notificação ou pedido do agente, lido pelo decodificador do crate.
    fn agent_line(&mut self,line:&Value,effects:&mut Vec<Effect>) {
        self.last_event = self.clock.monotonic_s;
        if let Some(sid) = line["params"]["sessionId"].as_str() && self.closed_conversations.contains(sid) {
            // Pedido atrasado com `id` precisa de resposta para sair da fila `pending` do cano.
            if let Some(id) = line.get("id").filter(|id| !id.is_null()) {
                let frame = if is_agent_request(line) {
                    cancel_reply(id,line)
                } else {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"session closed"}})
                };
                effects.push(Effect::Write { frame,operation_id:None });
            }
            return;
        }
        let now = self.clock.monotonic_s;
        let raw = line.to_string();
        for out in self.decoder.feed(&raw) {
            if let acp::Out::Event(event) = &out && (matches!(event,acp::Event::TextDelta(_) | acp::Event::ThoughtDelta(_) | acp::Event::TurnFailed(_)
                | acp::Event::ToolStarted { .. } | acp::Event::ToolUpdated { .. }) || event.is_request()) {
                self.progress_at = now;
                self.clear_subagent_probe();
                self.settle_at = None;
                if self.in_progress && (matches!(event,acp::Event::TextDelta(_) | acp::Event::ThoughtDelta(_) | acp::Event::ToolStarted { .. }) || event.is_request()) {
                    self.turn_output = true;
                    if let Some(operation_id) = self.active_prompt_op.take() {
                        effects.push(Effect::InputConsumed { operation_id });
                    }
                }
                // Fim atrasado de uma ferramenta que já saiu (Parar, turno encerrado) não é o agy acordando.
                let late = matches!(event,acp::Event::ToolUpdated { id,.. } if !self.open_tools.contains_key(id));
                // Saída sem prompt aberto: o agy acordou sozinho (tarefa de fundo, recado de subagente).
                if !late && !self.in_progress && self.booting.is_none() && self.ready {
                    if !self.held { self.held = true; effects.push(Effect::StateChanged); }
                    if !event.is_request() && !matches!(event,acp::Event::ToolUpdated { .. }) { self.reply_open = true; }
                }
            }
            match out {
                // Pedido que não sabemos atender (ex.: `fs/read_text_file`) recebe erro: pendurado, prende o turno.
                acp::Out::Write(text) => if let Ok(frame) = serde_json::from_str::<Value>(&text) { effects.push(Effect::Write { frame,operation_id:None }); },
                acp::Out::Event(event) => match event {
                    acp::Event::PermissionAsked { rpc_id,.. } | acp::Event::QuestionsAsked { rpc_id } => {
                        let Ok(id) = serde_json::from_value::<RequestId>(rpc_id) else { continue };
                        if self.server_requests.iter().any(|(known,_)|*known == id) { continue; }
                        self.counter += 1;
                        self.request_epochs.insert(id.clone(),self.counter);
                        self.server_requests.push((id,line.clone()));
                        effects.push(Effect::StateChanged);
                    }
                    acp::Event::TextDelta(piece) => {
                        // O agy seguiu depois da falha: o turno não terminou nela.
                        if !piece.trim().is_empty() {
                            self.turn_failure = None;
                            // O agy não grava o pensamento no transcript: ele termina quando a resposta começa.
                            if let Some(text) = self.thinking.finish() { self.publish_end("thinking",text,effects); }
                        }
                        if let Some(text) = self.preview.append(&piece,now) { self.publish("preview",text,effects); }
                    }
                    acp::Event::TurnFailed(detail) => self.turn_failure = Some((detail,self.clock.epoch_s)),
                    acp::Event::ThoughtDelta(piece) => {
                        // Um novo pensamento encerra qualquer bloco de texto anterior dentro do mesmo turno.
                        if !piece.trim().is_empty() && let Some(text) = self.preview.finish() { self.publish_end("preview",text,effects); }
                        if let Some(text) = self.thinking.append(&piece,now) { self.publish("thinking",text,effects); }
                    }
                    acp::Event::ToolStarted { id,title,name,input,kind } => {
                        self.turn_failure = None;
                        self.open_tools.insert(id,outlives_prompt(kind.as_deref(),title.as_deref(),input.as_ref()));
                        // Texto depois de uma ferramenta é outra mensagem; o definitivo vem do transcript.
                        self.finish_live_text(effects);
                        // Sem nome, só o título, que pode trazer o argumento: a linha da lista fica sem a ferramenta.
                        self.current_tool = None;
                        let (tool_name,input) = match name {
                            Some(name) => {
                                let (tool_name,input) = hangar_transcript::agy_live_tool(&name,input.as_ref().unwrap_or(&Value::Null));
                                self.current_tool = Some(hangar_transcript::current_tool::current_tool(&tool_name,&Value::Object(input.clone())));
                                (tool_name,input)
                            }
                            None => (title.unwrap_or_else(||"tool".into()),serde_json::Map::new()),
                        };
                        self.publish("tool",live_tool(&tool_name,input),effects);
                        self.tool = Some(tool_name);
                    }
                    acp::Event::ToolUpdated { id,status,.. } => if matches!(status.as_deref(),Some("completed" | "failed")) {
                        self.open_tools.remove(&id);
                        self.current_tool = None;
                        if self.tool.take().is_some() { self.publish("tool",String::new(),effects); }
                        self.arm_settle(now);
                    },
                    acp::Event::ModeChanged(mode) => {
                        if self.clearing.is_some() { continue; }
                        // O agy sai do plano sozinho: a pílula e o sidecar seguem o modo dele (o bypass é flag e fica).
                        if let Some(wanted) = super::antigravity_launch::from_acp_mode(&mode)
                            && wanted != self.permission_mode && self.permission_mode != PermissionMode::BypassPermissions {
                            self.permission_mode = wanted;
                            self.policy("session.patch_meta",json!({"permission_mode":wanted.name()}),effects);
                        }
                        self.mode = Some(mode);
                        effects.push(Effect::StateChanged);
                    }
                    acp::Event::ModelChanged(model) => {
                        if self.clearing.is_some() { continue; }
                        self.model = Some(model);
                        effects.push(Effect::StateChanged);
                    }
                    acp::Event::Commands(commands) => self.commands = commands,
                    acp::Event::ContextUsage { used,size } => {
                        self.token_usage = json!({"used":used,"size":size});
                        // Toda resposta do agy termina num `usage_update`, também a que começou sem prompt:
                        // fecha o bloco em voo para a próxima resposta no mesmo turno não concatenar com esta.
                        self.finish_live_text(effects);
                        if !self.in_progress && self.reply_open { self.reply_open = false; self.arm_settle(now); }
                        effects.push(Effect::StateChanged);
                    }
                    _ => {}
                },
            }
        }
        // Turno segurado sem nada que o segure e sem prazo: ninguém o soltaria.
        if self.held && !self.in_progress && self.settle_at.is_none() { self.arm_settle(now); }
    }

    fn reply(&mut self,line:&Value,effects:&mut Vec<Effect>) {
        self.last_event = self.clock.monotonic_s;
        let key = match &line["id"] { Value::String(id) => id.clone(), other => other.to_string() };
        if self.closing.remove(&key) {
            if let Some(failure) = line.get("error").filter(|e|!e.is_null()) {
                let code = failure["code"].to_string();
                tracing::warn!(session=%self.state.session,code=%code,"antigravity: o agy recusou fechar a conversa anterior");
            }
            return;
        }
        let Some(rpc) = self.rpc.remove(&key) else {
            // Prompt de antes da religação (o motor não o conhece mais): limpa a prévia dele e fecha o turno se não houver outro aberto.
            if self.in_progress && line["result"].get("stopReason").is_some() {
                effects.push(Effect::RecheckInputs);
                self.turn_ended(line,effects);
            }
            return;
        };
        if let Some(op) = &rpc.operation_id && let Some(wire) = self.wires.get_mut(op) && wire.kind == WireKind::Rpc { wire.final_result = true; }
        let failure = line.get("error").filter(|e|!e.is_null()).map(|e|e["message"].as_str().unwrap_or("o Antigravity recusou").to_owned());
        let result = &line["result"];
        let booting = rpc.parent.is_some() && rpc.parent == self.booting;
        let clearing = rpc.parent.is_some() && rpc.parent.as_deref() == self.clear_parent();
        match rpc.call {
            Call::Prompt => {
                effects.push(Effect::RecheckInputs);
                self.turn_ended(line,effects);
            }
            _ if rpc.timed_out && !booting && !clearing => {}
            Call::Initialize | Call::Authenticate | Call::Open { .. } if !booting => {}
            Call::ClearOpen | Call::ClearMode | Call::ClearModel(_) if !clearing => {}
            Call::Initialize => match failure {
                Some(detail) => self.boot_failed("antigravity_conversa_nao_abriu",detail,effects),
                None => {
                    let parent = self.booting.clone();
                    self.send(parent.as_ref().map(|p|format!("{p}:authenticate")),parent,Call::Authenticate,"authenticate",json!({"methodId":acp::AUTH_PERSONAL}),effects);
                }
            },
            // Login recusado vira aviso de login; o Hangar nunca troca de conta sozinho.
            Call::Authenticate => match failure {
                Some(detail) => { self.state.login = true; self.boot_failed("antigravity_sem_login",detail,effects); }
                None => {
                    self.state.login = false;
                    self.tier = result["_meta"]["antigravity"]["tier"]["name"].as_str().map(str::to_owned);
                    let parent = self.booting.clone();
                    let op = parent.as_ref().map(|p|format!("{p}:open"));
                    if self.conversation.is_empty() {
                        self.send(op,parent,Call::Open { resumed:false },"session/new",json!({"cwd":self.cwd,"mcpServers":[]}),effects);
                    } else {
                        let params = json!({"sessionId":self.conversation,"cwd":self.cwd,"mcpServers":[]});
                        self.send(op,parent,Call::Open { resumed:true },"session/resume",params,effects);
                    }
                }
            },
            Call::Open { resumed } => match failure.or_else(||(!resumed && text(&result["sessionId"]).is_none()).then(||"o agy não devolveu a conversa".to_owned())) {
                Some(detail) => self.boot_failed("antigravity_conversa_nao_abriu",detail,effects),
                None => self.opened(result,effects),
            },
            Call::BootMode => {
                match failure {
                    Some(detail) => self.note(format!("O Antigravity não aceitou o modo de permissão pedido: {detail}"),effects),
                    None => self.mode = super::antigravity_launch::acp_mode(self.permission_mode).map(str::to_owned),
                }
                self.boot_next(effects);
            }
            Call::BootModel(model) => {
                match failure {
                    Some(detail) => self.note(format!("O Antigravity não aceitou o modelo pedido: {detail}"),effects),
                    None => self.model = Some(model),
                }
                self.boot_next(effects);
            }
            Call::ClearOpen => match failure {
                Some(detail) => self.fail_clear_open(detail,effects),
                None => self.clear_opened(result,effects),
            },
            Call::ClearMode => {
                let wanted_permission = self.clearing.as_ref().map_or(self.permission_mode,|c| c.wanted_permission);
                match failure {
                    Some(detail) if wanted_permission == PermissionMode::Plan => { self.fail_clear_plan(detail,effects); return; }
                    Some(detail) => self.note(format!("O Antigravity não aceitou o modo de permissão pedido: {detail}"),effects),
                    None => self.mode = super::antigravity_launch::acp_mode(wanted_permission).map(str::to_owned),
                }
                self.clear_next(effects);
            }
            Call::ClearModel(model) => {
                match failure {
                    Some(detail) => self.note(format!("O Antigravity não aceitou o modelo pedido: {detail}"),effects),
                    None => self.model = Some(model),
                }
                self.clear_next(effects);
            }
            Call::SetModel(model) => {
                let Some(op) = rpc.operation_id else { return };
                match failure {
                    Some(detail) => effects.push(Effect::Reply { operation_id:op,disposition:Disposition::Rejected,payload:json!({"error":detail}) }),
                    None => {
                        self.model = Some(model.clone()); self.wanted_model = Some(model.clone());
                        self.policy("session.patch_meta",json!({"model":model}),effects);
                        effects.push(Effect::Reply { operation_id:op,disposition:Disposition::Accepted,payload:json!({"model":model}) });
                        effects.push(Effect::StateChanged);
                    }
                }
            }
            Call::SetMode(mode) => {
                let Some(op) = rpc.operation_id else { return };
                match failure {
                    Some(detail) => effects.push(Effect::Reply { operation_id:op,disposition:Disposition::Rejected,payload:json!({"error":detail}) }),
                    None => {
                        self.permission_mode = mode;
                        self.mode = super::antigravity_launch::acp_mode(mode).map(str::to_owned);
                        self.policy("session.patch_meta",json!({"permission_mode":mode.name()}),effects);
                        effects.push(Effect::Reply { operation_id:op,disposition:Disposition::Accepted,payload:json!({"mode":mode.name()}) });
                        effects.push(Effect::StateChanged);
                    }
                }
            }
        }
    }

    fn opened(&mut self,result:&Value,effects:&mut Vec<Effect>) {
        if let Some(id) = text(&result["sessionId"]) {
            if !hangar_antigravity::paths::valid_conversation_id(&id) {
                return self.boot_failed("antigravity_conversa_nao_abriu",format!("o agy devolveu uma conversa fora do formato: {id}"),effects);
            }
            self.conversation = id;
        }
        self.apply_session_caps(result);
        if let Err(error) = self.bind_interactions() { tracing::warn!(session=%self.state.session,code=%error.code,"antigravity: cartões sem vínculo"); }
        self.policy("session.patch_meta",json!({"conversation_id":self.conversation}),effects);
        self.boot_next(effects);
    }

    fn turn_ended(&mut self,line:&Value,effects:&mut Vec<Effect>) {
        // A resposta deste prompt acabou mesmo quando um `Steer` ou comando de fundo mantém o turno aberto.
        self.clear_live_text(effects);
        if self.prompt_open() { return; }
        self.in_progress = false; self.turn_id = None; self.cancel_due = None; self.clear_subagent_probe();
        let stopped = std::mem::take(&mut self.stopping) || line["result"]["stopReason"] == "cancelled";
        // Comando que continua depois do prompt segura o turno até avisar que acabou; o cancelamento o derruba junto.
        if stopped { self.open_tools.clear(); } else { self.open_tools.retain(|_,outlives|*outlives); }
        self.reply_open = false; self.settle_at = None;
        self.held = !self.open_tools.is_empty();
        if self.held { self.progress_at = self.clock.monotonic_s; }
        if !self.held { self.clear_live(effects); }
        // O agy encerra as permissões do turno junto com ele.
        for (id,_) in std::mem::take(&mut self.server_requests) { self.request_epochs.remove(&id); self.answering.remove(&id); }
        let failure = line.get("error").filter(|e|!e.is_null()).map(|e|(e["message"].as_str().unwrap_or("o turno falhou").to_owned(),self.clock.epoch_s));
        let failure = failure.or_else(||self.turn_failure.take());
        if let Some(operation_id) = self.active_prompt_op.take() && failure.is_none() && !stopped {
            effects.push(Effect::InputConsumed { operation_id });
        }
        // 404 depois que o modelo já respondeu é falha passageira do Google: o agy segue com um "continue", uma vez por pedido.
        if failure.as_ref().is_some_and(|(detail,_)|not_found(detail)) && self.turn_output && !self.resumed && !self.held && !stopped {
            self.resumed = true; self.turn_output = false;
            self.note("O Antigravity teve uma falha passageira (404) no meio da resposta; o Hangar pediu para ele continuar.".into(),effects);
            let params = json!({"sessionId":self.conversation,"prompt":[{"type":"text","text":"continue"}]});
            let id = self.send(None,None,Call::Prompt,"session/prompt",params,effects);
            self.turn_id = Some(id); self.in_progress = true; self.progress_at = self.clock.monotonic_s;
            effects.push(Effect::StateChanged);
            return;
        }
        if let Some((detail,failed_at)) = failure {
            if acp::is_quota_limit_error(&detail) {
                let resets_at = acp::quota_limit_reset_secs(&detail).map(|secs| failed_at + secs);
                effects.push(Effect::UsageLimit {
                    limit: UsageLimit { window: "antigravity".into(), resets_at },
                });
            }
            self.put_problem("headless_turno_erro",Some(detail.chars().take(300).collect()));
        } else {
            if self.state.problema.as_deref() == Some("headless_turno_erro") { self.state.problema = None; self.state.problema_detalhe = None; }
            match line["result"]["stopReason"].as_str() {
                // O agy só usa `refusal` para a cota esgotada.
                Some("refusal") => {
                    self.put_problem("headless_turno_erro",Some("Cota do Antigravity esgotada".into()));
                    effects.push(Effect::UsageLimit {
                        limit: UsageLimit { window: "antigravity".into(), resets_at: None },
                    });
                }
                Some("max_tokens") => self.note("O turno parou no limite de tokens da resposta.".into(),effects),
                Some("max_turn_requests") => self.note("O turno parou no limite de passos do Antigravity.".into(),effects),
                _ => {}
            }
        }
        self.agy_quota(effects);
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    fn finalize(&mut self,operation_id:&str,done:bool) { if let Some(wire) = self.wires.get_mut(operation_id) { wire.final_result = done; } }

    fn write_ack(&mut self,operation_id:&str,outcome:WriteOutcome,effects:&mut Vec<Effect>) {
        let Some(wire) = self.wires.get(operation_id).filter(|wire|!wire.final_result) else { return };
        let (kind,request_id,server,epoch) = (wire.kind,wire.request_id.clone(),wire.server_request.clone(),wire.server_epoch);
        let reply = |disposition,payload| Effect::Reply { operation_id:operation_id.into(),disposition,payload };
        match kind {
            WireKind::Rpc => {
                if outcome != WriteOutcome::NotWritten { return; }
                self.finalize(operation_id,true);
                let rpc = request_id.and_then(|id|self.rpc.remove(&id));
                if let Some(ref rpc) = rpc && rpc.parent.is_some() && rpc.parent == self.booting {
                    self.boot_failed("antigravity_conversa_nao_abriu","o pedido de abertura não foi escrito".into(),effects);
                } else if let Some(rpc) = rpc && rpc.parent.is_some() && rpc.parent.as_deref() == self.clear_parent() {
                    let wanted_permission = self.clearing.as_ref().map_or(self.permission_mode,|c| c.wanted_permission);
                    match rpc.call {
                        Call::ClearOpen => self.fail_clear_open("o pedido de /clear não foi escrito".into(),effects),
                        Call::ClearMode if wanted_permission == PermissionMode::Plan =>
                            self.fail_clear_plan("o modo Plan não pôde ser escrito após o /clear".into(),effects),
                        Call::ClearMode => {
                            self.note("O Antigravity não recebeu o modo de permissão após o /clear.".into(),effects);
                            self.clear_next(effects);
                        }
                        Call::ClearModel(_) => {
                            self.note("O Antigravity não recebeu o modelo após o /clear.".into(),effects);
                            self.clear_next(effects);
                        }
                        _ => effects.push(reply(Disposition::Rejected,json!({"write_outcome":outcome}))),
                    }
                } else {
                    effects.push(reply(Disposition::Rejected,json!({"write_outcome":outcome})));
                }
            }
            WireKind::Prompt { steer } => {
                self.finalize(operation_id,outcome != WriteOutcome::Unknown);
                match outcome {
                    WriteOutcome::Written => {
                        if steer || self.turn_output {
                            effects.push(Effect::InputConsumed { operation_id: operation_id.into() });
                        } else {
                            self.active_prompt_op = Some(operation_id.into());
                        }
                        effects.push(reply(Disposition::Accepted,json!({"write_outcome":outcome})));
                    }
                    WriteOutcome::NotWritten => {
                        if let Some(id) = request_id { self.rpc.remove(&id); }
                        if self.active_prompt_op.as_deref() == Some(operation_id) { self.active_prompt_op = None; }
                        if !self.prompt_open() { self.in_progress = false; self.turn_id = None; }
                        effects.push(reply(if steer { Disposition::Rejected } else { Disposition::Deferred },json!({"write_outcome":outcome})));
                        effects.push(Effect::StateChanged);
                    }
                    WriteOutcome::Unknown => effects.push(reply(Disposition::Unknown,json!({"write_outcome":outcome}))),
                }
            }
            WireKind::Cancel => {
                self.finalize(operation_id,true);
                if outcome == WriteOutcome::NotWritten { self.cancel_due = None; }
                let disposition = match outcome { WriteOutcome::Written => Disposition::Accepted, WriteOutcome::NotWritten => Disposition::Rejected, WriteOutcome::Unknown => Disposition::Unknown };
                effects.push(reply(disposition,json!({"interrupted":outcome == WriteOutcome::Written})));
            }
            WireKind::Answer => {
                self.finalize(operation_id,outcome != WriteOutcome::Unknown);
                let Some(id) = server else { return };
                let same = self.request_epochs.get(&id).copied() == epoch;
                let disposition = match outcome {
                    WriteOutcome::Written => {
                        if same { self.server_requests.retain(|(key,_)|key != &id); self.answering.remove(&id); self.request_epochs.remove(&id); }
                        // Pergunta feita sem prompt aberto: o agy segue a resposta dele depois dela.
                        if self.held && !self.in_progress { self.reply_open = true; self.progress_at = self.clock.monotonic_s; }
                        Disposition::Accepted
                    }
                    WriteOutcome::NotWritten => { if same { self.answering.remove(&id); } Disposition::Rejected }
                    WriteOutcome::Unknown => Disposition::Unknown,
                };
                effects.push(reply(disposition,json!({"write_outcome":outcome})));
                effects.push(Effect::StateChanged);
            }
        }
    }

    /// Retrato do cano na abertura do ator: pedidos abertos, turno, prévia e a conversa que o processo abriu.
    pub fn hydrate(&mut self,snapshot:CanoSnapshot) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        self.alive = snapshot.saiu.is_none();
        let opened = snapshot.init.as_deref().and_then(|raw|serde_json::from_str::<Value>(raw).ok());
        match opened.as_ref().and_then(|init|text(&init["result"]["sessionId"])) {
            Some(id) if self.conversation.is_empty() && hangar_antigravity::paths::valid_conversation_id(&id) => self.conversation = id,
            // Queda durante `session/new` do `/clear`: fecha a conversa órfã que ficou no cano e segue na gravada.
            Some(id) if !self.conversation.is_empty() && id != self.conversation && hangar_antigravity::paths::valid_conversation_id(&id)
                && self.closed_conversations.insert(id.clone()) => self.close_conversation(&id,&mut effects),
            _ => {}
        }
        if opened.is_none() { self.initialized = false; self.ready = false; }
        else if self.initialized && self.state.problema.as_deref() != Some("antigravity_clear_settings_failed") { self.ready = true; }
        for raw in &snapshot.pendentes {
            let line:Value = serde_json::from_str(raw).map_err(|_|error("antigravity_snapshot","pedido do retrato inválido"))?;
            if is_agent_request(&line) { self.agent_line(&line,&mut effects); }
        }
        self.in_progress = snapshot.aberto;
        self.progress_at = self.clock.monotonic_s;
        if !snapshot.aberto { self.rpc.retain(|_,rpc|rpc.call != Call::Prompt); self.turn_id = None; }
        else if self.turn_id.is_none() { self.turn_id = Some(format!("agy:{}:retomado",self.generation)); }
        let prefix = &snapshot.inflight["acp"];
        if snapshot.aberto && prefix["complete"] == true {
            let now = self.clock.monotonic_s;
            if let Some(text) = self.preview.append(prefix["text"].as_str().unwrap_or(""),now) { self.publish("preview",text,&mut effects); }
            if let Some(text) = self.thinking.append(prefix["thinking"].as_str().unwrap_or(""),now) { self.publish("thinking",text,&mut effects); }
        }
        if let Err(error) = self.bind_interactions() { tracing::warn!(session=%self.state.session,code=%error.code,"antigravity: cartões sem vínculo"); }
        effects.push(Effect::StateChanged);
        Ok(effects)
    }

    /// Socket novo ao MESMO cano: a sessão ACP vive entre o cano e o agy e continua aberta.
    pub fn reattach(&mut self,snapshot:CanoSnapshot) -> Result<Vec<Effect>,RuntimeError> {
        // Pendente ilegível não pode virar "já respondido": o cartão sumiria com o agente esperando.
        let presented:Vec<Value> = snapshot.pendentes.iter().map(|raw|serde_json::from_str(raw)).collect::<Result<_,_>>()
            .map_err(|_|error("cano_snapshot_invalid","pedido pendente ilegível no cano"))?;
        let resolved:Vec<RequestId> = self.server_requests.iter().filter(|(_,request)|!presented.contains(request)).map(|(id,_)|id.clone()).collect();
        for id in &resolved { self.request_epochs.remove(id); }
        self.server_requests.retain(|(id,_)|!resolved.contains(id));
        self.answering.clear();
        let mut effects = Vec::new();
        self.clear_live(&mut effects);
        effects.extend(self.hydrate(snapshot)?);
        // A pergunta que segurava o turno foi resolvida enquanto o socket estava fora: sem prazo, ninguém o soltaria.
        if self.held && !self.in_progress && self.settle_at.is_none() { self.arm_settle(self.clock.monotonic_s); }
        if !self.in_progress { effects.push(Effect::WakeQueue); }
        Ok(effects)
    }

    /// Só o socket com o cano caiu: o que não saiu volta não escrito, o que saiu fica incerto.
    pub fn transport_lost(&mut self,handed:&BTreeSet<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        // Encerra o `/clear` antes dos `write_ack` para não enfileirar `clear_next` num socket já morto.
        if let Some(state) = self.clearing.take() {
            let mut clear_open_handed = false;
            let clear_rpcs:Vec<String> = self.rpc.iter()
                .filter(|(_,rpc)| rpc.parent.as_deref() == Some(state.operation_id.as_str()))
                .map(|(id,_)| id.clone()).collect();
            for id in clear_rpcs {
                if let Some(rpc) = self.rpc.remove(&id) && let Some(op) = rpc.operation_id {
                    if rpc.call == Call::ClearOpen && handed.contains(&op) { clear_open_handed = true; }
                    self.finalize(&op,true);
                }
            }
            if state.opened && state.wanted_permission == PermissionMode::Plan && self.mode.as_deref() != Some("plan") {
                self.lock_clear_plan(&mut effects);
            }
            let (disposition,msg) = if !state.opened && !clear_open_handed {
                (Disposition::Rejected,"a conexão com o cano caiu antes de enviar o /clear")
            } else {
                (Disposition::Unknown,"a conexão com o cano caiu durante o /clear")
            };
            effects.push(Effect::Reply { operation_id:state.operation_id,disposition,payload:json!({"error":msg}) });
        }
        let pending:Vec<(String,bool)> = self.wires.iter().filter(|(_,wire)|!wire.final_result).map(|(id,_)|(id.clone(),handed.contains(id))).collect();
        for (operation_id,sent) in pending {
            let outcome = if sent { WriteOutcome::Unknown } else { WriteOutcome::NotWritten };
            self.write_ack(&operation_id,outcome,&mut effects);
        }
        if let Some(parent) = self.booting.take() {
            self.rpc.retain(|_,rpc|rpc.parent.as_ref() != Some(&parent));
            effects.push(Effect::Reply { operation_id:parent,disposition:Disposition::Unknown,payload:json!({"error":"a conexão com o cano caiu na abertura"}) });
        }
        self.ready = false;
        effects.push(Effect::StateChanged);
        effects
    }

    /// Pedido restaurado do diário: a resposta tardia de um prompt ainda fecha o turno certo.
    pub fn restore_rpc(&mut self,operation_id:String,frame:&Value) {
        let (Some(id),Some("session/prompt")) = (frame["id"].as_str(),frame["method"].as_str()) else { return };
        if !id.starts_with(&format!("agy:{}:",self.generation)) || self.rpc.contains_key(id) { return; }
        self.rpc.insert(id.into(),Rpc { operation_id:Some(operation_id.clone()),parent:None,call:Call::Prompt,deadline:None,timed_out:true });
        self.wires.insert(operation_id,Wire { kind:WireKind::Prompt { steer:false },request_id:Some(id.into()),server_request:None,server_epoch:None,interaction:None,final_result:true });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPENED:&str = "9abf1fce-b58c-43c2-98be-8071a4843f8d";

    fn at(t:f64) -> ClockSample { ClockSample { monotonic_s:t,epoch_s:t } }

    fn engine(meta:Value) -> Engine {
        let mut base = json!({"name":"ag","cwd":"/tmp/agy-prova","brain_dir":"/h/.gemini/antigravity-cli/brain"});
        for (k,v) in meta.as_object().unwrap() { base[k] = v.clone(); }
        let mut engine = Engine::new_checked(base,1,at(0.0)).unwrap();
        engine.set_interactions("k1".into(),Arc::new(InteractionStore::default())).unwrap();
        engine
    }

    fn fixture(name:&str) -> Vec<Value> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../hangar-antigravity/tests/fixtures").join(name);
        std::fs::read_to_string(path).unwrap().lines().filter(|l|!l.trim().is_empty()).map(|l|serde_json::from_str(l).unwrap()).collect()
    }

    fn frames(effects:&[Effect]) -> Vec<Value> {
        effects.iter().filter_map(|e|match e { Effect::Write { frame,.. } => Some(frame.clone()), _ => None }).collect()
    }

    fn replies(effects:&[Effect]) -> Vec<(String,Disposition)> {
        effects.iter().filter_map(|e|match e { Effect::Reply { operation_id,disposition,.. } => Some((operation_id.clone(),*disposition)), _ => None }).collect()
    }

    /// O pedido mais antigo ainda sem resposta (os ids são `agy:<geração>:<n>`).
    fn oldest(engine:&Engine) -> Option<String> {
        engine.rpc.keys().min_by_key(|id|id.rsplit(':').next().and_then(|n|n.parse::<u64>().ok())).cloned()
    }

    /// Repete a linha do agente: resposta gravada vai ao pedido mais antigo aberto (o agy responde em ordem).
    fn feed(engine:&mut Engine,mut line:Value,t:f64) -> Vec<Effect> {
        if line.get("method").is_none() && line.get("id").is_some() { line["id"] = json!(oldest(engine).expect("resposta sem pedido aberto")); }
        engine.apply(EngineInput::Line(line),at(t)).unwrap()
    }

    fn command(engine:&mut Engine,id:&str,kind:OperationKind,payload:Value) -> Result<Vec<Effect>,RuntimeError> {
        engine.command(RuntimeCommand { operation_id:id.into(),kind,payload },at(1.0))
    }

    fn written(engine:&mut Engine,id:&str) -> Vec<Effect> { engine.apply(EngineInput::WriteAck { operation_id:id.into(),outcome:WriteOutcome::Written },at(1.0)).unwrap() }

    fn opened(meta:Value) -> Engine {
        let mut engine = engine(meta);
        engine.bootstrap("boot".into()).unwrap();
        for line in fixture("acp-permission.jsonl").into_iter().take(3) { feed(&mut engine,line,0.5); }
        engine
    }

    #[test]
    fn the_bootstrap_opens_a_new_conversation_and_answers_the_boot_operation() {
        let mut engine = engine(json!({}));
        let start = engine.bootstrap("boot".into()).unwrap();
        assert_eq!(frames(&start)[0]["method"],"initialize");
        assert_eq!(frames(&start)[0]["params"]["clientCapabilities"]["fs"]["readTextFile"],false);
        let mut methods = Vec::new();
        let mut last = Vec::new();
        for line in fixture("acp-permission.jsonl").into_iter().take(3) {
            last = feed(&mut engine,line,0.5);
            methods.extend(frames(&last).iter().map(|f|f["method"].as_str().unwrap_or("").to_owned()));
        }
        assert_eq!(methods,["authenticate","session/new"]);
        assert_eq!(replies(&last),[("boot".to_owned(),Disposition::Accepted)]);
        assert!(last.iter().any(|e|matches!(e,Effect::Policy { kind,payload,.. } if kind == "session.patch_meta" && payload["conversation_id"] == OPENED)));
        assert!(last.contains(&Effect::WakeQueue));
        let view = engine.control_view();
        assert_eq!((view["ready"].as_bool(),view["conversation_id"].as_str()),(Some(true),Some(OPENED)));
        assert_eq!(view["rollout_path"],std::path::Path::new("/h/.gemini/antigravity-cli/brain").join(OPENED).join(".system_generated").join("logs").join("transcript_full.jsonl").to_string_lossy().as_ref());
        assert!(engine.deliverable());
    }

    #[test]
    fn a_known_conversation_is_resumed_and_the_chosen_mode_and_model_follow() {
        let id = "904fd70e-847b-49ed-9999-a13d7a4d9a98";
        let mut engine = engine(json!({"conversation_id":id,"permission_mode":"acceptEdits","model":"gemini-4-neon-high"}));
        engine.bootstrap("boot".into()).unwrap();
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}),0.1);
        let open = frames(&feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{}}),0.2))[0].clone();
        assert_eq!((open["method"].as_str(),open["params"]["sessionId"].as_str()),(Some("session/resume"),Some(id)));
        let mode = frames(&feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"sessionId":id}}),0.3))[0].clone();
        assert_eq!((mode["method"].as_str(),mode["params"]["modeId"].as_str()),(Some("session/set_mode"),Some("accept-edits")));
        let model = frames(&feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{}}),0.4))[0].clone();
        assert_eq!((model["method"].as_str(),model["params"]["modelId"].as_str()),(Some("session/set_model"),Some("gemini-4-neon-high")));
        let done = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{}}),0.5);
        assert_eq!(replies(&done),[("boot".to_owned(),Disposition::Accepted)]);
        assert_eq!(engine.control_view()["current_model"],"gemini-4-neon-high");
    }

    #[test]
    fn a_refused_login_is_a_login_problem_and_nothing_else_is_sent() {
        let mut engine = engine(json!({}));
        engine.bootstrap("boot".into()).unwrap();
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{}}),0.1);
        let out = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"error":{"code":-32000,"message":"Authentication required"}}),0.2);
        assert!(frames(&out).is_empty());
        assert_eq!(replies(&out),[("boot".to_owned(),Disposition::Rejected)]);
        let state = engine.view();
        assert_eq!((state["problema"].as_str(),state["login"].as_bool()),(Some("antigravity_sem_login"),Some(true)));
        assert!(!engine.deliverable());
    }

    #[test]
    fn a_turn_with_a_permission_answered_on_the_card_ends_on_the_prompt_answer() {
        let mut engine = opened(json!({}));
        let sent = command(&mut engine,"in1",OperationKind::Input,json!({"text":"apague o arquivo"})).unwrap();
        let prompt = &frames(&sent)[0];
        assert_eq!((prompt["method"].as_str(),prompt["params"]["sessionId"].as_str()),(Some("session/prompt"),Some(OPENED)));
        assert_eq!(prompt["params"]["prompt"][0]["text"],"apague o arquivo");
        assert_eq!(replies(&written(&mut engine,"in1")),[("in1".to_owned(),Disposition::Accepted)],"a mensagem se resolve pela escrita");
        assert_eq!(engine.view()["state"],"working");
        assert!(!engine.deliverable());
        let rest:Vec<Value> = fixture("acp-permission.jsonl").into_iter().skip(3).collect();
        let (before,after) = rest.split_at(rest.iter().position(|l|l["method"] == "session/request_permission").unwrap() + 1);
        for line in before { feed(&mut engine,line.clone(),2.0); }
        let card = engine.view();
        assert_eq!(card["state"],"awaiting_input");
        assert_eq!(card["options"],json!(["Permitir uma vez","Negar","Cancelar"]));
        assert!(card["question"].as_str().unwrap().contains("rm -f /tmp/agy-prova/nao-existe.txt"));
        let interaction = card["interaction_id"].as_str().expect("cartão sem identidade").to_owned();
        assert_eq!(command(&mut engine,"s0",OperationKind::Select,json!({"option":2})).unwrap_err().code,"erro_interacao_sem_identidade");
        let answer = command(&mut engine,"s1",OperationKind::Select,json!({"option":2,"interaction_id":interaction})).unwrap();
        let frame = &frames(&answer)[0];
        assert_eq!((frame["id"].as_str(),frame["result"]["outcome"]["optionId"].as_str()),(Some("1"),Some("deny")),"o id volta em texto");
        assert_eq!(replies(&written(&mut engine,"s1")),[("s1".to_owned(),Disposition::Accepted)]);
        assert_eq!(engine.view()["state"],"working");
        let mut last = Vec::new();
        for line in after { last = feed(&mut engine,line.clone(),3.0); }
        assert_eq!(engine.view()["state"],"idle");
        assert!(last.contains(&Effect::WakeQueue));
        assert!(engine.deliverable());
    }

    /// O cliente lê a ferramenta ao vivo como `{"nome","input"}`: rótulo solto derrubava a conversa no app nativo.
    #[test]
    fn a_live_tool_is_published_with_the_transcript_name_and_input() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"oi"})).unwrap();
        written(&mut engine,"in1");
        let call = |update:Value| json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":update}});
        let tools = |effects:Vec<Effect>| effects.into_iter().filter_map(|e| match e {
            Effect::Publish { channel,data } if channel == "tool" => Some(serde_json::from_str::<Value>(data["text"].as_str().unwrap()).unwrap()),
            _ => None,
        }).collect::<Vec<_>>();
        let named = feed(&mut engine,call(json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute",
            "title":"rm -f /tmp/x","rawInput":{"CommandLine":"rm -f /tmp/x","WaitMsBeforeAsync":5000}})),2.0);
        let named = tools(named);
        assert_eq!((named[0]["nome"].as_str(),named[0]["input"]["command"].as_str()),(Some("Bash"),Some("rm -f /tmp/x")));
        let titled = tools(feed(&mut engine,call(json!({"sessionUpdate":"tool_call","toolCallId":"c2","title":"Pesquisando"})),3.0));
        assert_eq!(titled[0],json!({"nome":"Pesquisando","input":{}}));
    }

    #[test]
    fn current_tool_follows_the_open_tool_call() {
        use hangar_api::session::{CurrentTool,ToolFamily};
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"oi"})).unwrap();
        written(&mut engine,"in1");
        let call = |update:Value| json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":update}});
        feed(&mut engine,call(json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute",
            "title":"rm -f /tmp/x","rawInput":{"CommandLine":"rm -f /tmp/x","WaitMsBeforeAsync":5000}})),2.0);
        assert_eq!(engine.current_tool(),Some(CurrentTool { family:ToolFamily::Run,name:"Bash".into(),target:Some("rm".into()) }));
        feed(&mut engine,call(json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"completed"})),3.0);
        assert_eq!(engine.current_tool(),None);
        feed(&mut engine,call(json!({"sessionUpdate":"tool_call","toolCallId":"c2","title":"cat segredo.txt"})),4.0);
        assert_eq!(engine.current_tool(),None,"só o título, que pode trazer o argumento");
    }

    /// Turno real com subagente e tarefa de fundo: cada medição de contexto do ACP chega ao estado, com a janela.
    #[test]
    fn the_acp_context_usage_reaches_the_view_as_it_arrives() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"oi"})).unwrap();
        written(&mut engine,"in1");
        let mut changed = 0;
        for line in fixture("acp-subagent.jsonl").into_iter().filter(|l|l["params"]["update"]["sessionUpdate"] == "usage_update") {
            changed += feed(&mut engine,line,2.0).iter().filter(|e|matches!(e,Effect::StateChanged)).count();
        }
        assert!(changed > 0, "a medição avisa o ator");
        assert_eq!((engine.control_view()["token_usage"]["used"].as_u64(),engine.control_view()["token_usage"]["size"].as_u64()),(Some(36232),Some(1048576)));
    }

    #[test]
    fn a_text_turn_streams_the_preview_and_clears_it_at_the_end() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"oi"})).unwrap();
        written(&mut engine,"in1");
        let mut seen = Vec::new();
        for line in fixture("acp-text.jsonl").into_iter().filter(|l|l["method"] == "session/update") {
            seen.extend(previews(&feed(&mut engine,line,2.0)));
        }
        seen.extend(previews(&engine.apply(EngineInput::Tick,at(9.0)).unwrap()));
        assert!(seen.iter().any(|text|!text.trim().is_empty()),"a prévia saiu: {seen:?}");
        assert_eq!(seen.last().map(String::as_str),Some(""),"o usage_update fecha o bloco da prévia: {seen:?}");
        let end = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),10.0);
        assert!(end.iter().any(|e|matches!(e,Effect::Policy { kind,.. } if kind == "agy_quota")),"o fim do turno relê a cota");

        // Turno encerrado sem `usage_update` também limpa a prévia no fim.
        command(&mut engine,"in2",OperationKind::Input,json!({"text":"oi"})).unwrap();
        written(&mut engine,"in2");
        assert_eq!(previews(&feed(&mut engine,chunk("parcial"),11.0)),vec!["parcial"]);
        let end2 = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"cancelled"}}),12.0);
        assert_eq!(previews(&end2),vec![""],"a prévia some no fim sem usage_update");
    }

    #[test]
    fn a_model_failure_ends_the_turn_with_the_error_on_screen_until_a_turn_goes_well() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let quota = "\n⚠ agent executor error: generating and executing: transport error (ResourceExhausted, HTTP 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h5m1s.: RESOURCE_EXHAUSTED (code 429): Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h5m1s.\n";
        let chunk = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":quota}}}});
        let during = feed(&mut engine,chunk.clone(),2.0);
        assert!(!during.iter().any(|e|matches!(e,Effect::Publish { channel,data } if channel == "preview" && data["text"].as_str().is_some_and(|t|t.contains("executor")))));
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        let view = engine.view();
        assert_eq!((view["state"].as_str(),view["problema"].as_str()),(Some("idle"),Some("headless_turno_erro")));
        assert_eq!(view["problema_detalhe"],"Cota do Antigravity esgotada; volta em 3h5m1s");
        command(&mut engine,"in2",OperationKind::Input,json!({"text":"b"})).unwrap();
        written(&mut engine,"in2");
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),4.0);
        assert!(engine.view()["problema"].is_null());
        command(&mut engine,"in3",OperationKind::Input,json!({"text":"c"})).unwrap();
        written(&mut engine,"in3");
        feed(&mut engine,chunk,5.0);
        feed(&mut engine,json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"voltei"}}}}),5.5);
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),6.0);
        assert!(engine.view()["problema"].is_null(),"seguiu depois da falha: sem aviso");
    }

    #[test]
    fn a_message_during_a_turn_waits_and_a_steer_goes_as_a_second_prompt() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        assert_eq!(replies(&command(&mut engine,"in2",OperationKind::Input,json!({"text":"b"})).unwrap()),[("in2".to_owned(),Disposition::Deferred)]);
        let steer = command(&mut engine,"st1",OperationKind::Steer,json!({"text":"mais curto"})).unwrap();
        assert_eq!(frames(&steer)[0]["method"],"session/prompt");
        // A primeira resposta (o turno cortado pela orientação) não fecha o turno: a do prompt novo fecha.
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"cancelled"}}),2.0);
        assert_eq!(engine.view()["state"],"working");
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        assert_eq!(engine.view()["state"],"idle");
    }

    #[test]
    fn a_prompt_that_was_not_written_goes_back_to_the_queue() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        let out = engine.apply(EngineInput::WriteAck { operation_id:"in1".into(),outcome:WriteOutcome::NotWritten },at(1.0)).unwrap();
        assert_eq!(replies(&out),[("in1".to_owned(),Disposition::Deferred)]);
        assert!(engine.deliverable());
    }

    #[test]
    fn interrupt_cancels_and_a_turn_that_does_not_stop_restarts_the_process() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let cancel = command(&mut engine,"int1",OperationKind::Interrupt,json!({})).unwrap();
        let frame = &frames(&cancel)[0];
        assert_eq!((frame["method"].as_str(),frame.get("id")),(Some("session/cancel"),None),"cancelamento é notificação");
        assert_eq!(replies(&written(&mut engine,"int1")),[("int1".to_owned(),Disposition::Accepted)]);
        assert!(engine.apply(EngineInput::Tick,at(5.0)).unwrap().iter().all(|e|!matches!(e,Effect::Respawn { .. })));
        let late = engine.apply(EngineInput::Tick,at(1.0 + CANCEL_LIMIT)).unwrap();
        assert!(late.iter().any(|e|matches!(e,Effect::Respawn { reason,.. } if reason == "restart")));
    }

    fn update(update:Value) -> Value { json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":update}}) }

    fn restarted(effects:&[Effect]) -> bool { effects.iter().any(|e|matches!(e,Effect::Respawn { reason,.. } if reason == "restart")) }

    fn cancelled(effects:&[Effect]) -> bool { frames(effects).iter().any(|f|f["method"] == "session/cancel") }

    fn subagent_probe_id(effects:&[Effect]) -> Option<RequestId> {
        effects.iter().find_map(|e| match e {
            Effect::Policy { kind,request_id,.. } if kind == "agy_subagents_active" => Some(request_id.clone()),
            _ => None,
        })
    }

    /// Tique no prazo de silêncio respondendo à sonda de subagentes com `payload`.
    fn tick_with_subagents(engine:&mut Engine,t:f64,payload:Value) -> Vec<Effect> {
        let mut out = engine.apply(EngineInput::Tick,at(t)).unwrap();
        if let Some(request_id) = subagent_probe_id(&out) {
            out.extend(engine.apply(EngineInput::PolicyResult { request_id,payload },at(t)).unwrap());
        }
        out
    }

    #[test]
    fn a_prompt_silent_for_the_limit_with_nothing_open_is_cancelled_with_a_note() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"pronto"}})),10.0);
        // Metadado não é progresso do turno.
        feed(&mut engine,update(json!({"sessionUpdate":"usage_update","used":10,"size":100})),10.0 + INACTIVITY_LIMIT - 5.0);
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(10.0 + INACTIVITY_LIMIT - 1.0)).unwrap()));
        let late = tick_with_subagents(&mut engine,10.0 + INACTIVITY_LIMIT,json!({"active":false}));
        assert!(cancelled(&late) && !restarted(&late),"cancelar fecha o turno sem matar o processo");
        assert!(late.iter().any(|e|matches!(e,Effect::Policy { kind,payload,.. } if kind == "local_output" && payload["text"].as_str().is_some_and(|t|t.contains("15 min")))));
        // O agy não respondeu ao cancelamento: aí sim o processo sobe de novo.
        assert!(restarted(&engine.apply(EngineInput::Tick,at(10.0 + INACTIVITY_LIMIT + CANCEL_LIMIT)).unwrap()));
    }

    #[test]
    fn active_subagent_postpones_inactivity_cancel_until_subagent_also_goes_silent() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let first_limit = 1.0 + INACTIVITY_LIMIT;
        let probe = engine.apply(EngineInput::Tick,at(first_limit)).unwrap();
        assert!(!cancelled(&probe),"não cancela antes da resposta da sonda");
        let request_id = subagent_probe_id(&probe).expect("deve emitir sonda assíncrona de subagentes");
        assert!(engine.next_deadline().is_some_and(|d|d > first_limit),"não deixa prazo vencido enquanto a sonda corre");

        // Subagente ativo com escrita recente: adia o cancelamento sem mandar session/cancel.
        let deferred = engine.apply(EngineInput::PolicyResult { request_id,payload:json!({"active":true,"age_s":120.0}) },at(first_limit)).unwrap();
        assert!(!cancelled(&deferred),"atividade recente de subagente adia o cancelamento");
        let next_limit = first_limit - 120.0 + INACTIVITY_LIMIT;
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(next_limit - 1.0)).unwrap()));

        // Quando o subagente também passa do limite sem escrever, a rede de segurança volta a disparar session/cancel.
        let late = tick_with_subagents(&mut engine,next_limit,json!({"active":false}));
        assert!(cancelled(&late),"subagente parado além do limite volta a cancelar");
    }

    #[test]
    fn subagent_probe_timeout_falls_back_to_cancel_and_live_output_cancels_probe() {
        // Sonda que não responde dentro do prazo volta para a rede de segurança.
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let t0 = 1.0 + INACTIVITY_LIMIT;
        let probe = engine.apply(EngineInput::Tick,at(t0)).unwrap();
        assert!(subagent_probe_id(&probe).is_some());
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(t0 + RPC_LIMIT - 1.0)).unwrap()));
        assert!(cancelled(&engine.apply(EngineInput::Tick,at(t0 + RPC_LIMIT)).unwrap()));

        // Saída real do ACP enquanto a sonda está em voo descarta a resposta tardia dela.
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let probe = engine.apply(EngineInput::Tick,at(t0)).unwrap();
        let req_id = subagent_probe_id(&probe).unwrap();
        feed(&mut engine,update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"voltei"}})),t0 + 1.0);
        let stale = engine.apply(EngineInput::PolicyResult { request_id:req_id,payload:json!({"active":false}) },at(t0 + 2.0)).unwrap();
        assert!(!cancelled(&stale),"resposta tardia da sonda não pode cancelar turno que voltou a responder");

        // Resposta da sonda que chega depois de `subagent_probe_due` (sem Tick intermediário) cai no fallback de cancelamento.
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let probe = engine.apply(EngineInput::Tick,at(t0)).unwrap();
        let req_id = subagent_probe_id(&probe).unwrap();
        let expired_reply = engine.apply(EngineInput::PolicyResult { request_id:req_id,payload:json!({"active":true,"age_s":120.0}) },at(t0 + RPC_LIMIT + 1.0)).unwrap();
        assert!(cancelled(&expired_reply),"resposta após o prazo da sonda deve disparar o mesmo fallback do Tick");

        // Resposta dentro do prazo com latência preserva a referência temporal do despacho (não soma o atraso da sonda).
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let probe = engine.apply(EngineInput::Tick,at(t0)).unwrap();
        let req_id = subagent_probe_id(&probe).unwrap();
        let delayed = engine.apply(EngineInput::PolicyResult { request_id:req_id,payload:json!({"active":true,"age_s":120.0}) },at(t0 + 20.0)).unwrap();
        assert!(!cancelled(&delayed));
        let expected_next = t0 - 120.0 + INACTIVITY_LIMIT;
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(expected_next - 1.0)).unwrap()));
        assert!(cancelled(&tick_with_subagents(&mut engine,expected_next,json!({"active":false}))),"próximo prazo conta do despacho, não da chegada da resposta");
    }

    #[test]
    fn an_open_tool_or_permission_holds_the_silence_clock() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call","toolCallId":"c1","status":"in_progress","title":"cargo build"})),10.0);
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(10.0 + COMMAND_HOLD_LIMIT - 1.0)).unwrap()));
        let done = 10.0 + COMMAND_HOLD_LIMIT - 1.0;
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"completed"})),done);
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(done + INACTIVITY_LIMIT - 1.0)).unwrap()));
        assert!(cancelled(&tick_with_subagents(&mut engine,done + INACTIVITY_LIMIT,json!({"active":false}))));
    }

    #[test]
    fn a_turn_adopted_open_from_the_cano_also_ends_after_the_limit() {
        let mut engine = engine(json!({"conversation_id":OPENED,"initialized":true,"ready":true}));
        let init = json!({"jsonrpc":"2.0","id":"agy:0:3","result":{"sessionId":OPENED}}).to_string();
        engine.hydrate(CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:Some(init),aberto:true,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) }).unwrap();
        assert!(engine.next_deadline().is_some_and(|d|d <= INACTIVITY_LIMIT));
        assert!(cancelled(&tick_with_subagents(&mut engine,INACTIVITY_LIMIT,json!({"active":false}))));
    }

    fn permission(tool_call:Value,options:Value) -> Value {
        json!({"jsonrpc":"2.0","id":"7","method":"session/request_permission","params":{"sessionId":OPENED,"toolCall":tool_call,"options":options}})
    }

    fn select(engine:&mut Engine,id:&str,option:u64) -> Vec<Effect> {
        let interaction = engine.view()["interaction_id"].as_str().expect("cartão sem identidade").to_owned();
        command(engine,id,OperationKind::Select,json!({"option":option,"interaction_id":interaction})).unwrap()
    }

    #[test]
    fn a_native_question_is_a_choice_not_a_permission() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,permission(json!({"toolCallId":"interaction_1","title":"Qual banco usar?"}),
            json!([{"optionId":"pg","name":"Postgres","kind":"allow_once"},{"optionId":"sq","name":"SQLite","kind":"allow_once"}])),2.0);
        let card = engine.view();
        assert_eq!(card["question"],"Qual banco usar?");
        assert_eq!(card["options"],json!(["Postgres","SQLite"]));
        assert_eq!(card["codex_question"]["provider"], "antigravity");
        assert_eq!(card["codex_question"]["interaction_id"], card["interaction_id"]);
        assert_eq!(card["codex_question"]["questions"][0]["question"], "Qual banco usar?");
        let answer = select(&mut engine,"s1",2);
        assert_eq!(frames(&answer)[0]["result"]["outcome"],json!({"outcome":"selected","optionId":"sq"}));
    }

    #[test]
    fn a_native_question_can_be_answered_via_answer_questions() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,permission(json!({"toolCallId":"interaction_2","title":"Qual tema?"}),
            json!([{"optionId":"dark","name":"Escuro","kind":"allow_once"},{"optionId":"light","name":"Claro","kind":"allow_once"}])),2.0);
        let card = engine.view();
        let interaction = card["codex_question"]["interaction_id"].as_str().expect("interaction_id no formulário").to_owned();
        let reply = command(&mut engine, "a1", OperationKind::AnswerQuestions, json!({
            "interaction_id": interaction,
            "answers": [{"kind": "option", "indices": [1], "multi": false, "labels": ["Claro"]}]
        })).unwrap();
        assert_eq!(frames(&reply)[0]["result"]["outcome"], json!({"outcome": "selected", "optionId": "light"}));
    }

    /// O `ask_question` do agy pelo formulário do ACP (`elicitation/create`), capturado de verdade.
    fn asked_form() -> (Engine,Value) {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let request = fixture("acp-elicitation.jsonl").remove(0);
        feed(&mut engine,request.clone(),2.0);
        (engine,request)
    }

    #[test]
    fn the_bootstrap_declares_the_question_form() {
        let mut engine = engine(json!({}));
        let start = engine.bootstrap("boot".into()).unwrap();
        assert_eq!(frames(&start)[0]["params"]["clientCapabilities"]["elicitation"],json!({"form":{}}));
    }

    #[test]
    fn every_question_of_the_form_reaches_the_card() {
        let (engine,_) = asked_form();
        let card = engine.view();
        assert_eq!(card["state"],"awaiting_input");
        let form = &card["codex_question"];
        assert_eq!(form["provider"],"antigravity");
        assert_eq!(form["form"],true,"o cliente libera o texto livre na múltipla escolha");
        assert_eq!(form["interaction_id"],card["interaction_id"]);
        assert!(card["interaction_id"].as_str().is_some_and(|id|!id.is_empty()));
        let questions:Vec<(String,String,bool,bool,Vec<String>)> = form["questions"].as_array().unwrap().iter().map(|q|(
            q["id"].as_str().unwrap().to_owned(),q["question"].as_str().unwrap().to_owned(),q["multiSelect"] == true,q["isOther"] == true,
            q["options"].as_array().unwrap().iter().map(|o|o["label"].as_str().unwrap().to_owned()).collect())).collect();
        assert_eq!(questions,vec![
            ("q1".into(),"Cor?".into(),false,true,vec!["Azul".into(),"Verde".into()]),
            ("q2".into(),"Frutas?".into(),true,true,vec!["Maçã".into(),"Uva".into(),"Pera".into()]),
        ]);
        assert!(card["options"].is_null(),"várias perguntas não viram a lista simples de opções");
    }

    #[test]
    fn the_form_answer_goes_back_per_question() {
        let (mut engine,request) = asked_form();
        let interaction = engine.view()["interaction_id"].as_str().unwrap().to_owned();
        let reply = command(&mut engine,"a1",OperationKind::AnswerQuestions,json!({"interaction_id":interaction,"answers":[
            {"question_id":"q1","kind":"text","value":"Roxo","type_index":2,"labels":["Roxo"]},
            {"question_id":"q2","kind":"option","indices":[0,2],"multi":true,"labels":["Maçã","Pera"]},
        ]})).unwrap();
        let frame = &frames(&reply)[0];
        assert_eq!(frame["id"],request["id"]);
        assert_eq!(frame["result"],json!({"action":"accept","content":{"q1_other":"Roxo","q2":["1","3"]}}));
        written(&mut engine,"a1");
        assert!(engine.view()["codex_question"].is_null(),"o cartão sai depois da resposta gravada");
    }

    #[test]
    fn a_form_answer_without_question_ids_goes_by_position() {
        // O `child_answer` responde por ordem, e a rota `/answer` grava `question_id` nulo em cada item.
        let (mut engine,request) = asked_form();
        let interaction = engine.view()["interaction_id"].as_str().unwrap().to_owned();
        let reply = command(&mut engine,"a1",OperationKind::AnswerQuestions,json!({"interaction_id":interaction,"answers":[
            {"question_id":null,"kind":"option","indices":[1],"multi":false,"labels":["Verde"]},
            {"question_id":null,"kind":"option","indices":[0],"multi":true,"labels":["Maçã"]},
        ]})).unwrap();
        let frame = &frames(&reply)[0];
        assert_eq!(frame["id"],request["id"]);
        assert_eq!(frame["result"],json!({"action":"accept","content":{"q1":"2","q2":["1"]}}));
    }

    #[test]
    fn a_form_answer_missing_a_question_is_refused() {
        let (mut engine,_) = asked_form();
        let interaction = engine.view()["interaction_id"].as_str().unwrap().to_owned();
        let refused = command(&mut engine,"a1",OperationKind::AnswerQuestions,json!({"interaction_id":interaction,"answers":[
            {"question_id":"q1","kind":"option","indices":[1],"multi":false,"labels":["Verde"]},
        ]}));
        assert!(refused.is_err());
    }

    #[test]
    fn stopping_the_turn_cancels_the_form_in_its_own_format() {
        let (mut engine,request) = asked_form();
        let out = command(&mut engine,"stop",OperationKind::Interrupt,json!({})).unwrap();
        assert!(frames(&out).iter().any(|f|f["id"] == request["id"] && f["result"] == json!({"action":"cancel"})),"{:?}",frames(&out));
    }

    #[test]
    fn the_permission_card_names_each_kind_keeps_the_warning_on_its_option_and_can_be_cancelled() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let warning = json!({"agy.security.warning":{"title":"Atenção","message":"vale para todo comando curl"}});
        feed(&mut engine,permission(json!({"toolCallId":"call_1","title":"curl x"}),json!([
            {"optionId":"once","name":"Allow","kind":"allow_once"},
            {"optionId":"always","name":"Always allow","kind":"allow_always","_meta":warning},
            {"optionId":"no","name":"Deny","kind":"reject_once"}])),2.0);
        let card = engine.view();
        assert_eq!(card["options"],json!(["Permitir uma vez","Permitir nesta conversa (vale para todo comando curl)","Negar","Cancelar"]));
        assert!(!card["question"].as_str().unwrap().contains("curl x\n"),"o aviso vai na opção, não na pergunta");
        let answer = select(&mut engine,"s1",4);
        assert_eq!(frames(&answer)[0]["result"]["outcome"],json!({"outcome":"cancelled"}));
    }

    #[test]
    fn a_refusal_stop_is_the_quota_running_out() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"refusal"}}),2.0);
        let view = engine.view();
        assert_eq!((view["state"].as_str(),view["problema"].as_str()),(Some("idle"),Some("headless_turno_erro")));
        assert_eq!(view["problema_detalhe"],"Cota do Antigravity esgotada");
    }

    fn chunk(text:&str) -> Value { update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})) }
    fn usage() -> Value { update(json!({"sessionUpdate":"usage_update","used":1,"size":10})) }
    fn command_call(id:&str,input:Value) -> Value { update(json!({"sessionUpdate":"tool_call","toolCallId":id,"status":"in_progress","kind":"execute","title":"cargo build","rawInput":input})) }
    fn tool_done(id:&str) -> Value { update(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"status":"completed"})) }
    fn state(engine:&Engine) -> String { engine.view()["state"].as_str().unwrap_or("").to_owned() }

    /// Prompt respondido com um comando de fundo ainda rodando (o agy 1.5.11 fazia assim).
    fn held_by_a_command(engine:&mut Engine) {
        command(engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(engine,"in1");
        feed(engine,command_call("c1",json!({"CommandLine":"cargo build","WaitMsBeforeAsync":10000})),2.0);
        feed(engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
    }

    #[test]
    fn a_command_that_outlives_the_prompt_keeps_the_session_working_until_the_wake_reply_ends() {
        let mut engine = opened(json!({}));
        held_by_a_command(&mut engine);
        assert_eq!(state(&engine),"working");
        feed(&mut engine,tool_done("c1"),60.0);
        feed(&mut engine,chunk("terminou"),62.0);
        feed(&mut engine,usage(),65.0);
        assert_eq!(state(&engine),"working");
        engine.apply(EngineInput::Tick,at(65.0 + SETTLE_DEBOUNCE - 0.5)).unwrap();
        assert_eq!(state(&engine),"working");
        let settled = engine.apply(EngineInput::Tick,at(65.0 + SETTLE_DEBOUNCE)).unwrap();
        assert_eq!(state(&engine),"idle");
        assert!(settled.contains(&Effect::WakeQueue));
    }

    #[test]
    fn a_daemon_command_does_not_hold_the_turn() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,command_call("d1",json!({"CommandLine":"npm run dev","IsDaemon":true})),2.0);
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn the_agent_waking_with_no_prompt_open_shows_working_until_its_reply_ends() {
        let mut engine = opened(json!({}));
        feed(&mut engine,chunk("a tarefa de fundo acabou"),5.0);
        assert_eq!(state(&engine),"working");
        feed(&mut engine,usage(),6.0);
        assert!(engine.apply(EngineInput::Tick,at(6.0 + SETTLE_DEBOUNCE)).unwrap().contains(&Effect::WakeQueue));
        assert_eq!(state(&engine),"idle");
        // Resposta sem o `usage_update` do fim fecha depois do silêncio.
        feed(&mut engine,chunk("de novo"),100.0);
        engine.apply(EngineInput::Tick,at(100.0 + REPLY_QUIET_LIMIT - 1.0)).unwrap();
        assert_eq!(state(&engine),"working");
        engine.apply(EngineInput::Tick,at(100.0 + REPLY_QUIET_LIMIT)).unwrap();
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn stop_after_the_prompt_ended_cancels_the_background_work() {
        let mut engine = opened(json!({}));
        held_by_a_command(&mut engine);
        let out = command(&mut engine,"int1",OperationKind::Interrupt,json!({})).unwrap();
        assert!(cancelled(&out));
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn a_held_command_silent_for_the_hold_limit_releases_the_turn() {
        let mut engine = opened(json!({}));
        held_by_a_command(&mut engine);
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"in_progress","rawOutput":{"output":"compilando"}})),600.0);
        engine.apply(EngineInput::Tick,at(600.0 + COMMAND_HOLD_LIMIT - 1.0)).unwrap();
        assert_eq!(state(&engine),"working");
        engine.apply(EngineInput::Tick,at(600.0 + COMMAND_HOLD_LIMIT)).unwrap();
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn a_reply_on_its_way_on_disk_keeps_the_turn_through_the_gap() {
        let brain = tempfile::tempdir().unwrap();
        let logs = brain.path().join(OPENED).join(".system_generated").join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let mut engine = opened(json!({"brain_dir":brain.path().to_string_lossy()}));
        held_by_a_command(&mut engine);
        feed(&mut engine,tool_done("c1"),60.0);
        std::fs::write(logs.join("transcript.jsonl"),json!({"type":"SYSTEM_MESSAGE","content":"[Message] sender=x/task-1 priority=MESSAGE_PRIORITY_HIGH content=fim"}).to_string()).unwrap();
        engine.apply(EngineInput::Tick,at(60.0 + SETTLE_DEBOUNCE)).unwrap();
        assert_eq!(state(&engine),"working","o modelo ainda vai responder ao fim da tarefa");
        engine.apply(EngineInput::Tick,at(60.0 + SETTLE_DEBOUNCE + REPLY_QUIET_LIMIT)).unwrap();
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn a_late_update_of_an_ordinary_tool_after_the_prompt_does_not_leave_the_session_working() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call_update","toolCallId":"r1","status":"in_progress"})),4.0);
        assert_eq!(state(&engine),"idle","atualização de ferramenta que o turno já não tem não segura a sessão");
    }

    fn failure_text(text:&str) -> Value { chunk(&format!("\n⚠ agent executor error: {text}\n")) }

    #[test]
    fn a_saved_conversation_the_model_refuses_says_so() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,failure_text("Error 400, Message: messages.3.content.0: Invalid `signature` in `thinking` block, Status: INVALID_ARGUMENT"),2.0);
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        assert!(engine.view()["problema_detalhe"].as_str().is_some_and(|t|t.contains("conversa nova")));
    }

    #[test]
    fn a_404_after_the_model_answered_asks_it_to_continue_once() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,chunk("começando"),2.0);
        feed(&mut engine,failure_text("NOT_FOUND (code 404): Requested entity was not found."),3.0);
        let out = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),4.0);
        let resumed = frames(&out).into_iter().find(|f|f["method"] == "session/prompt").expect("pede para continuar");
        assert_eq!(resumed["params"]["prompt"][0]["text"],"continue");
        assert_eq!((state(&engine).as_str(),engine.view()["problema"].is_null()),("working",true));
        // A segunda falha igual no mesmo pedido fica na tela.
        feed(&mut engine,chunk("de novo"),5.0);
        feed(&mut engine,failure_text("NOT_FOUND (code 404): Requested entity was not found."),6.0);
        let again = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),7.0);
        assert!(!frames(&again).iter().any(|f|f["method"] == "session/prompt"));
        assert_eq!(engine.view()["problema"],"headless_turno_erro");
    }

    #[test]
    fn a_404_before_the_model_answered_is_an_error_on_screen() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,failure_text("NOT_FOUND (code 404): model not found"),2.0);
        let out = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        assert!(!frames(&out).iter().any(|f|f["method"] == "session/prompt"));
        assert_eq!(engine.view()["problema"],"headless_turno_erro");
    }

    #[test]
    fn compact_goes_as_the_command_the_agent_announced() {
        let mut engine = opened(json!({}));
        assert!(command(&mut engine,"c0",OperationKind::Compact,json!({})).is_err(),"sem o comando anunciado não há compactação");
        feed(&mut engine,update(json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact"}]})),1.0);
        let out = command(&mut engine,"c1",OperationKind::Compact,json!({})).unwrap();
        let frame = frames(&out).into_iter().find(|f|f["method"] == "session/prompt").expect("compactação vai como prompt");
        assert_eq!(frame["params"]["prompt"][0]["text"],"/compact");
    }

    #[test]
    fn a_huge_live_tool_input_is_cut_before_it_is_published() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let big = "x".repeat(50_000);
        let out = feed(&mut engine,update(json!({"sessionUpdate":"tool_call","toolCallId":"w1","status":"in_progress","name":"write_to_file",
            "rawInput":{"TargetFile":"/tmp/a.txt","CodeContent":big}})),2.0);
        let published = out.iter().find_map(|e|match e { Effect::Publish { channel,data } if channel == "tool" => data["text"].as_str().map(str::len), _ => None }).unwrap();
        assert!(published < 10_000,"{published}");
    }

    #[test]
    fn after_the_silence_cancel_no_deadline_is_left_in_the_past() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let at_limit = 1.0 + INACTIVITY_LIMIT;
        assert!(cancelled(&tick_with_subagents(&mut engine,at_limit,json!({"active":false}))));
        assert!(engine.next_deadline().is_some_and(|d|d > at_limit),"prazo vencido faz o ator girar até o agy responder");
        // O Parar da pessoa depois de muito silêncio também não deixa o prazo do silêncio para trás.
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let late = 1.0 + INACTIVITY_LIMIT + 60.0;
        engine.command(RuntimeCommand { operation_id:"int1".into(),kind:OperationKind::Interrupt,payload:json!({}) },at(late)).unwrap();
        assert!(engine.next_deadline().is_some_and(|d|d > late));
    }

    #[test]
    fn a_message_sent_while_the_turn_settles_leaves_no_deadline_in_the_past() {
        let mut engine = opened(json!({}));
        held_by_a_command(&mut engine);
        feed(&mut engine,tool_done("c1"),60.0);
        engine.command(RuntimeCommand { operation_id:"in2".into(),kind:OperationKind::Input,payload:json!({"text":"b"}) },at(70.0)).unwrap();
        assert!(engine.next_deadline().is_some_and(|d|d > 70.0),"o fechamento do turno anterior não vale com um prompt aberto");
    }

    #[test]
    fn a_command_without_its_input_yet_does_not_hold_the_turn() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call","toolCallId":"x1","status":"in_progress","kind":"execute","title":"npm run dev"})),2.0);
        feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}),3.0);
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn a_tool_that_never_reports_back_does_not_hold_the_silence_clock_forever() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call","toolCallId":"c1","status":"in_progress","title":"x"})),10.0);
        assert!(!cancelled(&engine.apply(EngineInput::Tick,at(10.0 + COMMAND_HOLD_LIMIT - 1.0)).unwrap()));
        assert!(cancelled(&tick_with_subagents(&mut engine,10.0 + COMMAND_HOLD_LIMIT,json!({"active":false}))));
    }

    #[test]
    fn a_stopped_turn_neither_resumes_after_a_404_nor_keeps_its_background_command() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,chunk("começando"),2.0);
        feed(&mut engine,command_call("c1",json!({"CommandLine":"cargo build"})),2.5);
        feed(&mut engine,failure_text("NOT_FOUND (code 404): Requested entity was not found."),3.0);
        command(&mut engine,"int1",OperationKind::Interrupt,json!({})).unwrap();
        let out = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"cancelled"}}),4.0);
        assert!(!frames(&out).iter().any(|f|f["method"] == "session/prompt"),"Parar não recomeça o turno");
        assert_eq!(state(&engine),"idle","o Parar derruba o comando de fundo junto");
    }

    #[test]
    fn a_reject_always_option_stays_on_the_card() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        feed(&mut engine,permission(json!({"toolCallId":"call_1","title":"curl x"}),json!([
            {"optionId":"once","name":"Allow","kind":"allow_once"},{"optionId":"no","name":"Deny","kind":"reject_once"},
            {"optionId":"never","name":"Always deny","kind":"reject_always"}])),2.0);
        assert_eq!(engine.view()["options"],json!(["Permitir uma vez","Negar","Negar sempre","Cancelar"]));
        assert_eq!(frames(&select(&mut engine,"s1",3))[0]["result"]["outcome"],json!({"outcome":"selected","optionId":"never"}));
    }

    #[test]
    fn a_held_turn_whose_question_the_cano_resolved_gets_a_deadline_on_reattach() {
        let mut engine = opened(json!({}));
        feed(&mut engine,permission(json!({"toolCallId":"call_1","title":"x"}),json!([{"optionId":"a","name":"Allow","kind":"allow_once"}])),5.0);
        assert_eq!(state(&engine),"awaiting_input");
        let init = json!({"jsonrpc":"2.0","id":"agy:0:3","result":{"sessionId":OPENED}}).to_string();
        engine.reattach(CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:Some(init),aberto:false,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) }).unwrap();
        assert!(engine.next_deadline().is_some(),"segurada sem prazo fica em Trabalhando para sempre");
    }

    #[test]
    fn a_late_update_of_a_tool_already_closed_does_not_hold_the_session_again() {
        let mut engine = opened(json!({}));
        held_by_a_command(&mut engine);
        command(&mut engine,"int1",OperationKind::Interrupt,json!({})).unwrap();
        feed(&mut engine,update(json!({"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"failed"})),5.0);
        assert_eq!(state(&engine),"idle");
    }

    #[test]
    fn a_permission_asked_by_another_conversation_still_gets_a_card() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let mut asked = permission(json!({"toolCallId":"call_9","title":"cargo test"}),json!([{"optionId":"a","name":"Allow","kind":"allow_once"}]));
        asked["params"]["sessionId"] = json!("11111111-2222-4333-8444-555555555555");
        feed(&mut engine,asked,2.0);
        assert_eq!(state(&engine),"awaiting_input");
    }

    #[test]
    fn a_thought_ends_when_the_agent_answers_or_calls_a_tool() {
        let mut engine = opened(json!({}));
        command(&mut engine,"in1",OperationKind::Input,json!({"text":"a"})).unwrap();
        written(&mut engine,"in1");
        let thought = |text:&str| update(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":text}}));
        let cleared = |out:&[Effect]| out.iter().any(|e|matches!(e,Effect::Publish { channel,data } if channel == "thinking" && data["text"] == ""));
        feed(&mut engine,thought("vou ler o arquivo"),2.0);
        assert!(cleared(&feed(&mut engine,update(json!({"sessionUpdate":"tool_call","toolCallId":"r1","status":"in_progress","title":"ler"})),3.0)),
            "o agy não grava o pensamento: sem fechar aqui, o Pensando fica até o fim do turno");
        feed(&mut engine,thought("agora respondo"),4.0);
        assert!(cleared(&feed(&mut engine,chunk("pronto"),5.0)));
    }

    #[test]
    fn an_unexpected_agent_request_gets_an_error_instead_of_hanging_the_turn() {
        let mut engine = opened(json!({}));
        let out = feed(&mut engine,json!({"jsonrpc":"2.0","id":"7","method":"fs/read_text_file","params":{"path":"/etc/passwd"}}),1.0);
        let reply = &frames(&out)[0];
        assert_eq!((reply["id"].as_str(),reply["error"]["code"].as_i64()),(Some("7"),Some(-32601)));
    }

    #[test]
    fn the_cano_of_a_live_session_is_adopted_without_a_new_bootstrap() {
        let mut engine = engine(json!({"conversation_id":OPENED,"initialized":true,"ready":true}));
        let init = json!({"jsonrpc":"2.0","id":"agy:0:3","result":{"sessionId":OPENED}}).to_string();
        let snapshot = CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:Some(init),aberto:true,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({"acp":{"complete":true,"text":"meio","thinking":""}}) };
        let out = engine.hydrate(snapshot).unwrap();
        assert!(out.iter().any(|e|matches!(e,Effect::Publish { channel,data } if channel == "preview" && data["text"] == "meio")));
        let view = engine.control_view();
        assert_eq!((view["initialized"].as_bool(),view["ready"].as_bool(),view["in_progress"].as_bool()),(Some(true),Some(true),Some(true)));
        // A resposta do prompt que era da vida anterior do ator ainda fecha o turno.
        engine.apply(EngineInput::Line(json!({"jsonrpc":"2.0","id":"agy:0:4","result":{"stopReason":"end_turn"}})),at(1.0)).unwrap();
        assert_eq!(engine.view()["state"],"idle");
    }

    #[test]
    fn a_fresh_process_without_an_open_conversation_needs_the_bootstrap() {
        let mut engine = engine(json!({"conversation_id":OPENED,"initialized":true,"ready":true}));
        let snapshot = CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:None,aberto:false,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) };
        engine.hydrate(snapshot).unwrap();
        assert_eq!(engine.control_view()["initialized"],false);
        assert!(!engine.deliverable());
    }

    #[test]
    fn bypass_is_a_process_flag_and_the_other_modes_go_by_set_mode() {
        let mut engine = opened(json!({}));
        let bypass = command(&mut engine,"m1",OperationKind::SetPermissionMode,json!({"mode":"bypassPermissions"})).unwrap();
        assert!(bypass.iter().any(|e|matches!(e,Effect::Respawn { patch,.. } if patch["permission_mode"] == "bypassPermissions")));
        let plan = command(&mut engine,"m2",OperationKind::SetPermissionMode,json!({"mode":"plan"})).unwrap();
        assert_eq!(frames(&plan)[0]["params"]["modeId"],"plan");
        let done = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{}}),2.0);
        assert_eq!(replies(&done),[("m2".to_owned(),Disposition::Accepted)]);
        assert!(done.iter().any(|e|matches!(e,Effect::Policy { payload,.. } if payload["permission_mode"] == "plan")));
        assert_eq!(command(&mut engine,"m3",OperationKind::SetPermissionMode,json!({"mode":"Full Access"})).unwrap_err().code,"erro_modo_desconhecido");
    }

    #[test]
    fn leaving_bypass_respawns_without_the_flag_in_the_mode_asked() {
        let mut engine = opened(json!({"permission_mode":"bypassPermissions"}));
        let plan = command(&mut engine,"m1",OperationKind::SetPermissionMode,json!({"mode":"plan"})).unwrap();
        assert!(plan.iter().any(|e|matches!(e,Effect::Respawn { patch,.. } if patch["permission_mode"] == "plan")),"{plan:?}");
        assert!(frames(&plan).is_empty(),"sair do bypass não vai por session/set_mode");
    }

    #[test]
    fn model_and_effort_become_one_agy_model_id() {
        assert_eq!(model_id(Some("gemini-4-neon"),Some("high"),None).as_deref(),Some("gemini-4-neon-high"));
        assert_eq!(model_id(None,Some("xhigh"),Some("gemini-4-neon-high")).as_deref(),Some("gemini-4-neon-xhigh"));
        assert_eq!(model_id(Some("gemini-3.8-flash"),None,Some("gemini-4-neon-high")).as_deref(),Some("gemini-3.8-flash"));
        assert_eq!(model_id(None,Some("low"),None),None);
    }

    #[test]
    fn set_model_goes_by_session_set_model_and_is_saved() {
        let mut engine = opened(json!({}));
        let out = command(&mut engine,"sm",OperationKind::SetModel,json!({"model":"gemini-4-neon-xhigh"})).unwrap();
        assert_eq!(frames(&out)[0]["method"],"session/set_model");
        let done = feed(&mut engine,json!({"jsonrpc":"2.0","id":0,"result":{}}),2.0);
        assert_eq!(replies(&done),[("sm".to_owned(),Disposition::Accepted)]);
        assert!(done.iter().any(|e|matches!(e,Effect::Policy { payload,.. } if payload["model"] == "gemini-4-neon-xhigh")));
        assert_eq!(command(&mut engine,"sx",OperationKind::SetModel,json!({"model":"nao-existe"})).unwrap_err().code,"antigravity_model_invalid");
    }

    #[test]
    fn quota_limit_or_refusal_emits_usage_limit_effect_and_network_error_does_not() {
        let mut engine = opened(json!({}));
        command(&mut engine, "in1", OperationKind::Input, json!({"text": "a"})).unwrap();
        written(&mut engine, "in1");
        let quota = "\n⚠ agent executor error: generating and executing: transport error (ResourceExhausted, HTTP 429): Individual quota reached. Resets in 3h5m1s.\n";
        let chunk = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":quota}}}});
        feed(&mut engine, chunk, 2.0);
        let ended = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}), 1000.0);
        // O prazo conta da hora do erro (t=2), não do fim do turno (t=1000).
        assert!(
            ended.iter().any(|e| matches!(
                e,
                Effect::UsageLimit { limit }
                    if limit.window == "antigravity" && limit.resets_at == Some(2.0 + 3.0 * 3600.0 + 5.0 * 60.0 + 1.0)
            )),
            "esperava Effect::UsageLimit com reset calculado: {ended:?}"
        );

        command(&mut engine, "in2", OperationKind::Input, json!({"text": "b"})).unwrap();
        written(&mut engine, "in2");
        let refusal = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"refusal"}}), 2000.0);
        assert!(
            refusal.iter().any(|e| matches!(
                e,
                Effect::UsageLimit { limit }
                    if limit.window == "antigravity" && limit.resets_at.is_none()
            )),
            "stopReason refusal deve emitir Effect::UsageLimit: {refusal:?}"
        );

        command(&mut engine, "in3", OperationKind::Input, json!({"text": "c"})).unwrap();
        written(&mut engine, "in3");
        let net = "\n⚠ agent executor error: generating and executing: request failed: Post \"https://x\": Bad Gateway\n";
        let net_chunk = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":net}}}});
        feed(&mut engine, net_chunk, 2001.0);
        let net_end = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}), 2002.0);
        assert!(
            !net_end.iter().any(|e| matches!(e, Effect::UsageLimit { .. })),
            "erro de rede não deve emitir Effect::UsageLimit: {net_end:?}"
        );
    }

    #[test]
    fn first_turn_activity_marks_active_prompt_consumed_immediately() {
        let mut engine = opened(json!({}));
        command(&mut engine, "in-fast", OperationKind::Input, json!({"text": "olá"})).unwrap();
        written(&mut engine, "in-fast");
        let thought = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"pensando"}}}});
        let first = feed(&mut engine, thought, 2.0);
        assert!(
            first.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "in-fast")),
            "primeira atividade do turno deve emitir InputConsumed: {first:?}"
        );
        // Próximo delta não duplica InputConsumed, e um Steer durante turno ativo não é consumido por deltas anteriores.
        command(&mut engine, "steer-mid", OperationKind::Steer, json!({"text": "ajuste"})).unwrap();
        let chunk = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"oi"}}}});
        let second = feed(&mut engine, chunk, 3.0);
        assert!(!second.iter().any(|e| matches!(e, Effect::InputConsumed { .. })), "não deve duplicar nem consumir steer por delta anterior: {second:?}");
        // Quando o steer é escrito no cano (`WriteOutcome::Written`), ele emite InputConsumed na hora.
        let steer_ack = engine.apply(EngineInput::WriteAck { operation_id: "steer-mid".into(), outcome: WriteOutcome::Written }, at(3.5)).unwrap();
        assert!(
            steer_ack.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "steer-mid")),
            "steer aceito no cano deve emitir InputConsumed de imediato: {steer_ack:?}"
        );
        let chunk2 = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"mais"}}}});
        let third = feed(&mut engine, chunk2, 4.0);
        assert!(!third.iter().any(|e| matches!(e, Effect::InputConsumed { .. })), "steer não infere consumo de deltas do turno aberto: {third:?}");
    }

    #[test]
    fn permission_asked_before_write_ack_consumes_prompt_and_prompt_reply_rechecks_inputs() {
        let mut engine = opened(json!({}));
        let sent = command(&mut engine, "in-perm", OperationKind::Input, json!({"text": "rode o teste"})).unwrap();
        let first_id = frames(&sent)[0]["id"].clone();
        // Permissão chega antes do WriteAck: marca `turn_output = true`, então o WriteAck já emite InputConsumed.
        let perm = permission(
            json!({"title":"run_command","kind":"execute"}),
            json!([{"optionId":"allow","name":"Allow","kind":"allow_once"}]),
        );
        feed(&mut engine, perm, 2.0);
        let ack = engine.apply(EngineInput::WriteAck { operation_id: "in-perm".into(), outcome: WriteOutcome::Written }, at(2.1)).unwrap();
        assert!(
            ack.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "in-perm")),
            "permissão recebida antes do write_ack deve consumir o prompt assim que escrito: {ack:?}"
        );
        // Com outro prompt aberto (steer), a resposta do primeiro Call::Prompt ainda emite RecheckInputs.
        command(&mut engine, "steer-2", OperationKind::Steer, json!({"text": "agora"})).unwrap();
        written(&mut engine, "steer-2");
        let reply = feed(&mut engine, json!({"jsonrpc":"2.0","id":first_id,"result":{"stopReason":"end_turn"}}), 3.0);
        assert!(
            reply.iter().any(|e| matches!(e, Effect::RecheckInputs)),
            "resposta de Call::Prompt deve emitir RecheckInputs mesmo com outro prompt aberto: {reply:?}"
        );
    }

    const CLEARED: &str = "b0838963-037e-41e1-a9e3-e90b7b791bbc";

    #[test]
    fn clear_opens_a_new_conversation_closes_the_old_one_and_restores_mode_and_model() {
        let mut engine = opened(json!({}));
        command(&mut engine, "m0", OperationKind::SetPermissionMode, json!({"mode":"plan"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.1);
        command(&mut engine, "mod0", OperationKind::SetModel, json!({"model":"gemini-4-neon-low"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.2);
        feed(&mut engine, update(json!({"sessionUpdate":"usage_update","used":12000,"size":1048576})), 1.3);
        assert_eq!(engine.control_view()["token_usage"]["used"], 12000);

        let started = command(&mut engine, "clear-1", OperationKind::Clear, json!({})).unwrap();
        let req = &frames(&started)[0];
        assert_eq!(req["method"], "session/new");
        assert!(!engine.deliverable());
        assert!(engine.park_idle(2.0).is_none());

        let opened_new = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{
            "sessionId": CLEARED,
            "models": {"availableModels": [{"modelId":"gemini-4-neon-high","name":"High"}, {"modelId":"gemini-4-neon-low","name":"Low"}], "currentModelId": "gemini-4-neon-high"},
            "modes": {"availableModes": [{"id":"default","name":"Default"}, {"id":"plan","name":"Plan"}], "currentModeId": "default"}
        }}), 2.0);
        let sent_frames = frames(&opened_new);
        assert!(sent_frames.iter().any(|f| f["method"] == "session/close" && f["params"]["sessionId"] == OPENED), "deve fechar a conversa antiga: {sent_frames:?}");
        assert!(sent_frames.iter().any(|f| f["method"] == "session/set_mode" && f["params"]["sessionId"] == CLEARED && f["params"]["modeId"] == "plan"), "deve restaurar o modo: {sent_frames:?}");
        assert!(opened_new.iter().any(|e| matches!(e, Effect::Policy { kind, payload, .. } if kind == "session.patch_meta" && payload["conversation_id"] == CLEARED)));
        assert!(engine.control_view()["token_usage"].is_null());
        assert!(replies(&opened_new).is_empty(), "só responde depois de restaurar modo e modelo");

        let after_mode = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 2.1);
        let model_req = &frames(&after_mode)[0];
        assert_eq!((model_req["method"].as_str(), model_req["params"]["sessionId"].as_str(), model_req["params"]["modelId"].as_str()),
            (Some("session/set_model"), Some(CLEARED), Some("gemini-4-neon-low")));

        let done = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 2.2);
        assert_eq!(replies(&done), [("clear-1".to_owned(), Disposition::Accepted)]);
        assert!(done.contains(&Effect::WakeQueue));
        assert_eq!(engine.control_view()["conversation_id"], CLEARED);
        assert_eq!(engine.control_view()["current_model"], "gemini-4-neon-low");
        assert_eq!(engine.control_view()["mode"], "plan");
        assert!(engine.deliverable());

        // Notificação atrasada da conversa fechada não altera o estado da nova.
        feed(&mut engine, json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":OPENED,"update":{"sessionUpdate":"usage_update","used":99999,"size":1048576}}}), 2.3);
        assert!(engine.control_view()["token_usage"].is_null());

        let prompt = &frames(&command(&mut engine, "in-after", OperationKind::Input, json!({"text":"olá"})).unwrap())[0];
        assert_eq!(prompt["params"]["sessionId"], CLEARED);
    }

    #[test]
    fn clear_refused_by_antigravity_keeps_the_original_conversation_usable() {
        let mut engine = opened(json!({}));
        command(&mut engine, "clear-err", OperationKind::Clear, json!({})).unwrap();
        let failed = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"error":{"code":-32000,"message":"não abriu"}}), 2.0);
        assert_eq!(replies(&failed), [("clear-err".to_owned(), Disposition::Rejected)]);
        assert_eq!(engine.control_view()["conversation_id"], OPENED);
        assert!(engine.deliverable());

        // Escrita recusada no fio também preserva a conversa original.
        command(&mut engine, "clear-nw", OperationKind::Clear, json!({})).unwrap();
        let nw = engine.apply(EngineInput::WriteAck { operation_id: "clear-nw:clear".into(), outcome: WriteOutcome::NotWritten }, at(3.0)).unwrap();
        assert_eq!(replies(&nw), [("clear-nw".to_owned(), Disposition::Rejected)]);
        assert_eq!(engine.control_view()["conversation_id"], OPENED);
        assert!(engine.deliverable());
    }

    #[test]
    fn clear_without_answer_restarts_the_process_or_counts_the_missing_setting_as_refused() {
        // Sem resposta ao `session/new`: o processo sobe de novo na conversa gravada e a resposta tardia não troca nada.
        let mut engine = opened(json!({}));
        command(&mut engine, "clear-slow", OperationKind::Clear, json!({})).unwrap();
        let request = oldest(&engine).unwrap();
        let timed_out = engine.apply(EngineInput::Tick, at(40.0)).unwrap();
        assert_eq!(replies(&timed_out), [("clear-slow".to_owned(), Disposition::Unknown)]);
        assert!(timed_out.iter().any(|e| matches!(e, Effect::Respawn { .. })), "deve subir o processo de novo: {timed_out:?}");
        let late = engine.apply(EngineInput::Line(json!({"jsonrpc":"2.0","id":request,"result":{"sessionId":CLEARED}})), at(41.0)).unwrap();
        assert!(frames(&late).is_empty() && replies(&late).is_empty(), "a resposta tardia não reabre o /clear: {late:?}");
        assert_eq!(engine.control_view()["conversation_id"], OPENED);

        // Conversa nova aberta e o modelo sem resposta: o /clear termina nela, sem subir o processo.
        let mut engine = opened(json!({}));
        command(&mut engine, "clear-model", OperationKind::Clear, json!({})).unwrap();
        let opened_new = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{"sessionId":CLEARED,"modes":{"currentModeId":"default"}}}), 2.0);
        assert!(frames(&opened_new).iter().any(|f| f["method"] == "session/set_model"), "deve restaurar o modelo omitido: {opened_new:?}");
        let timed_out = engine.apply(EngineInput::Tick, at(40.0)).unwrap();
        assert_eq!(replies(&timed_out), [("clear-model".to_owned(), Disposition::Accepted)]);
        assert!(!timed_out.iter().any(|e| matches!(e, Effect::Respawn { .. })), "{timed_out:?}");
        assert_eq!(engine.control_view()["conversation_id"], CLEARED);
        assert!(engine.deliverable());
    }

    #[test]
    fn clear_shows_the_mode_and_model_the_new_conversation_really_has() {
        let mut engine = opened(json!({}));
        command(&mut engine, "m0", OperationKind::SetPermissionMode, json!({"mode":"acceptEdits"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.1);
        command(&mut engine, "clear-ae", OperationKind::Clear, json!({})).unwrap();
        let opened_new = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{
            "sessionId": CLEARED,
            "models": {"availableModels": [{"modelId":"outro-modelo","name":"Outro"}], "currentModelId": "outro-modelo"},
            "modes": {"availableModes": [{"id":"default","name":"Default"}, {"id":"accept-edits","name":"Accept edits"}], "currentModeId": "default"}
        }}), 2.0);
        assert!(frames(&opened_new).iter().any(|f| f["method"] == "session/set_mode" && f["params"]["modeId"] == "accept-edits"), "{opened_new:?}");
        let done = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"error":{"code":-32000,"message":"modo recusado"}}), 2.1);
        assert_eq!(replies(&done), [("clear-ae".to_owned(), Disposition::Accepted)]);
        assert_eq!(engine.control_view()["permission_mode"], "manual");
        assert!(done.iter().any(|e| matches!(e, Effect::Policy { kind, payload, .. } if kind == "session.patch_meta" && payload["permission_mode"] == "manual")), "{done:?}");
        assert!(done.iter().any(|e| matches!(e, Effect::Policy { kind, payload, .. }
            if kind == "local_output" && payload["text"].as_str().is_some_and(|t| t.contains("não ofereceu o modelo")))), "{done:?}");
        assert!(engine.deliverable());
    }

    #[test]
    fn clear_blocks_concurrent_changes_and_refuses_busy_held_or_question() {
        let mut engine = opened(json!({}));
        command(&mut engine, "clear-1", OperationKind::Clear, json!({})).unwrap();
        for (kind, payload) in [
            (OperationKind::Clear, json!({})),
            (OperationKind::SetModel, json!({"model":"gemini-4-neon-low"})),
            (OperationKind::SetPermissionMode, json!({"mode":"plan"})),
            (OperationKind::Compact, json!({})),
        ] {
            assert!(command(&mut engine, "dup", kind, payload).is_err());
        }
        let deferred = command(&mut engine, "in1", OperationKind::Input, json!({"text":"oi"})).unwrap();
        assert_eq!(replies(&deferred), [("in1".to_owned(), Disposition::Deferred)]);

        // Turno em andamento.
        let mut busy = opened(json!({}));
        command(&mut busy, "in1", OperationKind::Input, json!({"text":"a"})).unwrap();
        assert!(command(&mut busy, "c-busy", OperationKind::Clear, json!({})).is_err());
        assert_eq!(busy.control_view()["conversation_id"], OPENED);

        // Comando de fundo segurando o turno (`held`).
        let mut held = opened(json!({}));
        held_by_a_command(&mut held);
        assert!(command(&mut held, "c-held", OperationKind::Clear, json!({})).is_err());
        assert_eq!(held.control_view()["conversation_id"], OPENED);

        // Pergunta/permissão aberta.
        let mut asked = opened(json!({}));
        feed(&mut asked, permission(json!({"toolCallId":"call_1","title":"x"}), json!([{"optionId":"a","name":"Allow","kind":"allow_once"}])), 2.0);
        assert!(command(&mut asked, "c-ask", OperationKind::Clear, json!({})).is_err());
        assert_eq!(asked.control_view()["conversation_id"], OPENED);

        // Troca de modo ainda sem resposta do agy.
        let mut changing = opened(json!({}));
        command(&mut changing, "m1", OperationKind::SetPermissionMode, json!({"mode":"plan"})).unwrap();
        assert!(command(&mut changing, "c-mode", OperationKind::Clear, json!({})).is_err());
        assert_eq!(changing.control_view()["conversation_id"], OPENED);
    }

    #[test]
    fn clear_does_not_release_input_if_restoring_plan_fails() {
        let mut engine = opened(json!({}));
        command(&mut engine, "m0", OperationKind::SetPermissionMode, json!({"mode":"plan"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.1);
        command(&mut engine, "clear-plan", OperationKind::Clear, json!({})).unwrap();
        let opened_new = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{
            "sessionId": CLEARED,
            "modes": {"availableModes": [{"id":"default","name":"Default"}, {"id":"plan","name":"Plan"}], "currentModeId": "default"}
        }}), 2.0);
        assert!(frames(&opened_new).iter().any(|f| f["method"] == "session/set_mode" && f["params"]["modeId"] == "plan"));
        let failed = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"error":{"code":-32000,"message":"modo recusado"}}), 2.1);
        assert_eq!(replies(&failed), [("clear-plan".to_owned(), Disposition::Rejected)]);
        assert!(!engine.deliverable());
        assert_eq!(engine.view()["problema"], "antigravity_clear_settings_failed");
        assert_eq!(engine.control_view()["permission_mode"], "manual");
        assert!(failed.iter().any(|e| matches!(e, Effect::Policy { kind, payload, .. } if kind == "session.patch_meta" && payload["permission_mode"] == "manual")));

        // `reattach` ao mesmo cano não pode desfazer a trava de `Plan`.
        let init = json!({"jsonrpc":"2.0","id":"agy:1:9","result":{"sessionId":CLEARED}}).to_string();
        engine.reattach(CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:Some(init),aberto:false,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) }).unwrap();
        assert!(!engine.deliverable());
        assert_eq!(engine.view()["problema"], "antigravity_clear_settings_failed");
    }

    #[test]
    fn clear_ignores_mode_update_in_flight_and_locks_when_plan_is_missing_from_modes() {
        // `current_mode_update: "default"` no meio do `/clear` não burla a trava de `Plan`.
        let mut engine = opened(json!({}));
        command(&mut engine, "m0", OperationKind::SetPermissionMode, json!({"mode":"plan"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.1);
        command(&mut engine, "clear-1", OperationKind::Clear, json!({})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{
            "sessionId": CLEARED,
            "modes": {"availableModes": [{"id":"default","name":"Default"}, {"id":"plan","name":"Plan"}], "currentModeId": "default"}
        }}), 2.0);
        feed(&mut engine, json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":CLEARED,"update":{"sessionUpdate":"current_mode_update","currentModeId":"default"}}}), 2.05);
        let failed = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"error":{"code":-32000,"message":"recusado"}}), 2.1);
        assert_eq!(replies(&failed), [("clear-1".to_owned(), Disposition::Rejected)]);
        assert!(!engine.deliverable());
        assert_eq!(engine.view()["problema"], "antigravity_clear_settings_failed");

        // `availableModes` sem `plan`: não libera envio silenciosamente em `default`.
        let mut engine2 = opened(json!({}));
        command(&mut engine2, "m0", OperationKind::SetPermissionMode, json!({"mode":"plan"})).unwrap();
        feed(&mut engine2, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.1);
        command(&mut engine2, "clear-2", OperationKind::Clear, json!({})).unwrap();
        let opened_no_plan = feed(&mut engine2, json!({"jsonrpc":"2.0","id":0,"result":{
            "sessionId": CLEARED,
            "modes": {"availableModes": [{"id":"default","name":"Default"}], "currentModeId": "default"}
        }}), 2.0);
        assert_eq!(replies(&opened_no_plan), [("clear-2".to_owned(), Disposition::Rejected)]);
        assert!(!engine2.deliverable());
        assert_eq!(engine2.view()["problema"], "antigravity_clear_settings_failed");
    }

    #[test]
    fn clear_transport_lost_stops_without_emitting_writes_and_locks_unconfirmed_plan() {
        let mut engine = opened(json!({}));
        command(&mut engine, "m0", OperationKind::SetPermissionMode, json!({"mode":"plan"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.1);
        command(&mut engine, "mod0", OperationKind::SetModel, json!({"model":"gemini-4-neon-low"})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{}}), 1.2);
        command(&mut engine, "clear-drop", OperationKind::Clear, json!({})).unwrap();
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{
            "sessionId": CLEARED,
            "models": {"availableModels": [{"modelId":"gemini-4-neon-high","name":"High"}, {"modelId":"gemini-4-neon-low","name":"Low"}], "currentModelId": "gemini-4-neon-high"},
            "modes": {"availableModes": [{"id":"default","name":"Default"}, {"id":"plan","name":"Plan"}], "currentModeId": "default"}
        }}), 2.0);
        // Queda do socket enquanto `ClearMode` ainda nem saiu no fio: nenhum `Effect::Write` novo e `Plan` travado.
        let lost = engine.transport_lost(&BTreeSet::new());
        assert!(frames(&lost).is_empty(), "queda do transporte não pode enfileirar novos RPCs: {lost:?}");
        assert_eq!(replies(&lost), [("clear-drop".to_owned(), Disposition::Unknown)]);
        assert_eq!(engine.view()["problema"], "antigravity_clear_settings_failed");
        let init = json!({"jsonrpc":"2.0","id":"agy:1:9","result":{"sessionId":CLEARED}}).to_string();
        engine.reattach(CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:Some(init),aberto:false,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({}) }).unwrap();
        assert!(!engine.deliverable());
    }

    #[test]
    fn clear_cancels_inflight_and_late_permissions_from_closed_conversation() {
        let mut engine = opened(json!({}));
        let model = engine.control_view()["current_model"].as_str().unwrap().to_owned();
        command(&mut engine, "clear-p", OperationKind::Clear, json!({})).unwrap();
        // Permissão da conversa antiga chega enquanto `session/new` está em voo.
        feed(&mut engine, permission(json!({"toolCallId":"call_old","title":"rm"}), json!([{"optionId":"a","name":"Allow","kind":"allow_once"}])), 1.5);
        assert_eq!(state(&engine), "awaiting_input");
        let opened_new = feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{"sessionId":CLEARED,"models":{"currentModelId":model},"modes":{"currentModeId":"default"}}}), 2.0);
        assert!(frames(&opened_new).iter().any(|f| f["id"] == "7" && f["result"]["outcome"]["outcome"] == "cancelled"), "deve cancelar permissão em voo: {opened_new:?}");
        assert_eq!(state(&engine), "idle");
        assert!(engine.deliverable());

        // Pedido atrasado da conversa fechada recebe `cancelled` (limpando `cano.pending`) e não cria cartão.
        let mut late = permission(json!({"toolCallId":"call_late","title":"ls"}), json!([{"optionId":"a","name":"Allow","kind":"allow_once"}]));
        late["id"] = json!("8");
        let late_out = feed(&mut engine, late, 2.5);
        assert!(frames(&late_out).iter().any(|f| f["id"] == "8" && f["result"]["outcome"]["outcome"] == "cancelled"), "deve responder cancelled ao pedido atrasado: {late_out:?}");
        assert_eq!(state(&engine), "idle");
    }

    fn previews(effects: &[Effect]) -> Vec<String> {
        effects.iter().filter_map(|e| match e {
            Effect::Publish { channel, data } if channel == "preview" => Some(data["text"].as_str().unwrap_or("").to_owned()),
            _ => None,
        }).collect()
    }

    fn thought(text: &str) -> Value { update(json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":text}})) }

    #[test]
    fn a_second_reply_after_usage_or_thought_does_not_concatenate_the_previous_preview() {
        let mut engine = opened(json!({}));
        command(&mut engine, "in1", OperationKind::Input, json!({"text":"auditoria"})).unwrap();
        written(&mut engine, "in1");
        let first = feed(&mut engine, chunk("Com certeza."), 2.0);
        assert_eq!(previews(&first), vec!["Com certeza."]);
        let closed = feed(&mut engine, usage(), 2.1);
        assert_eq!(previews(&closed), vec![""], "o usage_update fecha o bloco da prévia");

        // Orientação enquanto o turno segue aberto (ex.: subagentes em background): pensamento e nova resposta.
        command(&mut engine, "st1", OperationKind::Steer, json!({"text":"pode instalar"})).unwrap();
        written(&mut engine, "st1");
        feed(&mut engine, thought("Checking background tasks"), 3.0);
        let second = feed(&mut engine, chunk("Combinado!"), 3.1);
        assert_eq!(previews(&second), vec!["Combinado!"], "a nova resposta não concatena com a anterior");
        let closed2 = feed(&mut engine, usage(), 3.2);
        assert_eq!(previews(&closed2), vec![""]);

        // Terceira resposta no mesmo turno após conclusão de ferramenta, sem novo tool_call nem pensamento.
        feed(&mut engine, tool_done("bg_1"), 4.0);
        let third = feed(&mut engine, chunk("Finalizado."), 4.1);
        assert_eq!(previews(&third), vec!["Finalizado."]);
    }

    #[test]
    fn thought_delta_and_held_turn_end_and_new_input_clear_stale_preview() {
        // Caso 1: ThoughtDelta sem usage_update anterior limpa a prévia antes da próxima resposta.
        let mut engine = opened(json!({}));
        command(&mut engine, "in1", OperationKind::Input, json!({"text":"oi"})).unwrap();
        written(&mut engine, "in1");
        assert_eq!(previews(&feed(&mut engine, chunk("Parte 1."), 2.0)), vec!["Parte 1."]);
        assert_eq!(previews(&feed(&mut engine, thought("Pensando de novo"), 2.1)), vec![""]);
        assert_eq!(previews(&feed(&mut engine, chunk("Parte 2."), 2.2)), vec!["Parte 2."]);
        feed(&mut engine, json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}), 2.5);

        // Caso 2: turn_ended com comando de fundo (`held`) limpa prévia mantendo o estado working.
        let mut held = opened(json!({}));
        command(&mut held, "in1", OperationKind::Input, json!({"text":"roda"})).unwrap();
        written(&mut held, "in1");
        feed(&mut held, command_call("cmd1", json!({"IsDaemon":false})), 2.0);
        assert_eq!(previews(&feed(&mut held, chunk("Disparei."), 2.5)), vec!["Disparei."]);
        let end = feed(&mut held, json!({"jsonrpc":"2.0","id":0,"result":{"stopReason":"end_turn"}}), 3.0);
        assert_eq!(state(&held), "working", "comando de fundo ainda segura o turno");
        assert_eq!(previews(&end), vec![""], "prévia do turno encerrado sai mesmo em held");
        // Resposta posterior não concatena com a do turno anterior.
        assert_eq!(previews(&feed(&mut held, chunk("Acabou."), 4.0)), vec!["Acabou."]);

        // Caso 3: novo Input com prévia residual de resposta sem usage_update limpa antes de começar.
        let mut fresh = opened(json!({}));
        assert_eq!(previews(&feed(&mut fresh, chunk("Aviso avulso."), 2.0)), vec!["Aviso avulso."]);
        let started = command(&mut fresh, "in2", OperationKind::Input, json!({"text":"ok"})).unwrap();
        assert_eq!(previews(&started), vec![""]);
        written(&mut fresh, "in2");
        assert_eq!(previews(&feed(&mut fresh, chunk("Certo."), 2.5)), vec!["Certo."]);
    }

    #[test]
    fn steer_cancelling_previous_prompt_and_reply_quiet_expiry_clear_stale_preview() {
        // Caso 1: Steer cancela o 1º prompt sem `usage_update` e o 2º responde direto sem `ThoughtDelta`.
        let mut engine = opened(json!({}));
        let out1 = command(&mut engine, "in1", OperationKind::Input, json!({"text":"primeiro"})).unwrap();
        let id1 = frames(&out1)[0]["id"].clone();
        written(&mut engine, "in1");
        assert_eq!(previews(&feed(&mut engine, chunk("Começo cancelado."), 2.0)), vec!["Começo cancelado."]);
        let out2 = command(&mut engine, "st1", OperationKind::Steer, json!({"text":"muda"})).unwrap();
        let id2 = frames(&out2)[0]["id"].clone();
        written(&mut engine, "st1");
        let cancelled1 = engine.apply(EngineInput::Line(json!({"jsonrpc":"2.0","id":id1,"result":{"stopReason":"cancelled"}})), at(2.1)).unwrap();
        assert_eq!(state(&engine), "working", "o prompt do steer segue aberto");
        assert_eq!(previews(&cancelled1), vec![""], "cancelamento do 1º prompt limpa a prévia");
        assert_eq!(previews(&feed(&mut engine, chunk("Nova resposta."), 2.2)), vec!["Nova resposta."]);
        engine.apply(EngineInput::Line(json!({"jsonrpc":"2.0","id":id2,"result":{"stopReason":"end_turn"}})), at(2.5)).unwrap();

        // Caso 2: prompt pré-reattach cancelado enquanto um Steer novo segue aberto também limpa a prévia.
        let mut reattached = opened(json!({}));
        let init = json!({"jsonrpc":"2.0","id":"agy:0:3","result":{"sessionId":OPENED}}).to_string();
        reattached.reattach(CanoSnapshot { kind:"cano_snapshot".into(),versao:2,pid:9,init:Some(init),aberto:true,pendentes:vec![],ultimo_result:None,
            rate_limit:None,stderr_tail:vec![],saiu:None,inflight:json!({"acp":{"text":"Antes da religação.","thinking":"","complete":true}}) }).unwrap();
        command(&mut reattached, "st2", OperationKind::Steer, json!({"text":"segue"})).unwrap();
        written(&mut reattached, "st2");
        let old_cancelled = reattached.apply(EngineInput::Line(json!({"jsonrpc":"2.0","id":"agy:0:4","result":{"stopReason":"cancelled"}})), at(3.0)).unwrap();
        assert_eq!(state(&reattached), "working");
        assert_eq!(previews(&old_cancelled), vec![""]);
        assert_eq!(previews(&feed(&mut reattached, chunk("Depois da religação."), 3.1)), vec!["Depois da religação."]);

        // Caso 3: expiração de `reply_open` em `held` com comando de fundo aberto limpa prévia residual.
        let mut held = opened(json!({}));
        held_by_a_command(&mut held);
        assert_eq!(previews(&feed(&mut held, chunk("Aviso sem usage."), 10.0)), vec!["Aviso sem usage."]);
        let expired = held.apply(EngineInput::Tick, at(10.0 + REPLY_QUIET_LIMIT)).unwrap();
        assert_eq!(state(&held), "working", "comando de fundo segue aberto");
        assert_eq!(previews(&expired), vec![""], "expiração de reply_open limpa a prévia");
        assert_eq!(previews(&feed(&mut held, chunk("Fim do comando."), 10.0 + REPLY_QUIET_LIMIT + 1.0)), vec!["Fim do comando."]);

        // Caso 4: `usage_update` com texto retido no throttle descarta o buffer para a resposta seguinte.
        let mut throttled = opened(json!({}));
        command(&mut throttled, "in3", OperationKind::Input, json!({"text":"oi"})).unwrap();
        written(&mut throttled, "in3");
        assert_eq!(previews(&feed(&mut throttled, chunk("Olá "), 2.0)), vec!["Olá "]);
        assert!(previews(&feed(&mut throttled, chunk("mundo!"), 2.05)).is_empty());
        assert_eq!(previews(&feed(&mut throttled, usage(), 2.06)), vec![""]);
        assert_eq!(previews(&feed(&mut throttled, chunk("Próxima."), 2.07)), vec!["Próxima."]);
    }
}
