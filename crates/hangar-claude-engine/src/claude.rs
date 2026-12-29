use crate::live_buffer::{LiveBuffer, ended_payload, live_tool_text};
use crate::protocol::*;
use crate::{model::{ModsCall,ModsError,SurfaceEffect,missing},surface::Surface};
use hangar_interactions::{ExpectedInteraction,InteractionBinding,InteractionError,InteractionKind,InteractionStore,native_target};
use std::sync::Arc;
use hangar_api::state::StateEvent;
use hangar_transcript::current_tool::current_tool;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

struct Waiter {
    operation_id: String,
    subtype: String,
    payload: Value,
    deadline: f64,
    timed_out: bool,
}

struct Wire {
    interaction: Option<ExpectedInteraction>,
    kind: String,
    request_id: Option<RequestId>,
    final_result: bool,
    consumed: bool,
}

pub struct ClaudeEngine {
    crash_reporter: Option<fn(&'static str, &str, &Value, bool)>,
    interactions: Option<(String, Arc<InteractionStore>)>,
    metadata: Value,
    generation: u64,
    clock: ClockSample,
    counter: u64,
    alive: bool,
    /// Socket com o cano de pé. Fora, o processo segue vivo e a fila espera a religação.
    transport_up: bool,
    initialized: bool,
    initializing: bool,
    init_warning: Option<f64>,
    in_progress: bool,
    state: StateEvent,
    model: Option<String>,
    effort: Option<String>,
    permission_mode: Option<String>,
    previous_non_plan: Option<String>,
    restore_plan: Option<(String,String)>,
    pending: Vec<(RequestId,Value)>,
    /// Agente e comando devolvidos neste turno para reescrever: o mesmo de novo vai à pessoa.
    returned: BTreeSet<(String,String)>,
    question: Option<Value>,
    waiters: BTreeMap<RequestId,Waiter>,
    wires: BTreeMap<String,Wire>,
    retired_writes: BTreeSet<String>,
    policies: BTreeMap<RequestId,String>,
    last_format_request: Option<RequestId>,
    format_gate: FormatGate,
    reload_deadline: f64,
    rate_limit_info: Value,
    /// Limite do plano visto na mensagem sintética do turno; sai como efeito quando o turno termina.
    turn_limit: Option<UsageLimit>,
    /// A mensagem sintética de erro do turno, inteira: o `result` não traz o código nem o `uuid` dela.
    turn_error: Option<Value>,
    commands: Option<Value>,
    terminal_commands: Value,
    preview: LiveBuffer,
    thinking: LiveBuffer,
    tool_input: LiveBuffer,
    tool_name: Option<String>,
    tool_visible: bool,
    label: Option<String>,
    /// A chamada em curso, saneada para a linha da lista; o `label` segue com o texto de sempre.
    current_tool: Option<hangar_transcript::current_tool::CurrentTool>,
    /// `api_retry` em curso: vence os outros rótulos até a resposta voltar.
    retry_label: Option<String>,
    /// Hooks em curso por `hook_id`: o que passa de `HOOK_SLOW_S` vira rótulo.
    hooks_running: BTreeMap<String,RunningHook>,
    /// Falhas de cada hook nesta vida do processo, por `hook_name`: a primeira vai à conversa, as outras só somam nela.
    hook_fails: BTreeMap<String,HookFails>,
    /// Até quando a nota "um hook parou o turno" (`turn_note` do estado) fica depois do fim do turno.
    stop_label: Option<f64>,
    /// Registros no diário por tipo nesta vida: passado o teto, o motor nem pede a gravação.
    diary_counts: BTreeMap<String,u32>,
    compacting: bool,
    turn_start: Option<f64>,
    label_deadline: Option<f64>,
    tokens_closed: u64,
    tokens_message: Option<u64>,
    gen_start: Option<f64>,
    token_chars: u64,
    thinking_start: Option<f64>,
    thought_s: f64,
    tasks: Vec<(String,Value)>,
    usage: Value,
    context_window: Option<u64>,
    cost: Option<f64>,
    effort_intent: Option<Value>,
    effort_deadline: Option<f64>,
    active_input: Option<String>,
    /// Operação do comando local em curso: só o ack dela solta o turno local.
    active_local: Option<String>,
    /// Orientação escrita com `now` no meio do turno: o próximo `result` é o do corte, e ela vira o turno seguinte.
    steer_now: Option<String>,
    /// `active_input` cujo lote de hooks `UserPromptSubmit` já começou: só um lote seguinte pode ser o da orientação.
    prompt_hooks_for: Option<String>,
    /// Entrada da fila → operação escrita sem `now` no meio do turno, que a CLI guarda até a próxima pausa entre
    /// ferramentas. "Enviar agora" corta o turno por ela sem reescrever o texto.
    gentle: BTreeMap<String,String>,
    /// Último `/comando` escrito no processo: a CLI responde alguns sozinha, sem linha no transcript.
    slash_input: Option<String>,
    /// O que já foi avisado nesta vida do processo: tipos desconhecidos e as chaves de `notice_once`.
    unknown: BTreeSet<String>,
    /// Linhas do retrato do cano repassadas na adoção: a nota delas já está na conversa.
    replaying: bool,
    surface: Option<Surface>,
    /// Últimas linhas do stderr do processo: o motivo de uma queda (`not logged in`, CLI quebrada).
    stderr_tail: Vec<String>,
    /// Esta vida já avisou o vigia do login recusado: a queda que vem depois não avisa de novo.
    login_refused: bool,
    /// O problema da queda está no arquivo da sessão: o próximo turno bom o apaga de lá.
    problem_persisted: bool,
    /// Ciclo de cada subagente (`local_agent`) por agentId: a última execução manda (`run_id` novo = retomado).
    subagents: BTreeMap<String,Value>,
    /// `uuid` de cada mensagem escrita → operação: o eco com o mesmo `uuid` prova a entrega. Teto pequeno porque
    /// prompt barrado por hook nunca ecoa.
    echoes: std::collections::VecDeque<(String,String)>,
    /// `task_id` do último `background_tasks_changed` e se é comando de shell: o trabalho de fundo segue vivo depois do `result`.
    background: BTreeMap<String,bool>,
    /// Último evento da CLI ou comando nosso, no relógio do motor: daqui conta o tempo parado.
    active_at: f64,
    /// O cano parou de repassar a saída da CLI (`headless_cano_surdo`): entrega desligada até trocar o processo.
    deaf: bool,
    /// Versão da CLI informada em `system/init` (ou `initialize`), usada para recursos de controle ao vivo.
    cli_version: Option<(u32,u32,u32)>,
    /// A CLI recusou `apply_flag_settings` como subtipo desconhecido nesta vida: volta ao `/effort`.
    apply_flag_settings_rejected: bool,
    /// A CLI anunciou suporte a `reload_plugins` no `initialize` (`reload_plugins_refuse_if_busy_v1`).
    reload_plugins_supported: bool,
    /// A CLI recusou `reload_plugins` como subtipo desconhecido nesta vida: cai no fallback.
    reload_plugins_rejected: bool,
    /// A CLI já comprovou entrada no turno atual (`session_state_changed: running`, atividade ou consumo):
    /// impede que um `session_state_changed: idle` atrasado do turno anterior feche um turno recém-aberto.
    turn_cli_active: bool,
    /// Comando local em voo (`/compact`, `/effort`), que precisa do `result` para `ConfirmLocalCommands`.
    local_command_active: bool,
    /// O turno anterior encerrou via `system/session_state_changed: idle` antes de chegar `result`: um
    /// `result` tardio antes de a CLI comprovar atividade no turno seguinte registra diagnóstico/usage
    /// sem encerrar turno nem duplicar `TurnStopped`/`WakeQueue`/`AuthFailed`/`UsageLimit`.
    idle_closed: Option<IdleClosed>,
    idle_compact: IdleCompact,
}

const IDLE_RESULT_WINDOW_S: f64 = 10.0;

#[derive(Clone, Copy)]
struct IdleClosed {
    closed_at: f64,
    auth_failed: bool,
    usage_limit: bool,
    had_error_reply: bool,
    had_turn_error: bool,
}

/// O que a compactação da sessão parada precisa saber do último turno visto nesta vida do processo.
#[derive(Default)]
struct IdleCompact {
    /// O `usage` veio de uma resposta desta vida, não do transcript relido: só aí o cache ainda pode estar quente.
    live: bool,
    /// Cache de 1 h no último turno que gravou cache; turno só de leitura não diz.
    one_hour: Option<bool>,
    /// Compactou desde o último uso: não há o que compactar.
    done: bool,
    /// Quando chegou o último `usage`: o prazo do cache conta da última chamada à API, não de qualquer evento.
    cache_at: f64,
    /// A compactação em curso ou feita foi a da sessão parada, não um pedido da pessoa.
    auto: bool,
    /// Já se pediu o `/compact` da parada desde o último uso: sem `compact_boundary`, não se pede de novo.
    tried: bool,
}

const ECHO_LIMIT: usize = 64;

/// Hook rápido não aparece: só o que passa disto vira rótulo.
const HOOK_SLOW_S: f64 = 3.0;
/// O mesmo teto por tipo do diário (`local_policy::UNKNOWN_PER_KIND`): cada pedido ao diário redesenha a vista.
const DIARY_PER_KIND: u32 = 30;

struct RunningHook { name:String, started:f64, shown:bool, prompt_submit:bool }

/// `id`: a linha da nota na fila; `shown`: o total que ela já mostra.
/// `blocking`: `exit 2`, o hook decidindo; bloqueio não ganha chave de ignorar, nem quando a nota é regravada.
struct HookFails { id:String, detail:String, count:u32, shown:u32, blocking:bool }

const STOP_LABEL: &str = "Um hook parou o turno";
const STOP_LABEL_S: f64 = 8.0;

/// UUID estável da mensagem de uma operação (formato v5 sobre o SHA-1 do ID): reescrever o mesmo quadro
/// depois de reiniciar mantém o eco casável.
fn echo_uuid(operation_id:&str) -> String {
    let mut bytes = sha1_smol::Sha1::from(operation_id.as_bytes()).digest().bytes();
    bytes[6] = (bytes[6] & 0x0f) | 0x50; bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex:String = bytes[..16].iter().map(|b|format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}",&hex[..8],&hex[8..12],&hex[12..16],&hex[16..20],&hex[20..32])
}

const STDERR_TAIL: usize = 10;

fn string(value:&Value) -> Option<String> { value.as_str().map(str::to_owned) }
fn clip(text:&str,max:usize) -> String {
    match text.char_indices().nth(max) { Some((at,_)) => format!("{}…",&text[..at]), None => text.to_owned() }
}
fn error(message:&str) -> RuntimeError { RuntimeError::new("claude_command",message) }
fn mode(value:&str) -> String { if value == "default" { "manual".into() } else { value.into() } }

impl ClaudeEngine {
    pub fn new(metadata:Value,generation:u64,clock:ClockSample) -> Self {
        let permission_mode = metadata["permission_mode"].as_str().map(mode);
        let previous_non_plan = string(&metadata["previous_non_plan"]);
        // A queda da vida anterior mora no arquivo da sessão (`problema: [código, detalhe]`, o formato do Python).
        let persisted = metadata["problema"].as_array().and_then(|pair|Some((pair.first()?.as_str()?.to_owned(),pair.get(1).and_then(Value::as_str).map(str::to_owned))));
        let state = StateEvent { session:metadata["name"].as_str().unwrap_or("").into(), state:"idle".into(),
            headless:true, claude_permission_mode:permission_mode.clone(),claude_previous_non_plan:previous_non_plan.clone(),
            status_line:string(&metadata["status_line"]),problema:persisted.as_ref().map(|(code,_)|code.clone()),
            problema_detalhe:persisted.as_ref().and_then(|(_,detail)|detail.clone()),..StateEvent::default() };
        let problem_persisted = persisted.is_some();
        let mut effort_intent = metadata["effort_intent"].is_object().then(||metadata["effort_intent"].clone());
        if let Some(intent) = effort_intent.as_mut() {
            if intent["status"] == "dispatching" { intent["status"] = json!("unknown"); }
        }
        let mut engine = Self { crash_reporter:None,interactions:None,generation,clock,counter:metadata["runtime_counter"].as_u64().unwrap_or(0),alive:true,transport_up:true,
            initialized:metadata["initialized"] == true,initializing:metadata["initialized"] != true,
            init_warning:None,in_progress:false,state,model:string(&metadata["model"]),effort:string(&metadata["effort"]),
            permission_mode,previous_non_plan,restore_plan:None,pending:Vec::new(),returned:BTreeSet::new(),question:None,
            waiters:BTreeMap::new(),wires:BTreeMap::new(),retired_writes:BTreeSet::new(),policies:BTreeMap::new(),last_format_request:None,format_gate:FormatGate::default(),reload_deadline:clock.monotonic_s+10.0,
            rate_limit_info:Value::Null,turn_limit:None,turn_error:None,commands:metadata.get("commands").filter(|commands|!commands.is_null()).cloned(),terminal_commands:metadata.get("terminal_commands").cloned().unwrap_or_else(||json!([])),
            preview:LiveBuffer::default(),thinking:LiveBuffer::default(),tool_input:LiveBuffer::default(),tool_name:None,tool_visible:false,
            label:None,current_tool:None,retry_label:None,hooks_running:BTreeMap::new(),hook_fails:BTreeMap::new(),stop_label:None,diary_counts:BTreeMap::new(),compacting:false,turn_start:None,label_deadline:None,tokens_closed:0,tokens_message:None,gen_start:None,
            token_chars:0,thinking_start:None,thought_s:0.0,tasks:Vec::new(),usage:metadata.get("usage").cloned().unwrap_or(Value::Null),
            context_window:metadata["context_window"].as_u64(),cost:metadata["cost"].as_f64(),effort_intent,effort_deadline:None,active_input:None,active_local:None,steer_now:None,prompt_hooks_for:None,gentle:BTreeMap::new(),slash_input:None,unknown:BTreeSet::new(),replaying:false,surface:None,stderr_tail:Vec::new(),login_refused:false,problem_persisted,subagents:BTreeMap::new(),echoes:std::collections::VecDeque::new(),background:BTreeMap::new(),active_at:clock.monotonic_s,deaf:false,cli_version:metadata["claude_code_version"].as_str().and_then(parse_cli_version),apply_flag_settings_rejected:false,reload_plugins_supported:metadata["reload_plugins_supported"] == true,reload_plugins_rejected:false,turn_cli_active:false,local_command_active:false,idle_closed:None,idle_compact:IdleCompact::default(),metadata };
        if let Some(controls) = engine.metadata["control_carry"].as_array() {
            for control in controls {
                let Ok(request_id) = serde_json::from_value::<RequestId>(control["request_id"].clone()) else { continue };
                let (Some(operation_id),Some(subtype)) = (control["operation_id"].as_str(),control["subtype"].as_str()) else { continue };
                engine.waiters.insert(request_id.clone(),Waiter { operation_id:operation_id.into(),subtype:subtype.into(),
                    payload:control["payload"].clone(),deadline:clock.monotonic_s,timed_out:true });
                engine.wires.insert(operation_id.into(),Wire { interaction:None,kind:"control".into(),request_id:Some(request_id),final_result:false,consumed:false });
            }
        }
        engine
    }

    pub fn with_crash_reporter(mut self, reporter: fn(&'static str, &str, &Value, bool)) -> Self {
        self.crash_reporter = Some(reporter);
        self
    }

    pub fn write_interaction(&self,id:&str) -> Option<&ExpectedInteraction> { self.wires.get(id)?.interaction.as_ref() }

    pub fn interaction_source(&self,expected:&ExpectedInteraction) -> Option<ExpectedInteraction> {
        let native = expected.native_id(None).ok()?;
        let request = match expected.target.kind {
            InteractionKind::Approval => self.pending.iter().find(|(id,_)|json!(id) == native).map(|(_,request)|request),
            InteractionKind::Question => self.question.as_ref().filter(|question|question["request_id"] == native),
            _ => None,
        }?;
        let (key,_) = self.interactions.as_ref()?;
        let conversation = self.metadata["session_id"].as_str()?;
        Some(ExpectedInteraction { binding:InteractionBinding { key:key.clone(),conversation:conversation.into(),generation:self.generation },
            target:native_target(expected.target.kind.clone(),conversation,&native),interaction_id:expected.interaction_id.clone(),
            semantic:request.clone(),source_revision:None })
    }

    pub fn interaction_write_error(&self,id:&str) -> Option<RuntimeError> {
        let expected = self.wires.get(id)?.interaction.as_ref()?;
        let check = || -> Result<(),RuntimeError> {
            if self.expected(&json!({"interaction_id":expected.interaction_id}))? != *expected { return Err(runtime_error(InteractionError::Changed)); }
            let native = expected.native_id(None).map_err(runtime_error)?;
            let request = match expected.target.kind {
                InteractionKind::Approval => self.pending.iter().find(|(id,_)|json!(id) == native).map(|(_,request)|request),
                InteractionKind::Question => self.question.as_ref().filter(|q|q["request_id"] == native),
                _ => None,
            }.ok_or_else(||runtime_error(InteractionError::Changed))?;
            expected.check(&expected.target,request,None).map_err(runtime_error)
        };
        check().err()
    }

    pub fn write_is_current(&self,id:&str) -> bool { !self.retired_writes.contains(id) }

    /// Liga a superfície remota dos mods. Sem ela o motor segue como antes: nenhum `ui_*` sai e um
    /// `ui_copy` recebe a resposta vazia de pedido desconhecido.
    pub fn enable_surface(&mut self,prefix:String) { self.surface = Some(Surface::new(prefix)); }

    fn surface_out(effects:&mut Vec<Effect>,out:Vec<SurfaceEffect>) {
        effects.extend(out.into_iter().map(|effect|Effect::Surface { effect }));
    }

    /// Liga a superfície ao processo: no `initialize` que a oferece e ao religar a um processo já iniciado.
    fn start_surface(&mut self,effects:&mut Vec<Effect>) {
        let now = self.clock.monotonic_s;
        if let Some(surface) = self.surface.as_mut() { let out = surface.start(now); Self::surface_out(effects,out); }
    }

    /// Pedido de um app; a resposta sai depois, como `SurfaceEffect::Reply` com o mesmo `token`. `left_s`:
    /// quanto falta para quem pediu deixar de esperar.
    pub fn mods_call(&mut self,token:u64,call:ModsCall,left_s:f64,clock:ClockSample) -> Result<Vec<Effect>,ModsError> {
        self.clock = clock;
        let surface = self.surface.as_mut().ok_or_else(missing)?;
        let mut effects = Vec::new();
        Self::surface_out(&mut effects,surface.call(token,call,clock.monotonic_s,clock.monotonic_s+left_s));
        Ok(effects)
    }

    /// A CLI passou para outra conversa: o ID dela vale daqui em diante e vai ao arquivo da sessão.
    fn follow_session_id(&mut self,event:&Value,effects:&mut Vec<Effect>) {
        let Some(sid) = event["session_id"].as_str().filter(|sid|self.metadata["session_id"].as_str() != Some(*sid)) else { return };
        let previous = self.metadata["session_id"].clone();
        if previous.is_string() { self.reset_conversation(effects); }
        self.metadata["session_id"] = json!(sid); self.metadata["cleared_from"] = previous.clone(); self.clear_streams(effects);
        effects.push(Effect::PersistClaude {operation_id:None,patch:json!({"session_id":sid,"cleared_from":previous,"permission_mode":self.permission_mode,"previous_non_plan":self.previous_non_plan})});
    }

    fn reset_conversation(&mut self,effects:&mut Vec<Effect>) {
        for (id,wire) in &mut self.wires {
            self.retired_writes.insert(id.clone());
            if !wire.final_result {
                effects.push(Effect::Reply { operation_id:id.clone(),disposition:Disposition::Unknown,
                    payload:json!({"reason":"conversation_changed"}) });
                wire.final_result = true;
            }
        }
        self.waiters.clear(); self.policies.clear(); self.last_format_request = None; self.format_gate.reset();
        self.pending.clear(); self.question = None; self.effort_intent = None; self.subagents.clear();
        self.tasks.clear(); self.background.clear(); self.clear_activity(); self.drop_turn_notices();
        // A nota ficou na conversa anterior: a nova avisa de novo.
        self.hook_fails.clear();
        self.effort_deadline = None; self.active_input = None; self.steer_now = None; self.gentle.clear(); self.restore_plan = None;
        self.in_progress = false; self.turn_cli_active = false; self.local_command_active = false; self.idle_closed = None; self.turn_start = None; self.label_deadline = None;
        self.clear_streams(effects);
    }

    pub fn view(&self) -> Value {
        let state = self.public_state();
        let current_tool = self.current_tool.as_ref().filter(|_|state.state == "working");
        json!({"public_state":state,"current_tool":current_tool,"alive":self.alive,"iniciando":self.initializing,"initialized":self.initialized,
            "in_progress":self.in_progress,"turn_started":self.turn_start,"pending":self.pending.iter().map(|(id,request)|json!({"request_id":id,"request":request})).collect::<Vec<_>>(),
            "question":self.question,"model":self.model,"effort":self.effort,"permission_mode":self.permission_mode,
            "previous_non_plan":self.previous_non_plan,"commands":self.commands,"terminal_commands":self.terminal_commands,
            "usage":self.usage,"context_window":self.context_window,"cost":self.cost,"effort_intent":self.effort_intent,
            "runtime_counter":self.counter,"conversation":self.metadata["session_id"],"deliverable":self.deliverable(),
            "subagents":self.subagents,"idle_compact_tokens":self.idle_compact_tokens(),
            "idle_compacted":self.idle_compact.auto && self.idle_compact.done,
            "reload_plugins_supported":self.supports_reload_plugins()})
    }

    pub fn input_frame(operation_id:&str,payload:&Value) -> Value {
        let content=payload.get("content").cloned().unwrap_or_else(||json!([{"type":"text","text":payload["text"]}]));
        json!({"type":"user","uuid":echo_uuid(operation_id),"session_id":"","parent_tool_use_id":null,
            "message":{"role":"user","content":content}})
    }

    fn public_state(&self) -> StateEvent {
        let mut state = self.state.clone();
        state.claude_permission_mode = self.permission_mode.clone();
        state.claude_previous_non_plan = self.previous_non_plan.clone();
        state.codex_question = self.question.as_ref().and_then(|q|q.as_object().cloned());
        state.question = None; state.options = None; state.claude_plan_pending = None;
        // Processo morto não é "Sessão encerrada": a faixa mostra o problema e o próximo prompt sobe outro.
        state.state = if !self.alive { "idle" } else if !self.pending.is_empty() || self.question.is_some() { "awaiting_input" }
            else if self.in_progress || self.initializing { "working" } else { "idle" }.into();
        let mut label = self.label.clone();
        if self.initializing && !self.in_progress { label = Some("Iniciando sessão…".into()); }
        // Hook assíncrono começado com a sessão parada pode não responder: o rótulo ficaria preso até o próximo turno.
        if let Some(hook) = self.hooks_running.values().filter(|hook|hook.shown && (self.in_progress || self.initializing))
            .min_by(|a,b|a.started.total_cmp(&b.started)) {
            label = Some(format!("Rodando hook {}…",hook.name));
        }
        if let Some(retry) = &self.retry_label { label = Some(retry.clone()); }
        state.turn_note = (self.stop_label.is_some() && !self.in_progress).then(||STOP_LABEL.into());
        if state.state == "working" {
            if let Some(start) = self.turn_start {
                let seconds = (self.clock.monotonic_s - start).max(0.0) as u64;
                let elapsed = if seconds >= 60 { format!("{}m {}s",seconds/60,seconds%60) } else { format!("{seconds}s") };
                let mut counts = vec![elapsed];
                let tokens = self.tokens_closed + self.tokens_message.unwrap_or(self.token_chars/4);
                if tokens > 0 { counts.push(if tokens >= 1000 { format!("↓ {:.1}k tokens",tokens as f64/1000.0) } else { format!("↓ {tokens} tokens") }); }
                let thought = self.thought_s + self.thinking_start.map_or(0.0,|start|(self.clock.monotonic_s-start).max(0.0));
                if thought >= 1.0 { counts.push(format!("thought for {}s",thought as u64)); }
                label = Some(format!("{} ({})",label.as_deref().unwrap_or("Trabalhando…"),counts.join(" · ")));
            }
        }
        state.label = label;
        if self.question.is_none() {
            if let Some((_,request)) = self.pending.first() {
                if request["tool_name"] == "ExitPlanMode" {
                    state.question = Some("Aprovar o plano?".into());
                    state.options = Some(vec!["Aprovar plano".into(),"Continuar planejando".into(),"Tell Claude what to change".into()]);
                    state.claude_plan_pending = json!({"plan":request["input"]["plan"].as_str().unwrap_or(""),
                        "path":request["input"]["planFilePath"].as_str(),"tool_use_id":request["tool_use_id"].as_str()}).as_object().cloned();
                } else {
                    state.question = Some(permission_text(request));
                    let mut options = vec!["Permitir".into(),"Negar".into()];
                    if request["permission_suggestions"].as_array().is_some_and(|rules|rules.iter().any(Value::is_object)) { options.push("Sempre permitir".into()); }
                    state.options = Some(options);
                }
            }
        }
        self.stamp_shown(&mut state);
        state
    }

    /// O app só responde com o ID do cartão que viu: ele sai daqui, com o mesmo alvo e conteúdo que a resposta confere.
    // ponytail: o alvo respondido não é encerrado no store; a resposta já recusa ID de pedido que saiu.
    fn stamp_shown(&self,state:&mut StateEvent) {
        let (kind,native,semantic) = if let Some(question) = &self.question {
            (InteractionKind::Question,question["request_id"].clone(),question)
        } else if let Some((id,request)) = self.pending.first() {
            (InteractionKind::Approval,json!(id),request)
        } else { return };
        let observed = (|| {
            let (key,store) = self.interactions.as_ref().ok_or(InteractionError::Unavailable)?;
            if kind == InteractionKind::Question && state.codex_question.is_none() { return Err(InteractionError::Unavailable); }
            let conversation = self.metadata["session_id"].as_str().unwrap_or("");
            let binding = InteractionBinding { key:key.clone(),conversation:conversation.into(),generation:self.generation };
            store.observe(&binding,&native_target(kind.clone(),conversation,&native),Some(semantic.clone()))?.ok_or(InteractionError::Unavailable)
        })();
        match (observed,state.codex_question.as_mut()) {
            (Ok(id),Some(form)) if kind == InteractionKind::Question => { form.insert("interaction_id".into(),json!(id)); }
            (Ok(id),_) => state.interaction_id = Some(id),
            // Sem ID a resposta seria recusada: o cartão não pode parecer respondível.
            (Err(error),_) => {
                crate::protocol::mark_unidentified(state,error);
                state.options = None; state.codex_question = None; state.claude_plan_pending = None; state.interaction_id = None;
            }
        }
    }

    fn reload_plugins_in_flight(&self) -> bool {
        self.waiters.values().any(|waiter| !waiter.timed_out && waiter.subtype == "reload_plugins")
    }

    pub fn deliverable(&self) -> bool { self.alive && self.transport_up && self.initialized && !self.initializing && !self.in_progress
        && self.pending.is_empty() && self.question.is_none() && self.active_input.is_none() && !self.reload_plugins_in_flight() }

    /// O `conversation` da vista, para quem só precisa dele.
    pub fn conversation(&self) -> &str { self.metadata["session_id"].as_str().unwrap_or("") }

    pub fn forget_policy(&mut self,request_id:&RequestId) {
        // Pedido de status que falhou não pode barrar o próximo igual.
        if self.policies.remove(request_id).as_deref() == Some("format_status") { self.format_gate.reset(); }
    }

    pub fn queue_problem(&mut self,detail:Option<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        if hangar_runtime_queue::queue_problem(&mut self.state,detail) { self.changed(&mut effects,false); }
        effects
    }

    fn policy(&mut self, kind:&str,payload:Value,effects:&mut Vec<Effect>) {
        self.counter += 1;
        let request_id = RequestId::String(format!("policy:{}:{}",self.generation,self.counter));
        if kind == "format_status" { self.last_format_request = Some(request_id.clone()); }
        self.policies.insert(request_id.clone(),kind.into());
        effects.push(Effect::Policy { kind:kind.into(),request_id,payload });
    }

    /// Problema que vem de fora do motor; o próximo turno bem-sucedido o apaga, como os dele.
    pub fn set_problem(&mut self,code:&str,detail:Option<String>) -> Vec<Effect> {
        self.state.problema = Some(code.into());
        self.state.problema_detalhe = detail.map(|detail|detail.chars().take(300).collect());
        let mut effects = Vec::new();
        self.changed(&mut effects,false);
        effects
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

    fn finish_active_input(&mut self, effects: &mut Vec<Effect>) {
        let Some(id) = self.active_input.take() else { return };
        if let Some(wire) = self.wires.get_mut(&id) {
            if wire.final_result {
                // Operação já fechada no diário pelo WriteAck: marca apenas consumo se ainda não confirmou,
                // sem disparar um segundo Action::Finish (que falharia se a fila já tiver podado a operação).
                effects.push(Effect::InputConsumed { operation_id: id });
                return;
            }
            wire.final_result = true;
        }
        effects.push(Effect::Reply { operation_id: id, disposition: Disposition::Accepted, payload: json!({"consumed": true}) });
    }

    /// O transcript provou o fim do turno que o cano não repassou (`result` perdido): o turno sai da vista, sem
    /// resposta inventada (a CLI já a gravou), e daqui em diante o fim de cada turno desta vida vem do transcript.
    pub fn transcript_turn_end(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.deaf = true; self.steer_now = None; self.gentle.clear();
        self.in_progress = false; self.turn_start = None; self.label_deadline = None; self.clear_activity();
        self.end_turn_notices(&mut effects);
        self.pending.clear(); self.question = None;
        self.finish_active_input(&mut effects);
        self.clear_streams(&mut effects);
        self.changed(&mut effects,false);
        // Como no `result`: o esforço preparado sai antes da fila.
        if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") { self.dispatch_effort(&mut effects); }
        else { effects.push(Effect::WakeQueue); }
        effects
    }

    /// A saída do cano já foi dada como perdida nesta vida: o fim do turno vem do transcript, sem prazo.
    pub fn deaf(&self) -> bool { self.deaf }
    pub fn active_input(&self) -> Option<&str> { self.active_input.as_deref() }
    /// Turno aberto com o processo vivo e o socket de pé: o que a vigília do transcript confere.
    pub fn turn_watch(&self) -> bool { self.in_progress && self.alive && self.transport_up }

    /// Linha da CLI chegou pelo cano: ele lê o stdout, e o fim do turno volta a ser o `result` (com o prazo de antes).
    pub fn heard(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        if std::mem::take(&mut self.deaf) { self.changed(&mut effects,false); }
        effects
    }

    /// Só o socket com o cano caiu; o processo segue. A fila deixa de entregar e o que não saiu volta
    /// como não escrito; o que pode ter saído (`handed`) fica incerto e a conferência pelo transcript decide.
    pub fn transport_lost(&mut self,handed:&BTreeSet<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.transport_up = false; self.steer_now = None; self.gentle.clear();
        let open:Vec<String> = self.wires.iter().filter(|(_,wire)|!wire.final_result).map(|(id,_)|id.clone()).collect();
        for operation_id in open {
            if handed.contains(&operation_id) { self.uncertain_wire(operation_id,&mut effects); }
            else { self.on_ack(operation_id,WriteOutcome::NotWritten,&mut effects); }
        }
        self.changed(&mut effects,false);
        effects
    }

    /// Socket novo ao MESMO processo: o que só existia na conexão anterior sai e o retrato do cano repõe
    /// turno, perguntas e prévia, como na subida do servidor.
    pub fn reattach(&mut self,snapshot:CanoSnapshot) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        // O que podia ter saído já ficou incerto na queda: o que segue aberto nasceu com o socket fora e não saiu.
        let open:Vec<String> = self.wires.iter().filter(|(_,wire)|!wire.final_result).map(|(id,_)|id.clone()).collect();
        for operation_id in open { self.on_ack(operation_id,WriteOutcome::NotWritten,&mut effects); }
        self.waiters.clear();
        self.transport_up = true;
        self.in_progress = false; self.turn_cli_active = false; self.local_command_active = false; self.idle_closed = None; self.turn_start = None; self.label_deadline = None; self.active_input = None; self.steer_now = None;
        self.gentle.clear();
        self.drop_turn_notices();
        self.pending.clear(); self.returned.clear(); self.question = None; self.clear_streams(&mut effects);
        effects.extend(self.hydrate(snapshot)?);
        Ok(effects)
    }

    fn uncertain_wire(&mut self,operation_id:String,effects:&mut Vec<Effect>) {
        if let Some(wire) = self.wires.get_mut(&operation_id) { wire.final_result = true; }
        if self.active_input.as_deref() == Some(operation_id.as_str()) {
            self.active_input = None; self.in_progress = false; self.turn_start = None; self.label_deadline = None;
        }
        effects.push(Effect::Reply { operation_id,disposition:Disposition::Unknown,
            payload:json!({"error":"a conexão com o cano caiu","transport_lost":true}) });
    }

    fn changed(&mut self,effects:&mut Vec<Effect>,format:bool) {
        // A faixa recebe `isWorking`: começo e fim de turno pedem um desenho novo dela.
        let (now,working) = (self.clock.monotonic_s,self.in_progress);
        if let Some(surface) = self.surface.as_mut() { surface.set_working(working,now); }
        effects.push(Effect::StateChanged);
        if !format { return; }
        let payload = json!({"model":self.model,"effort":self.effort,"usage":self.usage,
            "context_window":self.context_window,"cost":self.cost,"rate_limit_info":self.rate_limit_info});
        if self.format_gate.due(&payload,self.clock.monotonic_s) { self.policy("format_status",payload,effects); }
    }

    fn publish(&self,channel:&str,text:String,effects:&mut Vec<Effect>) {
        effects.push(Effect::Publish { channel:channel.into(),data:json!({"session":self.state.session,
            "text":text,"md":true,"full":true,"vivo":true}) });
    }

    fn publish_end(&self,channel:&str,ended:String,effects:&mut Vec<Effect>) {
        effects.push(Effect::Publish { channel:channel.into(),data:ended_payload(&self.state.session,ended) });
    }

    fn clear_streams(&mut self,effects:&mut Vec<Effect>) {
        if let Some(text) = self.preview.clear() { self.publish("preview",text,effects); }
        if let Some(text) = self.thinking.clear() { self.publish("thinking",text,effects); }
        self.clear_tool(effects);
        self.tool_name = None;
    }

    fn clear_tool(&mut self,effects:&mut Vec<Effect>) {
        self.tool_input.clear();
        if std::mem::take(&mut self.tool_visible) { self.publish("tool",String::new(),effects); }
    }

    fn start_turn(&mut self) {
        self.in_progress = true; self.turn_cli_active = false; self.local_command_active = false; self.turn_start = Some(self.clock.monotonic_s); self.stop_label = None;
        self.label_deadline = Some(self.clock.monotonic_s+1.0); self.tokens_closed = 0; self.tokens_message = None;
        self.token_chars = 0; self.thinking_start = None; self.thought_s = 0.0; self.compacting = false;
        // Hook já lento antes do turno começou com a sessão parada (assíncrono que talvez nunca responda).
        self.hooks_running.retain(|_,hook|!hook.shown);
        self.returned.clear();
    }

    /// Novo turno da pessoa limpa o erro do turno anterior (em memória e no sidecar), sem esperar o próximo `result`.
    fn clear_turn_error(&mut self, effects: &mut Vec<Effect>) {
        if self.state.problema.as_deref() == Some("headless_turno_erro") {
            self.state.problema = None;
            self.state.problema_detalhe = None;
            if std::mem::take(&mut self.problem_persisted) {
                effects.push(Effect::PersistClaude { operation_id: None, patch: json!({"problema": null}) });
            }
        }
    }

    /// Aceite antecipado pelo stream da CLI (`command_lifecycle` ou `hook_started` de `UserPromptSubmit`), uma vez por operação.
    fn mark_input_consumed(&mut self, operation_id: &str, effects: &mut Vec<Effect>) {
        let Some(wire) = self.wires.get_mut(operation_id) else { return };
        if wire.kind != "input" || wire.consumed { return; }
        wire.consumed = true;
        effects.push(Effect::InputConsumed { operation_id: operation_id.to_owned() });
    }

    fn control(&mut self,operation_id:String,subtype:&str,payload:Value,effects:&mut Vec<Effect>) {
        self.counter += 1;
        let request_id = RequestId::String(format!("hangar:{}:{}",self.generation,self.counter));
        let mut request = payload.as_object().cloned().unwrap_or_default();
        request.insert("subtype".into(),json!(subtype));
        self.waiters.insert(request_id.clone(),Waiter { operation_id:operation_id.clone(),subtype:subtype.into(),
            payload:payload.clone(),deadline:self.clock.monotonic_s + if subtype == "initialize" { 180.0 } else { 15.0 },timed_out:false });
        self.wires.insert(operation_id.clone(),Wire { interaction:None,kind:"control".into(),request_id:Some(request_id.clone()),final_result:false,consumed:false });
        effects.push(Effect::Write { frame:json!({"type":"control_request","request_id":request_id,"request":request}),operation_id:Some(operation_id) });
    }

    pub fn restore_control(&mut self,operation_id:String,frame:&Value) {
        if frame["type"] != "control_request" {
            let kind = match frame["type"].as_str() {
                Some("control_response")=>"recovered_answer",
                Some("user") if self.effort_intent.as_ref().is_some_and(|intent|
                    operation_id == format!("{}:effort",intent["operation_id"].as_str().unwrap_or("")))=>"effort",
                Some("user")=>"input",
                _=>return,
            };
            if kind == "input" && frame["uuid"].is_string() { self.expect_echo(&operation_id); }
            self.wires.insert(operation_id,Wire { interaction:None,kind:kind.into(),request_id:None,final_result:false,consumed:false });
            return;
        }
        let (Ok(request_id),Some(subtype)) = (serde_json::from_value::<RequestId>(frame["request_id"].clone()),frame["request"]["subtype"].as_str()) else { return };
        if self.waiters.contains_key(&request_id) { return; }
        let mut payload = frame["request"].clone();
        if let Some(fields) = payload.as_object_mut() { fields.remove("subtype"); }
        self.waiters.insert(request_id.clone(),Waiter { operation_id:operation_id.clone(),subtype:subtype.into(),payload,
            deadline:self.clock.monotonic_s,timed_out:true });
        self.wires.insert(operation_id,Wire { interaction:None,kind:"control".into(),request_id:Some(request_id),final_result:false,consumed:false });
    }

    fn expect_echo(&mut self,operation_id:&str) {
        let uuid = echo_uuid(operation_id);
        if !self.echoes.iter().any(|(known,_)|*known == uuid) {
            if self.echoes.len() >= ECHO_LIMIT { self.echoes.pop_front(); }
            self.echoes.push_back((uuid,operation_id.into()));
        }
    }

    /// Resposta que o motor dá sozinho: cada uma com ID próprio, senão a segunda é recusada no despacho e a CLI espera.
    fn server_answer_id(&mut self) -> String {
        self.counter += 1;
        format!("server:{}:{}",self.generation,self.counter)
    }

    fn answer(&mut self,operation_id:String,request_id:RequestId,body:Value,effects:&mut Vec<Effect>) {
        self.wires.insert(operation_id.clone(),Wire { interaction:None,kind:"answer".into(),request_id:Some(request_id.clone()),final_result:false,consumed:false });
        effects.push(Effect::Write { frame:json!({"type":"control_response","response":{
            "subtype":"success","request_id":request_id,"response":body}}),operation_id:Some(operation_id) });
    }

    pub fn start_initialize(&mut self,operation_id:String) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        self.initialized = false; self.initializing = true;
        self.init_warning = Some(self.clock.monotonic_s+60.0);
        self.control(operation_id,"initialize",json!({}),&mut effects);
        self.changed(&mut effects,true);
        Ok(effects)
    }

    pub fn hydrate(&mut self,snapshot:CanoSnapshot) -> Result<Vec<Effect>,RuntimeError> {
        let mut effects = Vec::new();
        self.alive = snapshot.saiu.is_none();
        self.stderr_tail = snapshot.stderr_tail.iter().rev().take(STDERR_TAIL).rev().cloned().collect();
        self.replaying = true;
        let replayed:Result<(),RuntimeError> = snapshot.init.iter().chain(snapshot.rate_limit.iter()).try_for_each(|raw|{
            effects.extend(self.apply(EngineInput::Line(serde_json::from_str(raw).map_err(|_|error("snapshot inválido"))?),self.clock)?);
            Ok(())
        });
        self.replaying = false;
        replayed?;
        if snapshot.aberto { self.start_turn(); self.turn_cli_active = true; }
        for raw in snapshot.pendentes {
            effects.extend(self.apply(EngineInput::Line(serde_json::from_str(&raw).map_err(|_|error("pedido pendente inválido"))?),self.clock)?);
        }
        let prefix = &snapshot.inflight["claude"];
        if prefix["complete"] == false { self.preview.block(); self.thinking.block(); self.tool_input.block(); }
        else {
            if let Some(text) = self.preview.append(prefix["text"].as_str().unwrap_or(""),self.clock.monotonic_s) { self.publish("preview",text,&mut effects); }
            if let Some(text) = self.thinking.append(prefix["thinking"].as_str().unwrap_or(""),self.clock.monotonic_s) { self.publish("thinking",text,&mut effects); }
            self.tool_name = string(&prefix["tool"]["name"]);
            if let Some(text) = self.tool_input.append(prefix["tool"]["input"].as_str().unwrap_or(""),self.clock.monotonic_s) { self.publish_tool(text,&mut effects); }
        }
        if let Some(raw) = snapshot.ultimo_result {
            let result:Value = serde_json::from_str(&raw).map_err(|_|error("resultado do snapshot inválido"))?;
            self.apply_usage(&result,&mut effects);
        }
        self.changed(&mut effects,true);
        if self.usage.is_null() { self.policy("last_usage",json!({}),&mut effects); }
        self.policy("reload_stamp",json!({}),&mut effects);
        // Religado a um processo já iniciado (Rust reiniciado ou reconexão ao cano): liga de novo; o
        // `ui_attach` repetido é aceito e reenvia o rol (E3). Processo velho sem a capacidade recusa,
        // e a superfície desliga sem mais pedidos.
        // Só com o processo vivo (A15): com `saiu` no retrato, o `ui_attach` iria a um processo morto e
        // venceria em 15 s.
        if self.initialized && self.alive { self.start_surface(&mut effects); }
        Ok(effects)
    }

    pub fn advance_generation(&mut self,generation:u64)->Result<(),RuntimeError> {
        if self.generation.checked_add(1)!=Some(generation) {return Err(error("geração da conversa mudou"));}
        self.generation=generation;
        self.bind_interactions(self.metadata["session_id"].as_str().unwrap_or(""))
    }
    pub fn set_interactions(&mut self,key:String,store:Arc<InteractionStore>) -> Result<(),RuntimeError> {
        self.interactions = Some((key,store));
        self.bind_interactions(self.metadata["session_id"].as_str().unwrap_or(""))
    }

    fn bind_interactions(&self,conversation:&str) -> Result<(),RuntimeError> {
        if !conversation.is_empty() && let Some((key,store)) = &self.interactions {
            store.bind(&InteractionBinding { key:key.clone(),conversation:conversation.into(),generation:self.generation }).map_err(runtime_error)?;
        }
        Ok(())
    }

    fn expected(&self,payload:&Value) -> Result<ExpectedInteraction,RuntimeError> {
        let supplied = payload["interaction_id"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Missing))?;
        let (key,store) = self.interactions.as_ref().ok_or_else(||runtime_error(InteractionError::Unavailable))?;
        let conversation = self.metadata["session_id"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Unavailable))?;
        store.expected(&InteractionBinding { key:key.clone(),conversation:conversation.into(),generation:self.generation },Some(supplied)).map_err(runtime_error)
    }

    pub fn command(&mut self,command:RuntimeCommand,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        // O `/compact` da sessão parada reconfere aqui, na mesma vez do ator: o que chegou depois da vista cancela.
        if command.kind == OperationKind::Compact && let Some(after) = command.payload.get("idle_after_s") {
            let after = after.as_f64().ok_or_else(||error("idle_after_s precisa ser número"))?;
            if self.idle_compact_age(clock.monotonic_s).is_none_or(|age|age < after) {
                return Err(RuntimeError::new("idle_compact_stale","a sessão saiu da parada antes do /compact"));
            }
        }
        self.clock = clock;
        self.active_at = clock.monotonic_s;
        if !self.alive {
            // A queda levou os pedidos em aberto: responder a um deles é responder a algo que já não existe (409).
            if matches!(command.kind,OperationKind::Select | OperationKind::AnswerQuestions | OperationKind::SkipQuestion) {
                return Err(runtime_error(InteractionError::Changed));
            }
            return Err(error("processo não está vivo"));
        }
        let mut effects = Vec::new();
        let operation_id = command.operation_id;
        let payload = command.payload;
        match command.kind {
            OperationKind::Input | OperationKind::Steer => {
                if command.kind == OperationKind::Input && !self.deliverable() {
                    return Ok(vec![Effect::Reply { operation_id,disposition:Disposition::Deferred,payload:json!({}) }]);
                }
                if command.kind == OperationKind::Steer {
                    if !self.transport_up || !self.initialized || self.initializing {
                        return Ok(vec![Effect::Reply { operation_id,disposition:Disposition::Rejected,
                            payload:json!({"code":"steer_not_ready","error":"sessão não está pronta para orientar"}) }]);
                    }
                    if !self.pending.is_empty() || self.question.is_some() {
                        return Ok(vec![Effect::Reply { operation_id,disposition:Disposition::Rejected,
                            payload:json!({"code":"steer_question_open","error":"Responda a permissão ou pergunta pendente antes de orientar"}) }]);
                    }
                }
                let text = payload["text"].as_str().ok_or_else(||error("mensagem sem texto"))?;
                if text.trim_start().starts_with('/') { self.slash_input = Some(text.trim().to_owned()); }
                self.wires.insert(operation_id.clone(),Wire { interaction:None,kind:"input".into(),request_id:None,final_result:false,consumed:false });
                // Só o Orientar do botão corta o turno, como o ctrl+x ctrl+s; recado com `steer:true` espera a ferramenta acabar.
                // Durante compactação ativa, `priority: "now"` abortaria e reiniciaria o `/compact`;
                // `priority: "next"` encaixa a mensagem logo após o resumo.
                let next_after_compact = command.kind == OperationKind::Steer
                    && payload["now"] == true
                    && self.in_progress
                    && self.compacting
                    && self.cli_version.is_some_and(|v| v >= (2, 1, 339));
                let cut = command.kind == OperationKind::Steer
                    && payload["now"] == true
                    && self.in_progress
                    && self.steer_now.is_none()
                    && !next_after_compact;
                // Só a escrita no meio do turno sem corte e fora do `priority: "next"` da compactação fica em `gentle`.
                let held = (command.kind == OperationKind::Steer && !cut && !next_after_compact && self.in_progress)
                    .then(||payload["entry_id"].as_str().map(str::to_owned)).flatten();
                if !self.in_progress {
                    self.active_input = Some(operation_id.clone());
                    self.start_turn();
                    self.clear_turn_error(&mut effects);
                }
                self.expect_echo(&operation_id);
                let mut frame=Self::input_frame(&operation_id,&payload);
                if cut { frame["priority"]=json!("now"); self.steer_now = Some(operation_id.clone()); }
                else if next_after_compact { frame["priority"]=json!("next"); }
                if let Some(entry) = held { self.gentle.insert(entry,operation_id.clone()); }
                effects.push(Effect::Write { operation_id:Some(operation_id),frame });
            }
            OperationKind::SteerWritten => {
                let refuse = |code:&str| Ok(vec![Effect::Reply { operation_id:operation_id.clone(),disposition:Disposition::Rejected,payload:json!({"code":code}) }]);
                let Some(entry) = payload["entry_id"].as_str() else { return Err(error("entry_id não informado")) };
                let Some(written) = self.gentle.get(entry).cloned() else { return refuse("steer_not_pending") };
                if !self.in_progress { return refuse("steer_no_turn"); }
                if !self.pending.is_empty() || self.question.is_some() { return refuse("steer_question_open"); }
                // Só o corte de outra guardada leva esta junto; o do Orientar responde por si.
                if let Some(cutting) = &self.steer_now {
                    return refuse(if self.gentle.values().any(|id|id == cutting) { "steer_in_flight" } else { "steer_busy" });
                }
                // Ela continua em `gentle` até o `started`/`cancelled` dela: corte não escrito ou recusado deixa
                // o "Enviar agora" valer de novo.
                // A mensagem já está na CLI: o corte só tira a espera pela pausa, e ela vira o turno seguinte como no Orientar.
                self.steer_now = Some(written);
                self.control(operation_id.clone(),"interrupt",json!({}),&mut effects);
                if let Some(wire) = self.wires.get_mut(&operation_id) { wire.kind = "steer_written".into(); }
                self.clear_streams(&mut effects);
            }
            OperationKind::Interrupt => {
                // Sem turno não há o que interromper: dizer isso, e não fingir um Parar que aconteceu.
                if !self.in_progress && self.pending.is_empty() && self.question.is_none() {
                    return Ok(vec![Effect::Reply { operation_id,disposition:Disposition::Accepted,payload:json!({"interrupted":false}) }]);
                }
                let mut requests:Vec<_> = self.pending.iter().map(|(id,_)|id.clone()).collect();
                if let Some(question) = &self.question {
                    requests.push(serde_json::from_value(question["request_id"].clone()).map_err(|_|error("ID da pergunta inválido"))?);
                }
                for (index,id) in requests.into_iter().enumerate() {
                    self.answer(format!("{operation_id}:deny:{index}"),id,json!({"behavior":"deny","message":"Interrompido pelo usuário."}),&mut effects);
                }
                self.restore_plan = None; self.steer_now = None;
                self.control(operation_id.clone(),"interrupt",json!({}),&mut effects);
                // O Parar vale quando chega ao stdin (como no Python): esperar a resposta da CLI virava incerto.
                if let Some(wire) = self.wires.get_mut(&operation_id) { wire.kind = "interrupt".into(); }
                self.clear_streams(&mut effects);
            }
            OperationKind::Select => {
                let expected = self.expected(&payload)?;
                let (id,request) = self.pending.iter().find(|(id,_)|native_target(InteractionKind::Approval,&expected.binding.conversation,&json!(id)) == expected.target)
                    .cloned().ok_or_else(||runtime_error(InteractionError::Changed))?;
                expected.check(&native_target(InteractionKind::Approval,&expected.binding.conversation,&json!(id)),&request,None).map_err(runtime_error)?;
                if self.wires.values().any(|wire|wire.kind == "answer" && wire.request_id.as_ref() == Some(&id) && !wire.final_result) { return Err(runtime_error(InteractionError::Changed)); }
                let option = payload["option"].as_u64().filter(|n| (1..=3).contains(n)).ok_or_else(||error("opção inválida"))?;
                let suggestions:Vec<_> = request["permission_suggestions"].as_array().map(|rules|rules.iter().filter(|v|v.is_object()).cloned().collect()).unwrap_or_default();
                let is_plan = request["tool_name"] == "ExitPlanMode";
                let feedback = payload["text"].as_str().map(str::trim).filter(|t|!t.is_empty());
                // Em `ExitPlanMode`, opção 2 ou 3 recusa o plano (com eventual texto de ajuste), nunca aprova.
                let allow = option == 1 || (!is_plan && option == 3 && !suggestions.is_empty());
                let mut body = if allow {
                    json!({"behavior":"allow","updatedInput":request.get("input").cloned().unwrap_or_else(||json!({}))})
                } else {
                    let message = if is_plan {
                        match feedback {
                            Some(text) => format!("O usuário não aprovou o plano e pediu ajustes: {text}"),
                            None => "O usuário não aprovou o plano. Continue no modo plano e aguarde as instruções dele.".into(),
                        }
                    } else {
                        "Usuário recusou.".into()
                    };
                    json!({"behavior":"deny","message":message})
                };
                if option == 3 && allow { body["updatedPermissions"] = json!(suggestions); }
                if is_plan && allow {
                    self.restore_plan = self.previous_non_plan.as_ref().filter(|mode|mode.as_str() != "manual")
                        .map(|mode|(mode.clone(),operation_id.clone()));
                }
                self.answer(operation_id.clone(),id,body,&mut effects);
                self.wires.get_mut(&operation_id).unwrap().interaction = Some(expected);
            }
            OperationKind::AnswerQuestions | OperationKind::SkipQuestion => {
                let expected = self.expected(&payload)?;
                let question = self.question.as_ref().ok_or_else(||runtime_error(InteractionError::Changed))?;
                let request_id:RequestId = serde_json::from_value(expected.native_id(payload.get("request_id")).map_err(runtime_error)?)
                    .map_err(|_|runtime_error(InteractionError::Changed))?;
                expected.check(&native_target(InteractionKind::Question,&expected.binding.conversation,&json!(request_id)),question,None).map_err(runtime_error)?;
                if self.wires.values().any(|wire|wire.kind == "answer" && wire.request_id.as_ref() == Some(&request_id) && !wire.final_result) { return Err(runtime_error(InteractionError::Changed)); }
                let body = if command.kind == OperationKind::SkipQuestion { json!({"behavior":"deny","message":"O usuário prefere conversar antes de responder."}) }
                    else { answer_body(question,&payload["answers"])? };
                self.answer(operation_id.clone(),request_id,body,&mut effects);
                self.wires.get_mut(&operation_id).unwrap().interaction = Some(expected);
            }
            OperationKind::SetPermissionMode => {
                let requested = payload["mode"].as_str().ok_or_else(||error("modo não informado"))?;
                self.control(operation_id,"set_permission_mode",json!({"mode":requested}),&mut effects);
            }
            OperationKind::SetModel | OperationKind::SetEffort => {
                if let Some(model) = payload["model"].as_str().filter(|m|!m.is_empty()) {
                    self.control(operation_id.clone(),"set_model",json!({"model":model}),&mut effects);
                    if let Some(waiter) = self.waiters.values_mut().find(|waiter|waiter.operation_id == operation_id) {
                        waiter.payload = payload.clone();
                    }
                } else { self.request_effort(operation_id,&payload,&mut effects)?; }
            }
            OperationKind::ListModels => self.control(operation_id,"list_models",json!({}),&mut effects),
            OperationKind::Compact => {
                if !self.deliverable() { return Err(error("aguarde a sessão ficar ociosa")); }
                self.idle_compact.auto = payload.get("idle_after_s").is_some();
                self.idle_compact.tried |= self.idle_compact.auto;
                self.local_command(operation_id,"/compact",&mut effects);
            }
            OperationKind::StopTask => {
                let task_id = payload["task_id"].as_str().filter(|id|!id.is_empty()).ok_or_else(||error("task_id não informado"))?;
                self.control(operation_id.clone(),"stop_task",json!({"task_id":task_id}),&mut effects);
                // O `success` da CLI não prova a parada (id inventado também o recebe): responde na escrita.
                if let Some(wire) = self.wires.get_mut(&operation_id) { wire.kind = "stop_task".into(); }
            }
            OperationKind::ReloadPlugins => {
                if !self.supports_reload_plugins() {
                    return Ok(vec![Effect::Reply {
                        operation_id,
                        disposition: Disposition::Rejected,
                        payload: json!({"code":"reload_plugins_unsupported","error":"CLI não anuncia suporte a reload_plugins ao vivo"}),
                    }]);
                }
                if !self.deliverable() {
                    return Ok(vec![Effect::Reply {
                        operation_id,
                        disposition: Disposition::Deferred,
                        payload: json!({"code":"reload_plugins_busy","error":"a sessão está ocupada para recarregar plugins ao vivo"}),
                    }]);
                }
                self.control(operation_id.clone(), "reload_plugins", json!({"refuse_if_busy": true}), &mut effects);
                if let Some(waiter) = self.waiters.values_mut().find(|waiter| waiter.operation_id == operation_id) {
                    waiter.payload = payload;
                }
            }
            _ => return Err(error("operação exige a barreira de lifecycle ou não é suportada pelo Claude")),
        }
        self.changed(&mut effects,true);
        Ok(effects)
    }

    fn local_command(&mut self,operation_id:String,text:&str,effects:&mut Vec<Effect>) {
        self.wires.insert(operation_id.clone(),Wire { interaction:None,kind:if text.starts_with("/effort ") { "effort" } else { "local" }.into(),request_id:None,final_result:false,consumed:false });
        self.start_turn();
        self.local_command_active = true;
        self.active_local = Some(operation_id.clone());
        effects.push(Effect::Write { operation_id:Some(operation_id),frame:json!({"type":"user","session_id":"","parent_tool_use_id":null,
            "message":{"role":"user","content":[{"type":"text","text":text}]}}) });
    }

    fn supports_apply_flag_settings(&self) -> bool {
        self.initialized
            && self.transport_up
            && !self.apply_flag_settings_rejected
            && self.cli_version.is_some_and(|v| v >= (2, 1, 50))
    }

    fn supports_reload_plugins(&self) -> bool {
        self.initialized
            && self.transport_up
            && self.reload_plugins_supported
            && !self.reload_plugins_rejected
    }

    /// Ao encerrar `reload_plugins`, retoma um `/effort` legado preparado antes de soltar a fila,
    /// mas só quando a sessão voltou a ficar entregável.
    fn wake_after_reload_plugins(&mut self, effects: &mut Vec<Effect>) {
        if self.effort_intent.as_ref().is_some_and(|intent| intent["status"] == "prepared") && self.deliverable() {
            self.dispatch_effort(effects);
        } else {
            effects.push(Effect::WakeQueue);
        }
    }

    fn request_effort(&mut self,operation_id:String,payload:&Value,effects:&mut Vec<Effect>) -> Result<(),RuntimeError> {
        let effort = payload["effort"].as_str().filter(|s|!s.is_empty()).ok_or_else(||error("esforço não informado"))?;
        if self.effort.as_deref() == Some(effort) {
            if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") {
                self.effort_intent = None;
                self.effort_deadline = None;
            }
            effects.push(Effect::Reply { operation_id,disposition:Disposition::Accepted,payload:json!({"applied":true}) });
            return Ok(());
        }
        if self.supports_apply_flag_settings() {
            // O `/effort` antigo ainda não enviado sairia no fim do turno e venceria o valor pedido agora.
            if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") {
                self.effort_intent = None;
                self.effort_deadline = None;
            }
            self.control(operation_id,"apply_flag_settings",json!({"settings":{"effortLevel":effort}}),effects);
            return Ok(());
        }
        self.request_effort_legacy(operation_id,effort,effects);
        Ok(())
    }

    fn request_effort_legacy(&mut self,operation_id:String,effort:&str,effects:&mut Vec<Effect>) {
        self.effort_intent = Some(json!({"operation_id":operation_id,"value":effort,"status":"prepared"}));
        if self.deliverable() { self.dispatch_effort(effects); }
        else { effects.push(Effect::Reply { operation_id,disposition:Disposition::Deferred,payload:json!({"applied":false}) }); }
    }

    fn dispatch_effort(&mut self,effects:&mut Vec<Effect>) {
        let Some(intent) = self.effort_intent.as_mut() else { return };
        if intent["status"] != "prepared" { return; }
        intent["status"] = json!("dispatching");
        self.effort_deadline = Some(self.clock.monotonic_s+15.0);
        let id = format!("{}:effort",intent["operation_id"].as_str().unwrap_or(""));
        let text = format!("/effort {}",intent["value"].as_str().unwrap_or(""));
        effects.push(Effect::StateChanged);
        self.local_command(id,&text,effects);
    }

    pub fn apply(&mut self,input:EngineInput,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        let mut effects = Vec::new();
        match input {
            EngineInput::Line(event) => {
                // Batimento e stderr do cano chegam com a sessão parada: não são atividade (o Python também os ignorava).
                if !matches!(event["type"].as_str(),Some("keep_alive" | "cano_stderr")) { self.active_at = clock.monotonic_s; }
                self.on_line(event,&mut effects)?
            },
            EngineInput::WriteAck { operation_id,outcome } => self.on_ack(operation_id,outcome,&mut effects),
            EngineInput::Tick => self.on_tick(&mut effects),
            EngineInput::PolicyResult { request_id,payload } => {
                if let Some(kind) = self.policies.remove(&request_id) {
                    if kind == "format_status" && self.last_format_request.as_ref() != Some(&request_id) { return Ok(effects); }
                    match kind.as_str() {
                        "format_status" => {
                            self.state.status_line = string(&payload["status_line"]);
                            if payload.get("limit_reset").is_some() { self.state.limit_reset = string(&payload["limit_reset"]); }
                        }
                        "reload_stamp" => self.state.recarregar_motivo = string(&payload["reason"]),
                        "last_usage" => {
                            if self.usage.is_null() && payload["usage"].is_object() { self.usage = payload["usage"].clone(); }
                            self.changed(&mut effects,true);
                            return Ok(effects);
                        }
                        _ => {},
                    }
                    self.changed(&mut effects,false);
                }
            }
        }
        Ok(effects)
    }

    fn on_ack(&mut self,operation_id:String,outcome:WriteOutcome,effects:&mut Vec<Effect>) {
        let Some(wire) = self.wires.get_mut(&operation_id) else { return };
        if wire.final_result { return; }
        if wire.kind == "control" && outcome == WriteOutcome::Written { return; }
        if wire.kind == "effort" && outcome == WriteOutcome::Written { return; }
        let kind = wire.kind.clone();
        let request_id = wire.request_id.clone();
        let proven = wire.consumed;
        if matches!(kind.as_str(),"interrupt" | "stop_task" | "steer_written") && let Some(id) = &request_id { self.waiters.remove(id); }
        // Controle que nem saiu ao cano não pode deixar `deliverable()` travado esperando resposta.
        let mut wake_reload = false;
        if kind == "control" && outcome != WriteOutcome::Written && let Some(id) = &request_id
            && self.waiters.get(id).is_some_and(|w| w.subtype == "reload_plugins")
        {
            self.waiters.remove(id);
            wake_reload = true;
        }
        // O corte não saiu: nenhum `result` vai ser de corte.
        if kind == "steer_written" && outcome != WriteOutcome::Written { self.steer_now = None; }
        let disposition = match outcome { WriteOutcome::Written => Disposition::Accepted,
            WriteOutcome::NotWritten => Disposition::Rejected,WriteOutcome::Unknown => Disposition::Unknown };
        wire.final_result = outcome != WriteOutcome::Unknown;
        let interaction = wire.interaction.clone();
        if wake_reload { self.wake_after_reload_plugins(effects); }
        if kind == "answer" && outcome == WriteOutcome::Written {
            self.pending.retain(|(id,request)|Some(id) != request_id.as_ref()
                || interaction.as_ref().is_some_and(|expected|expected.target.kind != InteractionKind::Approval || expected.semantic != *request));
            if self.question.as_ref().is_some_and(|question|
                serde_json::from_value::<RequestId>(question["request_id"].clone()).ok() == request_id
                    && interaction.as_ref().is_none_or(|expected|expected.target.kind == InteractionKind::Question && expected.semantic == *question)) {
                self.question = None;
            }
        }
        if outcome != WriteOutcome::Written && self.steer_now.as_deref() == Some(operation_id.as_str()) { self.steer_now = None; }
        // Escrita não entregue nunca entrou na CLI: tira de `gentle` para não disparar `interrupt` fantasma nem `RecheckInputs`.
        if outcome == WriteOutcome::NotWritten { self.gentle.retain(|_,id| id != &operation_id); }
        // `NotWritten` sempre solta o turno; `Unknown` só solta quando o stream ainda não comprovou
        // a execução (`!proven`), preservando `active_input` e `in_progress` até o `result` quando
        // `command_lifecycle`/`hook_started`/eco já chegou antes de um ACK tardio.
        let release_turn = outcome == WriteOutcome::NotWritten
            || (outcome == WriteOutcome::Unknown && !proven);
        if kind == "input" && self.active_input.as_deref() == Some(operation_id.as_str()) && release_turn {
            self.active_input = None; self.in_progress = false; self.turn_start = None; self.label_deadline = None;
        }
        // O comando local (o `/compact` da sessão parada) só solta o turno recusado de fato: o `Unknown` não tem eco que prove
        // a execução de comando local, e soltar no meio do resumo entregaria a fila durante ele.
        if kind == "local" && self.local_command_active && self.active_local.as_deref() == Some(operation_id.as_str()) && outcome == WriteOutcome::NotWritten {
            self.active_local = None;
            self.in_progress = false; self.local_command_active = false; self.turn_start = None; self.label_deadline = None;
            if self.idle_compact.auto { self.idle_compact.auto = false; self.idle_compact.tried = false; }
        }
        if kind == "effort" && outcome != WriteOutcome::Written {
            self.effort_deadline = None;
            if let Some(intent) = self.effort_intent.as_mut() {
                let parent_op = intent["operation_id"].as_str().unwrap_or("").to_owned();
                if operation_id == format!("{parent_op}:effort") {
                    intent["status"] = json!(if outcome == WriteOutcome::NotWritten { "rejected" } else { "unknown" });
                    if let Some(parent_wire) = self.wires.get_mut(&parent_op) && !parent_wire.final_result {
                        parent_wire.final_result = outcome != WriteOutcome::Unknown;
                        effects.push(Effect::Reply { operation_id:parent_op,disposition,payload:json!({"write_outcome":outcome,"applied":false}) });
                    }
                }
            }
        }
        effects.push(Effect::Reply { operation_id,disposition,payload:json!({"write_outcome":outcome}) });
        self.changed(effects,true);
    }

    fn on_line(&mut self,event:Value,effects:&mut Vec<Effect>) -> Result<(),RuntimeError> {
        let kind = event["type"].as_str().unwrap_or("");
        // O `api_retry` não diz de quem é (subagente, chamada de fundo): qualquer resposta que volta o encerra.
        if matches!(kind,"stream_event" | "assistant" | "user") && self.retry_label.take().is_some() { self.changed(effects,false); }
        if !event["parent_tool_use_id"].is_null() && !kind.starts_with("control_") && kind != "sdk_control_request" { return Ok(()); }
        // Turno que a CLI já tocava quando o motor abriu (Rust reiniciado, turno emendado pela própria
        // CLI) não passou por `start_turn`: sem isto a sessão fica livre e a fila entrega no meio dele.
        let active_line = turn_activity(kind,&event);
        if !self.in_progress && active_line { self.start_turn(); self.turn_cli_active = true; self.idle_closed = None; self.changed(effects,true); }
        else if self.in_progress && active_line { self.turn_cli_active = true; self.idle_closed = None; }
        match kind {
            "control_response" => {
                let response = &event["response"];
                let id:RequestId = serde_json::from_value(response["request_id"].clone()).map_err(|_|error("ID de controle inválido"))?;
                // Resposta a um pedido `ui_*`: é da superfície e não fecha operação da fila.
                let now = self.clock.monotonic_s;
                if let Some(surface) = self.surface.as_mut().filter(|surface|surface.owns(&id)) {
                    let out = surface.on_response(&id,response,now);
                    Self::surface_out(effects,out);
                    return Ok(());
                }
                if let Some(waiter) = self.waiters.remove(&id) {
                    let rejected = response["subtype"] == "error";
                    if let Some(wire) = self.wires.get_mut(&waiter.operation_id) { wire.final_result = true; }
                    if !rejected {
                        let result = response.get("response").cloned().unwrap_or_else(||json!({}));
                        match waiter.subtype.as_str() {
                            "initialize" => {
                                self.initialized = true; self.initializing = false; self.init_warning = None;
                                self.commands = result.get("commands").cloned();
                                if self.cli_version.is_none()
                                    && let Some(ver) = result["claude_code_version"].as_str().and_then(parse_cli_version)
                                {
                                    self.cli_version = Some(ver);
                                }
                                // A vida subiu: a queda da anterior (na tela e no arquivo da sessão) não vale mais.
                                self.state.problema = None; self.state.problema_detalhe = None;
                                if std::mem::take(&mut self.problem_persisted) {
                                    effects.push(Effect::PersistClaude { operation_id:None,patch:json!({"problema":null}) });
                                }
                                if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") { self.dispatch_effort(effects); }
                                else { effects.push(Effect::WakeQueue); }
                                // `ui_surface_v1`: o processo aceita o Hangar como superfície remota dos mods.
                                if result["capabilities"].as_array().is_some_and(|list|list.iter().any(|item|item == "ui_surface_v1")) {
                                    self.start_surface(effects);
                                }
                                // `reload_plugins_refuse_if_busy_v1` / `reload_plugins`: permite recarga de plugins ao vivo sem matar o processo.
                                if has_reload_plugins_capability(&result) {
                                    self.reload_plugins_supported = true;
                                }
                            }
                            "set_permission_mode" => {
                                let selected = result["mode"].as_str().or_else(||waiter.payload["mode"].as_str());
                                if let Some(selected) = selected { self.set_mode(selected,Some(waiter.operation_id.clone()),effects); }
                            }
                            "set_model" => {
                                self.model = string(&waiter.payload["model"]);
                                self.policy("session.patch_meta",json!({"model":self.model}),effects);
                                if !waiter.timed_out && waiter.payload["effort"].is_string() {
                                    self.request_effort(waiter.operation_id.clone(),&waiter.payload,effects)?;
                                }
                            }
                            "apply_flag_settings" => {
                                if let Some(effort) = waiter.payload["settings"]["effortLevel"].as_str().filter(|s|!s.is_empty()) {
                                    self.effort = Some(effort.to_owned());
                                    if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") {
                                        self.effort_intent = None;
                                        self.effort_deadline = None;
                                    }
                                    self.policy("session.patch_meta",json!({"effort":self.effort}),effects);
                                }
                            }
                            "reload_plugins" => {
                                if let Some(commands) = valid_command_objects(result.get("commands")) {
                                    self.commands = Some(commands);
                                }
                                self.policy("reload_stamp", json!({}), effects);
                                if waiter.payload["from_slash"] == true {
                                    self.policy("local_output", json!({"text": reload_plugins_summary(&result), "source": "/reload-plugins"}), effects);
                                }
                                self.wake_after_reload_plugins(effects);
                            }
                            _ => {},
                        }
                        if waiter.subtype == "apply_flag_settings" {
                            effects.push(Effect::Reply { operation_id:waiter.operation_id,disposition:Disposition::Accepted,payload:json!({"applied":true}) });
                        } else if waiter.subtype != "set_model" || !waiter.payload["effort"].is_string() {
                            effects.push(Effect::Reply { operation_id:waiter.operation_id,disposition:Disposition::Accepted,payload:result });
                        } else if waiter.timed_out {
                            effects.push(Effect::Reply { operation_id:waiter.operation_id,disposition:Disposition::Unknown,
                                payload:json!({"phase_resolved":true,"applied":false,"remaining_phase":"effort"}) });
                        }
                    } else {
                        if waiter.subtype == "reload_plugins" {
                            self.wake_after_reload_plugins(effects);
                            let err = response["error"].as_str().unwrap_or("");
                            if is_unsupported_control_error(err) {
                                self.reload_plugins_rejected = true;
                                effects.push(Effect::Reply {
                                    operation_id: waiter.operation_id,
                                    disposition: Disposition::Rejected,
                                    payload: json!({"code":"reload_plugins_unsupported","error":response["error"]}),
                                });
                                self.changed(effects,true);
                                return Ok(());
                            }
                            if response["error_code"].as_str() == Some("reload_plugins_busy") || is_busy_control_error(err) {
                                effects.push(Effect::Reply {
                                    operation_id: waiter.operation_id,
                                    disposition: Disposition::Deferred,
                                    payload: json!({"code":"reload_plugins_busy","error":response["error"]}),
                                });
                                self.changed(effects,true);
                                return Ok(());
                            }
                        }
                        if waiter.subtype == "apply_flag_settings"
                            && is_unsupported_control_error(response["error"].as_str().unwrap_or(""))
                        {
                            self.apply_flag_settings_rejected = true;
                            if !waiter.timed_out
                                && let Some(effort) = waiter.payload["settings"]["effortLevel"].as_str().filter(|s|!s.is_empty())
                            {
                                let will_dispatch = self.deliverable();
                                if will_dispatch && let Some(wire) = self.wires.get_mut(&waiter.operation_id) {
                                    wire.final_result = false;
                                }
                                self.request_effort_legacy(waiter.operation_id,effort,effects);
                                self.changed(effects,true);
                                return Ok(());
                            }
                        }
                        if waiter.subtype=="set_permission_mode" && waiter.timed_out {
                            effects.push(Effect::Reply {operation_id:waiter.operation_id,disposition:Disposition::Unknown,
                                payload:json!({"error":"permission_response_after_timeout","uncertain":true})});
                            self.changed(effects,true);
                            return Ok(());
                        }
                        if waiter.subtype == "initialize" {
                            self.initializing = false; self.initialized = false; self.init_warning = None;
                            self.state.problema = Some("headless_nao_subiu".into());
                            self.state.problema_detalhe = Some(response["error"].as_str().unwrap_or("initialize recusado").chars().take(300).collect());
                        }
                        self.restore_failed(&waiter,response["error"].as_str().unwrap_or("recusado"));
                        effects.push(Effect::Reply { operation_id:waiter.operation_id,disposition:Disposition::Rejected,
                            payload:json!({"error":response["error"],"permission_boot_rejected":waiter.subtype=="set_permission_mode" && waiter.payload["mode"]=="bypassPermissions"}) });
                    }
                    self.changed(effects,true);
                } else if response["subtype"] == "error" {
                    // `interrupt` e `stop_task` respondem na escrita: a recusa da CLI chega sem quem espere.
                    let wire = self.wires.iter().find(|(_,wire)|wire.request_id.as_ref() == Some(&id));
                    tracing::warn!(request_id = ?id, operation_id = wire.map(|(op,_)|op.as_str()).unwrap_or(""),
                        kind = wire.map(|(_,wire)|wire.kind.as_str()).unwrap_or(""), error = %response["error"],
                        "a CLI recusou um pedido de controle que já não tinha quem esperasse");
                    // Corte do "Enviar agora" recusado: o turno segue, e o próximo `result` é parada de verdade.
                    if wire.is_some_and(|(_,wire)|wire.kind == "steer_written") { self.steer_now = None; }
                }
            }
            "system" => {
                if event["subtype"] == "init" && let Some(sid) = event["session_id"].as_str() {
                    if self.metadata["session_id"].as_str()==Some(sid) {self.bind_interactions(sid)?;}
                }
                self.on_system(&event,effects);
            },
            "stream_event" => self.on_stream(&event["event"],effects),
            "command_lifecycle" => {
                let uuid = event["command_uuid"].as_str();
                let steer = self.steer_now.clone().filter(|id|uuid == Some(echo_uuid(id).as_str()));
                let held = self.gentle.values().find(|id|uuid == Some(echo_uuid(id).as_str())).cloned();
                let matched_op = uuid
                    .and_then(|u| self.echoes.iter().find(|(known, _)| known == u).map(|(_, op)| op.clone()))
                    .or_else(|| steer.clone())
                    .or_else(|| held.clone())
                    .or_else(|| self.active_input.clone().filter(|id| uuid == Some(echo_uuid(id).as_str())));
                // A guardada começou (ou a CLI a descartou): já não há o que adiantar.
                if matches!(event["state"].as_str(),Some("started" | "cancelled")) {
                    self.gentle.retain(|_,id|uuid != Some(echo_uuid(id).as_str()));
                }
                match event["state"].as_str() {
                    Some("queued") => {
                        // Só o turno ativo (`active_input`) marca consumido em `queued`: mensagens enviadas no meio
                        // de um turno (`self.gentle` / `steer_now`) ainda esperam na fila interna da CLI até `started`.
                        if let Some(op) = matched_op
                            && self.active_input.as_deref() == Some(op.as_str())
                        {
                            self.mark_input_consumed(&op, effects);
                        }
                    }
                    Some("started") => {
                        if let Some(op) = matched_op { self.mark_input_consumed(&op, effects); }
                        // A orientação que cortou vira o turno, e o `result` dele é a resposta dela. A CLI roda as
                        // guardadas em ordem: outra que começa depois do corte, antes da escolhida, também o encerra,
                        // senão o `result` dela seria lido como mais um corte e o turno não acabaria.
                        if let Some(id) = steer.or(held.filter(|_|self.active_input.is_none())) {
                            self.steer_now = None; if self.active_input.is_none() { self.active_input = Some(id); }
                        }
                        if !self.in_progress { self.start_turn(); self.changed(effects,true); }
                        self.turn_cli_active = true;
                        self.idle_closed = None;
                    }
                    Some("cancelled") if steer.is_some() => {
                        self.steer_now = None;
                        if self.active_input.is_none() {
                            self.in_progress = false; self.turn_cli_active = false; self.turn_start = None; self.label_deadline = None;
                            self.changed(effects,true); effects.push(Effect::WakeQueue);
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                if let Some(limit) = usage_limit(&event,&self.rate_limit_info,self.clock.epoch_s) { self.turn_limit = Some(limit); }
                if event["error"].is_string() || event["is_api_error_message"] == true || event["isApiErrorMessage"] == true {
                    self.turn_error = Some(event.clone());
                }
                if !event["local_command_source"].is_null() {
                    if self.in_progress { self.turn_cli_active = true; self.idle_closed = None; }
                    let text = text_blocks(&event["message"]["content"]);
                    // A CLI de hoje põe a saída no `local_command_source`, sem o comando: a resposta do `/effort` é
                    // reconhecida pelo texto dela; o nome do comando no campo fica para a CLI que o mandava.
                    let named = event["local_command_source"].as_str().is_some_and(|source|source.trim_start_matches('/').split_whitespace().next() == Some("effort"));
                    let effort_source = named || text.starts_with("Set effort level to ");
                    // Só o `/effort` do próprio Hangar fica sem rótulo; o digitado pela pessoa leva o `/` dela.
                    let mut answered_intent = named;
                    if let Some(intent) = self.effort_intent.clone().filter(|i|effort_source && (i["status"] == "dispatching" || i["status"] == "unknown")) {
                        answered_intent = true;
                        let value = intent["value"].as_str().unwrap_or("");
                        let parent = intent["operation_id"].as_str().unwrap_or("");
                        let child = format!("{parent}:effort");
                        if text.starts_with(&format!("Set effort level to {value}")) && self.wires.contains_key(&child) {
                            self.effort = Some(value.into()); self.effort_intent = None; self.effort_deadline = None;
                            if let Some(wire) = self.wires.get_mut(&child) { wire.final_result = true; }
                            if let Some(wire) = self.wires.get_mut(parent) { wire.final_result = true; }
                            effects.push(Effect::Reply { operation_id:child,disposition:Disposition::Accepted,payload:json!({"applied":true}) });
                            effects.push(Effect::Reply { operation_id:parent.into(),
                                disposition:Disposition::Accepted,payload:json!({"applied":true}) });
                            self.policy("session.patch_meta",json!({"effort":self.effort}),effects);
                        } else if self.wires.contains_key(&child) {
                            self.effort_deadline = None;
                            if let Some(pending) = self.effort_intent.as_mut() { pending["status"] = json!("rejected"); }
                            if let Some(wire) = self.wires.get_mut(&child) { wire.final_result = true; }
                            if let Some(wire) = self.wires.get_mut(parent) { wire.final_result = true; }
                            self.state.problema = Some("headless_turno_erro".into());
                            self.state.problema_detalhe = Some(format!("esforço {value:?} não aceito: {}",text.chars().take(200).collect::<String>()));
                            for operation_id in [child,parent.into()] {
                                effects.push(Effect::Reply { operation_id,disposition:Disposition::Rejected,payload:json!({"applied":false}) });
                            }
                        }
                    }
                    // `local_command_source` traz a saída, não o comando: quem respondeu é o último `/` escrito.
                    let source = if answered_intent { None } else { self.slash_input.take() };
                    if !text.trim().is_empty() {
                        self.policy("local_output",json!({"text":text,"source":source}),effects);
                    }
                } else {
                    self.slash_input = None;
                    let usage = &event["message"]["usage"];
                    if ["input_tokens","cache_read_input_tokens","cache_creation_input_tokens"].iter().any(|k|usage[*k].as_u64().unwrap_or(0) > 0) {
                        self.usage = usage.clone();
                        let creation = &usage["cache_creation"];
                        if creation["ephemeral_1h_input_tokens"].as_u64().unwrap_or(0) > 0 { self.idle_compact.one_hour = Some(true); }
                        else if creation["ephemeral_5m_input_tokens"].as_u64().unwrap_or(0) > 0 { self.idle_compact.one_hour = Some(false); }
                        self.idle_compact.live = true;
                        self.idle_compact.done = false;
                        self.idle_compact.cache_at = self.clock.monotonic_s;
                        // A chamada do próprio resumo não é uso novo: a compactação da parada segue a dela.
                        if !self.compacting { self.idle_compact.auto = false; self.idle_compact.tried = false; }
                    }
                    if let Some(blocks) = event["message"]["content"].as_array() {
                        for block in blocks {
                            match block["type"].as_str() {
                                Some("text") => { if let Some(text) = self.preview.finish() { self.publish_end("preview",text,effects); } }
                                Some("thinking") => { if let Some(text) = self.thinking.finish() { self.publish_end("thinking",text,effects); } }
                                Some("tool_use") => {
                                    self.set_tool(block["name"].as_str().unwrap_or("tool"),&block["input"]);
                                    self.clear_tool(effects);
                                    self.tool_name = None;
                                }
                                _ => {},
                            }
                        }
                    }
                }
                self.changed(effects,true);
            }
            "control_request" | "sdk_control_request" => {
                let request_id:RequestId = serde_json::from_value(event["request_id"].clone()).map_err(|_|error("ID de pedido inválido"))?;
                let request = event.get("request").cloned().unwrap_or_else(||json!({}));
                // Cópia pedida por um mod: a superfície responde na hora, fora do diário.
                if request["subtype"] == "ui_copy" && let Some(surface) = self.surface.as_mut() {
                    let out = surface.on_copy(&event["request_id"],&request);
                    Self::surface_out(effects,out);
                    return Ok(());
                }
                let tool = request["tool_name"].as_str().unwrap_or("");
                if request["subtype"] != "can_use_tool" {
                    let id = self.server_answer_id();
                    self.answer(id,request_id,json!({}),effects);
                    let subtype = request["subtype"].as_str().unwrap_or("");
                    self.policy("unknown_private",json!({"kind":format!("control_request/{subtype}"),"event":event}),effects);
                    if self.unknown.insert(format!("control_request/{subtype}")) {
                        self.cli_note(None,format!("⚙️ A CLI pediu `{subtype}`; respondi vazio"),effects);
                    }
                } else if tool == "AskUserQuestion" {
                    let mut question = json!({"provider":"claude","request_id":request_id,"questions":request["input"]["questions"]});
                    // A chamada identifica a pergunta entre reaberturas, e a marca de repasse (`hangar-child:<chamada>`)
                    // vai à linha: o retorno da filha procura as duas.
                    if let Some(call) = request["tool_use_id"].as_str() { question["tool_use_id"] = json!(call); }
                    if let Some(source) = request["input"]["metadata"]["source"].as_str() { question["source"] = json!(source); }
                    self.question = Some(question);
                } else if let Some(settled) = self.settle_in_bypass(&request) {
                    self.answer_in_bypass(request_id,&request,settled,effects);
                } else if self.permission_mode.as_deref() == Some("plan") && self.previous_non_plan.as_deref() == Some("bypassPermissions")
                    && !unchecked_command(&request) && !["ExitPlanMode","Edit","Write","MultiEdit","NotebookEdit"].contains(&tool) {
                    let id = self.server_answer_id();
                    self.answer(id,request_id,
                        json!({"behavior":"allow","updatedInput":request.get("input").cloned().unwrap_or_else(||json!({}))}),effects);
                } else if let Some((_,old)) = self.pending.iter_mut().find(|(id,_)|*id == request_id) { *old = request; }
                else { self.pending.push((request_id,request)); }
                self.changed(effects,true);
            }
            "control_cancel_request" => {
                let id:RequestId = serde_json::from_value(event["request_id"].clone()).map_err(|_|error("ID de cancelamento inválido"))?;
                // O pedido acabou antes da resposta (hook, Parar, fim do turno, prazo da CLI): no terminal isso aparece
                // como uma linha; aqui o cartão sumiria calado. Sem prova de quem decidiu, o texto não afirma.
                let mut note = self.pending.iter().find(|(request_id,_)|request_id == &id)
                    .map(|(_,request)|format!("⚙️ {} — encerrado antes da sua resposta",permission_text(request)));
                self.pending.retain(|(request_id,_)|request_id != &id);
                if let Some(question) = self.question.take_if(|q|serde_json::from_value::<RequestId>(q["request_id"].clone()).ok().as_ref() == Some(&id)) {
                    let first:String = question["questions"][0]["question"].as_str().unwrap_or("").chars().take(120).collect();
                    note = Some(format!("⚙️ Pergunta cancelada antes da resposta: {first}").trim_end_matches([':',' ']).to_owned());
                }
                self.changed(effects,true);
                if let Some(text) = note { self.cli_note(None,text,effects); }
            }
            "result" => {
                // A CLI manda o nome do comando ("cost", "clear"), não um booleano.
                let local = !event["local_command"].is_null() && event["local_command"] != false;
                // Se o turno anterior fechou em `system/session_state_changed: idle` e a CLI ainda não
                // comprovou entrada noutro turno (nem há comando local em curso), este `result` dentro
                // da janela curta é o fechamento tardio do turno já encerrado: aplica diagnóstico
                // (erro/auth/limite/motivo/Normal) e usage/custo sem encerrar um turno recém-aberto
                // nem duplicar `WakeQueue`.
                if !self.turn_cli_active
                    && !local
                    && !self.local_command_active
                    && self.slash_input.is_none()
                    && let Some(idle_closed) = self.idle_closed.take()
                        .filter(|closed| self.clock.monotonic_s - closed.closed_at <= IDLE_RESULT_WINDOW_S)
                {
                    let subtype = event["subtype"].as_str().unwrap_or("");
                    if !idle_closed.auth_failed
                        && let Some(code) = auth_error(None, event["api_error_status"].as_u64())
                    {
                        self.login_refused = true; effects.push(Effect::AuthFailed { code });
                    }
                    let mut stop_reason = event["terminal_reason"].as_str().and_then(|reason| terminal_reason_text(reason, &event));
                    if stop_reason.is_none() && event["terminal_reason"].as_str().is_some_and(|reason| !NORMAL_TERMINAL.contains(&reason)) {
                        self.diary("claude_terminal_reason", || json!({"terminal_reason": event["terminal_reason"]}), effects);
                    }
                    let failed = subtype != "error_during_execution" && (event["is_error"] == true || subtype.starts_with("error"));
                    if failed {
                        let logged_out = event["result"].as_str().unwrap_or("").to_lowercase().contains("not logged in");
                        let limit = (!idle_closed.usage_limit)
                            .then(|| usage_limit(&event, &self.rate_limit_info, self.clock.epoch_s))
                            .flatten();
                        if logged_out || limit.is_some() || idle_closed.usage_limit { stop_reason = None; }
                        if !self.in_progress {
                            self.state.problema = Some(if logged_out { "headless_sem_login" } else { "headless_turno_erro" }.into());
                            let reason = stop_reason.as_ref().map(|reason| format!("{reason} — ")).unwrap_or_default();
                            self.state.problema_detalhe = Some(format!("{reason}{subtype}: {}", clip(event["result"].as_str().unwrap_or(""), 300)));
                        }
                        if let Some(limit) = limit { effects.push(Effect::UsageLimit { limit }); }
                    }
                    if matches!(event["terminal_reason"].as_str(), Some("stop_hook_prevented" | "hook_stopped")) {
                        if !self.in_progress { self.stop_label = Some(self.clock.monotonic_s + STOP_LABEL_S); }
                    } else if let Some(reason) = &stop_reason {
                        let error_reply = idle_closed.had_error_reply && event["terminal_reason"] == "api_error";
                        if !error_reply { self.cli_note(None, format!("⚙️ Turno parado: {reason}"), effects); }
                    }
                    if !failed && subtype == "success" && !self.in_progress {
                        self.state.problema = None;
                        self.state.problema_detalhe = None;
                        if std::mem::take(&mut self.problem_persisted) {
                            effects.push(Effect::PersistClaude { operation_id: None, patch: json!({"problema": null}) });
                        }
                    }
                    if !failed && !self.replaying && !idle_closed.had_turn_error {
                        let (kind, line_id) = turn_stop(&event, false, None);
                        if kind == hangar_auto_continue::StopKind::Normal {
                            effects.push(Effect::TurnStopped { kind, line_id, at: self.clock.epoch_s });
                        }
                    }
                    self.apply_usage(&event, effects);
                    self.changed(effects, true);
                    return Ok(());
                }
                self.idle_closed = None;
                self.in_progress = false; self.turn_cli_active = false; self.local_command_active = false; self.turn_start = None; self.label_deadline = None; self.current_tool = None;
                self.end_turn_notices(effects);
                // O agente de fundo ainda vivo segue no rótulo; o resto acabou com o turno.
                let background = &self.background;
                self.tasks.retain(|(key,_)|background.contains_key(key));
                self.label = self.tasks_label();
                self.pending.clear(); self.question = None; self.restore_plan = None;
                self.finish_active_input(effects);
                let subtype = event["subtype"].as_str().unwrap_or("");
                let turn_error = self.turn_error.take();
                if let Some(code) = auth_error(turn_error.as_ref().and_then(|line|line["error"].as_str()),event["api_error_status"].as_u64()) {
                    self.login_refused = true; effects.push(Effect::AuthFailed { code });
                }
                let mut stop_reason = event["terminal_reason"].as_str().and_then(|reason|terminal_reason_text(reason,&event));
                if stop_reason.is_none() && event["terminal_reason"].as_str().is_some_and(|reason|!NORMAL_TERMINAL.contains(&reason)) {
                    self.diary("claude_terminal_reason",||json!({"terminal_reason":event["terminal_reason"]}),effects);
                }
                // A CLI manda o nome do comando ("cost", "clear"), não um booleano.
                let failed = subtype != "error_during_execution" && (event["is_error"] == true || subtype.starts_with("error"));
                if failed {
                    let logged_out = event["result"].as_str().unwrap_or("").to_lowercase().contains("not logged in");
                    self.state.problema = Some(if logged_out { "headless_sem_login" } else { "headless_turno_erro" }.into());
                    let limit = self.turn_limit.take().or_else(||usage_limit(&event,&self.rate_limit_info,self.clock.epoch_s));
                    // Limite de uso e falta de login já têm aviso próprio: o motivo genérico ("erro da API") só confundiria.
                    if logged_out || limit.is_some() { stop_reason = None; }
                    let reason = stop_reason.as_ref().map(|reason|format!("{reason} — ")).unwrap_or_default();
                    self.state.problema_detalhe = Some(format!("{reason}{subtype}: {}",clip(event["result"].as_str().unwrap_or(""),300)));
                    if let Some(limit) = limit { effects.push(Effect::UsageLimit { limit }); }
                }
                // Hook de fim de turno que segura a resposta é rotina de quem o configurou: nota que passa no estado, não nota na conversa.
                if matches!(event["terminal_reason"].as_str(),Some("stop_hook_prevented" | "hook_stopped")) {
                    self.stop_label = Some(self.clock.monotonic_s+STOP_LABEL_S);
                } else if let Some(reason) = &stop_reason {
                    // A resposta de erro gravada pela CLI já é o aviso do turno parado (os clientes a desenham como
                    // bloqueio); a faixa de cima continua com o motivo.
                    let error_reply = turn_error.as_ref().is_some_and(|line|line["error"].is_string()) && event["terminal_reason"] == "api_error";
                    if !error_reply { self.cli_note(None,format!("⚙️ Turno parado: {reason}"),effects); }
                }
                if !failed && subtype == "success" && !local {
                    // O stderr de antes de um turno bom não explica uma queda depois, e um login novo pode cair de novo.
                    self.stderr_tail.clear(); self.login_refused = false;
                    self.state.problema = None; self.state.problema_detalhe = None;
                    if std::mem::take(&mut self.problem_persisted) {
                        effects.push(Effect::PersistClaude { operation_id:None,patch:json!({"problema":null}) });
                    }
                }
                self.turn_limit = None;
                if local { effects.push(Effect::ConfirmLocalCommands); }
                self.apply_usage(&event,effects);
                // O corte não é parada: a CLI começa a orientação logo depois (`command_lifecycle`), e a fila espera.
                let cut = self.steer_now.is_some();
                if cut { self.start_turn(); }
                self.clear_streams(effects); self.changed(effects,true);
                if !cut {
                    if !local && !self.replaying {
                        let (kind,line_id) = turn_stop(&event,failed,turn_error.as_ref());
                        effects.push(Effect::TurnStopped { kind,line_id,at:self.clock.epoch_s });
                    }
                    // Sem turno não há o que cortar: a guardada que sobrou sai sozinha como o turno seguinte.
                    self.gentle.clear();
                    if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") { self.dispatch_effort(effects); }
                    else { effects.push(Effect::WakeQueue); }
                }
            }
            "rate_limit_event" => {
                self.rate_limit_info = event["rate_limit_info"].clone();
                self.state.limited = event["rate_limit_info"]["status"] == "rejected";
                if !self.state.limited { self.state.limit_reset = None; }
                self.policy("format_status",json!({"rate_limit_info":event["rate_limit_info"],"model":self.model,
                    "effort":self.effort,"usage":self.usage,"context_window":self.context_window,"cost":self.cost}),effects);
                self.changed(effects,false);
            }
            // O turno acabou junto: o estado e a faixa (`isWorking`) acompanham.
            "conversation_reset" => { self.reset_conversation(effects); self.changed(effects,true); }
            "cano_saiu" => {
                let working = self.in_progress || !self.pending.is_empty() || self.question.is_some();
                if let Some(report) = self.crash_reporter {
                    report("headless_processo_caiu", &self.state.session, &event, working);
                }
                self.alive = false; self.in_progress = false; self.turn_cli_active = false; self.local_command_active = false; self.idle_closed = None; self.initializing = false;
                self.turn_start = None; self.label_deadline = None; self.init_warning = None; self.effort_deadline = None;
                self.pending.clear(); self.question = None; self.steer_now = None; self.gentle.clear(); self.clear_streams(effects);
                // O trabalho de fundo morre com o processo.
                self.tasks.clear(); self.background.clear(); self.label = None; self.drop_turn_notices();
                self.hook_fails.clear();
                for agent in self.subagents.values_mut().filter(|agent|agent["state"] == "running") { agent["state"] = json!("stopped"); }
                // Pedidos dos apps em aberto respondem com código e a interface dos mods some.
                if let Some(surface) = self.surface.as_mut() { let out = surface.on_exit(); Self::surface_out(effects,out); }
                // Só a saída limpa com a sessão parada (0 ou SIGTERM) não é queda. SIGKILL (OOM, kill -9) e qualquer
                // saída no meio do turno cortaram trabalho: queda, com o motivo (a 1ª linha da faixa é o stderr).
                // Sem código: o cano morreu sem dar o código (com ele vivo, socket caído ou envelope que o
                // servidor não conhece, o ator religa e isto não chega).
                let code = match event["rc"].as_i64() {
                    Some(rc) if rc == -9 || ![0,-15].contains(&rc) || working => Some(format!("rc={rc}")),
                    Some(_) => None,
                    None => Some("cano_closed sem código de saída".to_owned()),
                };
                if let Some(code) = code {
                    let reason:String = self.stderr_tail.join("\n").chars().take(280).collect();
                    let detail = if reason.is_empty() { code } else { format!("{reason}\n{code}") };
                    self.state.problema = Some("headless_processo_caiu".into());
                    self.state.problema_detalhe = Some(detail.clone());
                    self.problem_persisted = true;
                    effects.push(Effect::PersistClaude { operation_id:None,patch:json!({"problema":["headless_processo_caiu",detail]}) });
                    // Sem login o Claude cai, e com o Code Mode já na partida: a política da organização só se lê logado.
                    if event["asked"] != true && !self.login_refused && let Some(refusal) = crash_refusal(&self.stderr_tail) {
                        self.login_refused = true;
                        effects.push(Effect::AuthFailed { code:refusal.into() });
                    }
                }
                for (operation_id,wire) in &mut self.wires {
                    if !wire.final_result {
                        effects.push(Effect::Reply { operation_id:operation_id.clone(),disposition:Disposition::Unknown,payload:json!({"error":"cano encerrado"}) });
                    }
                }
                self.waiters.clear(); self.changed(effects,true);
            }
            "user" => {
                self.finish_called_agent(&event);
                if event["isReplay"] == true && let Some(uuid) = event["uuid"].as_str()
                    && let Some(index) = self.echoes.iter().position(|(known,_)|known == uuid) {
                    let (_,operation_id) = self.echoes.remove(index).unwrap();
                    if let Some(wire) = self.wires.get_mut(&operation_id) { wire.consumed = true; }
                    // A guardada no meio do turno é confirmada pelo recibo do transcript; a "Na conversa" que abriu
                    // o turno (sessão parada) é uma mensagem comum e o eco a confirma.
                    if self.gentle.values().any(|id|*id == operation_id) { effects.push(Effect::RecheckInputs); }
                    else { effects.push(Effect::InputEchoed { operation_id }); }
                }
                // A guardada entra na pausa depois de uma ferramenta: o recibo dela está no transcript logo ali.
                else if !self.gentle.is_empty() { effects.push(Effect::RecheckInputs); }
                self.clear_activity(); self.changed(effects,true);
            }
            "cano_stderr" => {
                if let Some(text) = event["linha"].as_str().map(str::trim_end).filter(|text|!text.is_empty()) {
                    self.stderr_tail.push(text.to_owned());
                    if self.stderr_tail.len() > STDERR_TAIL { self.stderr_tail.remove(0); }
                }
            }
            "keep_alive" | "tool_progress" => {},
            _ => {
                self.policy("unknown_private",json!({"kind":kind,"event":event}),effects);
                if self.unknown.insert(kind.into()) { self.cli_note(None,format!("⚙️ Evento desconhecido da CLI: {kind}"),effects); }
            }
        }
        Ok(())
    }

    /// Tarefa no rótulo; a mesma tarefa retomada (mesmo `task_id`) não entra duas vezes.
    fn start_task(&mut self,task:&Value) {
        let id = task["task_id"].as_str().map(str::to_owned).unwrap_or_else(||task["task_id"].to_string());
        if self.tasks.iter().any(|(key,_)|*key == id) { return; }
        self.tasks.push((id,json!({"kind":task["subagent_type"].as_str().or_else(||task["task_type"].as_str()).unwrap_or("agente"),"step":task["description"]})));
    }

    /// Rótulo e ferramenta da lista andam juntos: a chamada em curso.
    fn set_tool(&mut self,name:&str,input:&Value) {
        self.label = Some(tool_label(name,input));
        self.current_tool = Some(current_tool(name,input));
    }

    /// Nada em curso: sem rótulo nem ferramenta.
    fn clear_activity(&mut self) {
        self.label = None; self.current_tool = None;
    }

    fn tasks_label(&self) -> Option<String> {
        self.tasks.last().map(|(_,task)| {
            let step = task["step"].as_str().unwrap_or("").trim_start_matches("Running ").trim();
            let label = if step.is_empty() { format!("{}…",task["kind"].as_str().unwrap_or("agente")) }
                else { format!("{}: {step}",task["kind"].as_str().unwrap_or("agente")) };
            let label = if self.tasks.len() > 1 { format!("{} agentes · {label}",self.tasks.len()) } else { label };
            label.chars().take(120).collect()
        })
    }

    /// Execução de subagente em curso (`task_started` ou a lista de `background_tasks_changed`); `local_bash` e
    /// outras tarefas ficam de fora. A mesma execução vista de novo não apaga o desfecho já gravado.
    fn track_subagent(&mut self,task:&Value) {
        if task["task_type"] != "local_agent" { return; }
        let (Some(id),run) = (task["task_id"].as_str(),task["run_id"].as_str().unwrap_or("")) else { return };
        let entry = self.subagents.entry(id.into()).or_insert(Value::Null);
        if entry["run_id"] != run { *entry = json!({"state":"running","run_id":run,"end_time":null}); }
    }

    /// Desfecho da execução atual (`task_updated` com `patch`, `task_notification`); de outra execução, ignorado.
    fn finish_subagent(&mut self,event:&Value) {
        let Some(entry) = event["task_id"].as_str().and_then(|id|self.subagents.get_mut(id)) else { return };
        if event["run_id"].as_str().is_some_and(|run|entry["run_id"] != run) { return; }
        let state = match event["patch"]["status"].as_str().or_else(||event["status"].as_str()) {
            Some("completed") => "completed",
            Some("failed") => "failed",
            Some("killed" | "cancelled" | "stopped") => "stopped",
            _ => "",
        };
        if !state.is_empty() { entry["state"] = json!(state); }
        if let Some(end) = event["patch"]["end_time"].as_u64() { entry["end_time"] = json!(end); }
    }

    /// O resultado de uma chamada `Agent` que esperou o fim (`completed`; `async_launched` ainda roda) encerra a execução
    /// em curso: chamado de dentro de um script do Code Mode, o subagente nasce em segundo plano e a CLI pode não mandar
    /// o `task_notification` dele.
    fn finish_called_agent(&mut self,event:&Value) {
        let result = &event["tool_use_result"];
        let Some(id) = result["agentId"].as_str().filter(|_|result["status"] == "completed") else { return };
        let failed = event["message"]["content"].as_array().is_some_and(|blocks|blocks.iter().any(|block|block["is_error"] == true));
        if failed { return; }
        let Some(entry) = self.subagents.get_mut(id).filter(|entry|entry["state"] == "running") else { return };
        entry["state"] = json!("completed");
        if let Some(end) = event["timestamp"].as_str().and_then(|at|chrono::DateTime::parse_from_rfc3339(at).ok()) {
            entry["end_time"] = json!(end.timestamp_millis());
        }
        self.tasks.retain(|(key,_)|key != id);
    }

    fn restore_failed(&mut self,waiter:&Waiter,reason:&str) { self.restore_failed_for(&waiter.operation_id,&waiter.payload,reason); }

    /// A volta ao modo de base depois do plano aprovado falhou: a sessão segue no modo errado, e isso aparece.
    fn restore_failed_for(&mut self,operation_id:&str,payload:&Value,reason:&str) -> bool {
        if !operation_id.ends_with(":restore_mode") { return false; }
        let base = payload["mode"].as_str().unwrap_or("");
        self.state.problema = Some("headless_turno_erro".into());
        self.state.problema_detalhe = Some(format!("modo {base:?} não reaplicado após o plano: {}",reason.chars().take(200).collect::<String>()));
        true
    }

    /// Em bypass a CLI ainda pergunta por conta própria, e o cartão parava a sessão até alguém ver. Comando que ela não
    /// consegue conferir (`safetyCheck`) volta ao agente com o motivo, que diz como reescrever; o resto é permitido.
    /// O mesmo comando de novo volta de novo, dizendo que repetir não adianta. `None`, a pessoa decide: a aprovação do plano.
    fn settle_in_bypass(&mut self,request:&Value) -> Option<Settled> {
        let unchecked = unchecked_command(request);
        let bypass = |mode:&Option<String>|mode.as_deref() == Some("bypassPermissions");
        // No plano com base em bypass, o resto do que se permite tem regra própria, em quem recebe o pedido.
        let planning = unchecked && self.permission_mode.as_deref() == Some("plan") && bypass(&self.previous_non_plan);
        if !(bypass(&self.permission_mode) || planning) || request["tool_name"] == "ExitPlanMode" { return None; }
        if !unchecked { return Some(Settled::Allow); }
        let text = |value:&Value|value.as_str().unwrap_or("").to_owned();
        let repeated = !self.returned.insert((text(&request["agent_id"]),text(&request["input"]["command"])));
        Some(Settled::Rewrite {reason:text(&request["decision_reason"]),repeated})
    }

    /// Responde sem cartão e deixa a linha na conversa.
    fn answer_in_bypass(&mut self,request_id:RequestId,request:&Value,settled:Settled,effects:&mut Vec<Effect>) {
        let (label,body) = match settled {
            Settled::Allow => ("Liberado pelo bypass",
                json!({"behavior":"allow","updatedInput":request.get("input").cloned().unwrap_or_else(||json!({}))})),
            Settled::Rewrite {reason,repeated} => ("Devolvido para o agente reescrever",
                json!({"behavior":"deny","message":format!("{reason}\n\n{}",if repeated { REPEATED } else { REWRITE }).trim_start()})),
        };
        let id = self.server_answer_id();
        self.answer(id,request_id,body,effects);
        let (tool,detail) = permission_parts(request);
        if !self.replaying { self.cli_note(None,format!("⚙️ {label}: {tool} {detail}").trim_end().to_owned(),effects); }
    }

    fn set_mode(&mut self,selected:&str,operation_id:Option<String>,effects:&mut Vec<Effect>) {
        let selected = mode(selected);
        if selected != "plan" { self.previous_non_plan = Some(selected.clone()); }
        self.permission_mode = Some(selected);
        effects.push(Effect::PersistClaude {operation_id,patch:json!({"permission_mode":self.permission_mode,"previous_non_plan":self.previous_non_plan})});
        // O que já esperava quando a sessão entrou em bypass sai junto, menos o que a pessoa acabou de responder.
        let waiting:Vec<_> = self.pending.iter()
            .filter(|(id,_)|!self.wires.values().any(|wire|wire.kind == "answer" && !wire.final_result && wire.request_id.as_ref() == Some(id))).cloned().collect();
        for (id,request) in waiting {
            let Some(settled) = self.settle_in_bypass(&request) else { continue };
            self.pending.retain(|(pending,_)|*pending != id);
            self.answer_in_bypass(id,&request,settled,effects);
        }
    }

    fn on_system(&mut self,event:&Value,effects:&mut Vec<Effect>) {
        let subtype = event["subtype"].as_str().unwrap_or("");
        // Avisos da interface dos mods (`ui_panes`, `ui_invalidate`, `ui_toast`, `ui_status`): da superfície.
        if subtype.starts_with("ui_") {
            let now = self.clock.monotonic_s;
            if let Some(surface) = self.surface.as_mut() { let out = surface.on_notice(event,now); Self::surface_out(effects,out); }
            return;
        }
        // O `init` relido na reconexão é o do começo do turno: o modo gravado é mais novo, e o velho liberaria comando.
        if let Some(selected) = event["permissionMode"].as_str().filter(|_|!self.replaying || self.permission_mode.is_none()) {
            let restore = self.restore_plan.clone();
            self.set_mode(selected,None,effects);
            if selected != "plan" {
                if let Some((base,id)) = restore {
                    self.restore_plan = None;
                    if self.permission_mode.as_deref() != Some(base.as_str()) { self.control(format!("{id}:restore_mode"),"set_permission_mode",json!({"mode":base}),effects); }
                }
            }
        }
        match subtype {
            "init" => {
                // Religado entre o hook do `/clear` e o `init` novo, o retrato ainda traz o `init` da conversa encerrada.
                let stale = self.replaying && event["session_id"].is_string() && event["session_id"] == self.metadata["cleared_from"];
                if !stale { self.follow_session_id(event,effects); }
                // Sessão com motor: o proxy pode devolver só o modelo base; a rota fixa é a escolha da sessão.
                if let Some(model) = event["model"].as_str().filter(|_|self.metadata["engine_account"].as_str().is_none_or(str::is_empty)) { self.model = Some(model.into()); }
                if let Some(ver) = event["claude_code_version"].as_str().and_then(parse_cli_version) {
                    self.cli_version = Some(ver);
                }
                // `capabilities` também chega em `system/init`, o único evento reprocessado no `hydrate()`.
                if has_reload_plugins_capability(event) {
                    self.reload_plugins_supported = true;
                }
                if event["terminal_slash_commands"].is_array() { self.terminal_commands = event["terminal_slash_commands"].clone(); }
                self.startup_notices(event,effects);
            }
            "session_state_changed" => {
                // `running` prova que a CLI já entrou no turno atual; `idle` só encerra turno aberto
                // depois dessa prova (nunca por um `idle` residual do turno anterior), preservando
                // permissões/perguntas pendentes, cortes em voo, `/effort` e comandos locais.
                let state = event["state"].as_str();
                if state == Some("running") && self.in_progress {
                    self.turn_cli_active = true;
                    self.idle_closed = None;
                }
                if state == Some("idle")
                    && self.in_progress
                    && self.turn_cli_active
                    && self.pending.is_empty()
                    && self.question.is_none()
                    && self.steer_now.is_none()
                    && self.slash_input.is_none()
                    && !self.local_command_active
                    && self.effort_intent.as_ref().is_none_or(|intent| intent["status"] != "dispatching")
                {
                    self.in_progress = false;
                    self.turn_cli_active = false;
                    self.turn_start = None;
                    self.label_deadline = None;
                    self.current_tool = None;
                    self.compacting = false;
                    self.end_turn_notices(effects);
                    let background = &self.background;
                    self.tasks.retain(|(key,_)|background.contains_key(key));
                    self.label = self.tasks_label();
                    self.restore_plan = None;
                    self.finish_active_input(effects);
                    // Sem `result`, o erro e o limite do turno saem aqui; senão o próximo `result` os herdaria.
                    let turn_error = self.turn_error.take();
                    let mut auth_failed = false;
                    if let Some(code) = auth_error(turn_error.as_ref().and_then(|line|line["error"].as_str()),
                        turn_error.as_ref().and_then(|line|line["api_error_status"].as_u64())) {
                        auth_failed = true;
                        self.login_refused = true; effects.push(Effect::AuthFailed { code });
                    }
                    let mut usage_limit_emitted = false;
                    if let Some(limit) = self.turn_limit.take() {
                        usage_limit_emitted = true;
                        effects.push(Effect::UsageLimit { limit });
                    }
                    self.idle_closed = Some(IdleClosed {
                        closed_at: self.clock.monotonic_s,
                        auth_failed,
                        usage_limit: usage_limit_emitted,
                        had_error_reply: turn_error.as_ref().is_some_and(|line| line["error"].is_string()),
                        had_turn_error: turn_error.is_some(),
                    });
                    self.clear_streams(effects);
                    self.gentle.clear();
                    if !self.replaying {
                        let (kind,line_id) = turn_error.as_ref().map_or((hangar_auto_continue::StopKind::Other,None),
                            |line|(hangar_auto_continue::classify_claude_line(&transcript_shape(line)),line["uuid"].as_str().map(str::to_owned)));
                        effects.push(Effect::TurnStopped { kind,line_id,at:self.clock.epoch_s });
                    }
                    if self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared") { self.dispatch_effort(effects); }
                    else { effects.push(Effect::WakeQueue); }
                } else if event["permissionMode"].is_null() {
                    return;
                }
            }
            "status" => {
                if event["status"] == "compacting" {
                    if self.in_progress { self.turn_cli_active = true; self.idle_closed = None; }
                    self.compacting = true; self.label = Some("Compactando…".into());
                }
                else if event["status"].is_null() && event.get("permissionMode").is_none() && self.compacting { self.compacting = false; self.label = None; }
                else if event["status"] == "requesting" && self.in_progress && !self.compacting { self.label = Some("Pensando…".into()); }
            }
            "thinking_tokens" if self.in_progress && !self.compacting => self.label = Some("Pensando…".into()),
            "compact_boundary" => {
                if self.in_progress { self.turn_cli_active = true; self.idle_closed = None; }
                self.idle_compact.done = true;
                if std::mem::take(&mut self.compacting) { self.label = None; }
            }
            // O conjunto vivo inteiro do trabalho de fundo: substitui o que se sabia dele (o que saiu terminou).
            "background_tasks_changed" => {
                let live:BTreeMap<String,bool> = event["tasks"].as_array().into_iter().flatten().filter_map(|task|Some((task["task_id"].as_str()?.to_owned(),task["task_type"] == "local_bash"))).collect();
                for task in event["tasks"].as_array().into_iter().flatten() {
                    self.track_subagent(task);
                    // Encerrado pelo resultado da chamada, mas ainda no conjunto vivo da CLI: não volta ao rótulo.
                    let ended = task["task_id"].as_str().and_then(|id|self.subagents.get(id)).is_some_and(|entry|entry["state"] != "running");
                    if !ended { self.start_task(task); }
                }
                let gone:Vec<String> = self.background.keys().filter(|id|!live.contains_key(*id)).cloned().collect();
                let ended_ms = (self.clock.epoch_s * 1000.0).round() as i64;
                for id in &gone {
                    if let Some(entry) = self.subagents.get_mut(id).filter(|entry|entry["state"] == "running") {
                        entry["state"] = json!("completed");
                        entry["end_time"] = json!(ended_ms);
                    }
                }
                self.tasks.retain(|(key,_)|!gone.contains(key));
                self.background = live;
                self.label = self.tasks_label();
            }
            "task_started" | "task_progress" | "task_notification" | "task_updated" => {
                if subtype == "task_started" { self.track_subagent(event); }
                else if subtype != "task_progress" { self.finish_subagent(event); }
                let id = event["task_id"].as_str().map(str::to_owned).unwrap_or_else(||event["task_id"].to_string());
                // Como no Python: o rótulo só muda quando a lista de subagentes ou o passo de um deles muda.
                let relabel = if subtype == "task_started" {
                    self.start_task(event);
                    true
                } else if subtype == "task_progress" {
                    match self.tasks.iter_mut().find(|(key,_)|*key == id) {
                        Some((_,task)) => { if let Some(step) = event["description"].as_str().filter(|s|!s.is_empty()) { task["step"] = json!(step); } true }
                        None => false,
                    }
                } else if event["status"].as_str().or_else(||event["patch"]["status"].as_str())
                    .is_some_and(|s|["completed","failed","killed","cancelled"].contains(&s)) { self.tasks.retain(|(key,_)|key != &id); true } else { false };
                if relabel { self.label = self.tasks_label(); }
            }
            "api_retry" => {
                self.diary("claude_api_retry",||event.clone(),effects);
                let seconds = event["retry_delay_ms"].as_u64().unwrap_or(0).div_ceil(1000).max(1);
                let why = event["error_status"].as_u64().map_or_else(||"sem resposta da API".to_owned(),|status|format!("erro {status}"));
                // Chamada de fundo com a sessão parada também tenta de novo, e o sucesso dela não limpa o rótulo:
                // guardado, apareceria no turno seguinte.
                if !self.in_progress { return; }
                self.retry_label = Some(format!("Nova tentativa {} de {} em {seconds} s · {why}",
                    event["attempt"].as_u64().unwrap_or(1),event["max_retries"].as_u64().unwrap_or(1)));
                self.changed(effects,false);
                return;
            }
            "hook_started" => {
                // No `/clear` o `init` com o ID novo só sai quando os hooks terminam, e o da memória espera a troca
                // para receber a abertura: o começo dele já diz qual é a conversa.
                if event["hook_name"] == "SessionStart:clear" { self.follow_session_id(event,effects); }
                let prompt_submit = event["hook_event"] == "UserPromptSubmit";
                // Hooks do mesmo envio rodam juntos: um irmão de um envio ainda em curso não prova que a orientação entrou.
                let sibling = prompt_submit && self.hooks_running.values().any(|hook|hook.prompt_submit);
                if let Some(id) = event["hook_id"].as_str() {
                    let name = event["hook_name"].as_str().or_else(||event["hook_event"].as_str()).unwrap_or("hook").to_owned();
                    self.hooks_running.insert(id.to_owned(),RunningHook { name,started:self.clock.monotonic_s,shown:false,prompt_submit });
                }
                if prompt_submit
                    && (self.active_input.is_some() || self.steer_now.is_some())
                {
                    self.turn_cli_active = true;
                    self.idle_closed = None;
                    // O primeiro lote depois do envio é dele, mesmo que a orientação tenha sido escrita antes de o lote começar.
                    let new_batch = !sibling;
                    let steer_batch = new_batch && self.prompt_hooks_for == self.active_input;
                    if new_batch { self.prompt_hooks_for = self.active_input.clone(); }
                    let op = self.active_input.as_ref()
                        .filter(|op| self.wires.get(op.as_str()).is_some_and(|w| w.kind == "input" && !w.consumed))
                        .or_else(|| self.steer_now.as_ref().filter(|op| steer_batch && self.wires.get(op.as_str()).is_some_and(|w| w.kind == "input" && !w.consumed)))
                        .cloned();
                    if let Some(op) = op {
                        self.mark_input_consumed(&op, effects);
                    }
                }
                return;
            }
            "hook_response" => { self.on_hook_response(event,effects); return; }
            "hook_progress" => return,
            "notification" => {
                let text = event["text"].as_str().unwrap_or("");
                if matches!(event["priority"].as_str(),Some("high" | "immediate")) && !text.is_empty() {
                    let key = event["key"].as_str().filter(|key|!key.is_empty());
                    // Sem a chave da CLI não há como ignorar só esta: uma chave vazia esconderia todas as outras.
                    let ignore = key.map(|key|format!("note:notification:{key}"));
                    self.notice_once(&format!("notification:{}:{text}",key.unwrap_or("")),ignore.as_deref(),format!("⚙️ {text}"),effects);
                } else {
                    self.diary("claude_notification",||event.clone(),effects);
                }
                return;
            }
            "model_refusal_fallback" | "model_refusal_no_fallback" => {
                self.diary(&format!("claude_{subtype}"),||event.clone(),effects);
                let original = event["original_model"].as_str().unwrap_or("modelo");
                let text = match event["fallback_model"].as_str() {
                    Some(fallback) if subtype == "model_refusal_fallback" => {
                        let local = if event["scope"] == "local" { format!(" (só esta resposta; a sessão segue no {original})") } else { String::new() };
                        // O evento chega quando a CLI decide repetir: a resposta do outro modelo ainda pode falhar.
                        format!("⚙️ O {original} recusou; nova tentativa no {fallback}{local}")
                    }
                    _ => {
                        let why = event["api_refusal_explanation"].as_str().filter(|why|!why.is_empty()).map(|why|format!(": {}",clip(why,300))).unwrap_or_default();
                        format!("⚙️ O {original} recusou responder{why}")
                    }
                };
                self.cli_note(None,text,effects);
                return;
            }
            _ => { self.diary(&format!("system/{subtype}"),||event.clone(),effects); return; }
        }
        self.changed(effects,true);
    }

    fn on_hook_response(&mut self,event:&Value,effects:&mut Vec<Effect>) {
        // Sucesso em tipo próprio: o teto do diário por tipo não pode esconder falha e bloqueio.
        let kind = if event["outcome"] == "success" { "claude_hook_ok" } else { "claude_hook" };
        self.diary(kind,||{
            let mut logged = event.clone();
            for field in ["stdout","stderr","output"] {
                if let Some(text) = event[field].as_str() {
                    // O índice e a memória do turno também vêm na saída do hook.
                    logged[field] = if text.contains("\"additionalContext\"") { Value::Null } else { json!(clip(text,2000)) };
                }
            }
            logged
        },effects);
        let hook = event["hook_id"].as_str().and_then(|id|self.hooks_running.remove(id));
        if hook.as_ref().is_some_and(|hook|hook.shown) { self.changed(effects,false); }
        let name = event["hook_name"].as_str().map(str::to_owned).or(hook.map(|hook|hook.name)).unwrap_or_else(||"hook".into());
        // `exit 2` é o hook decidindo (bloqueio). Nos eventos de ferramenta e de parada o motivo vai ao modelo, e o
        // prompt barrado já aparece como bolha retida; nos outros a CLI o mostraria só à pessoa, e sem terminal sumiria.
        let shown = ["PreToolUse","PostToolUse","Stop","SubagentStop","UserPromptSubmit"].contains(&name.split(':').next().unwrap_or(""));
        if event["outcome"] != "error" || (event["exit_code"].as_i64() == Some(2) && shown) { return; }
        let reason = hangar_transcript::hook_failure_reason(["stderr","output"].iter().filter_map(|field|event[*field].as_str()),
            event["exit_code"].as_i64());
        // Por nome, não por motivo: o `stderr` muda a cada chamada (arquivo, linha) e viraria uma nota por ferramenta.
        if let Some(fails) = self.hook_fails.get_mut(&name) {
            fails.count += 1;
            // Uma vez bloqueio, a nota fica sem chave de ignorar.
            fails.blocking |= event["exit_code"].as_i64() == Some(2);
            // No turno o total sai de uma vez no fim dele; fora (`SessionStart`, compactação) não há fim para esperar.
            if !self.in_progress { self.flush_hook_fails(effects); }
            return;
        }
        let detail = format!("{name}: {reason}");
        let id = format!("hookfail:{}:{}",(self.clock.epoch_s*1000.0) as u64,self.hook_fails.len());
        let blocking = event["exit_code"].as_i64() == Some(2);
        self.hook_notice(&id,&name,&detail,1,blocking,effects);
        self.hook_fails.insert(name,HookFails { id,detail,count:1,shown:1,blocking });
    }

    /// O evento só é montado se ainda cabe: passado o teto, hook com saída grande não custa cópia.
    fn diary(&mut self,kind:&str,event:impl FnOnce() -> Value,effects:&mut Vec<Effect>) {
        match self.diary_counts.get_mut(kind) {
            Some(count) if *count >= DIARY_PER_KIND => return,
            Some(count) => *count += 1,
            None => { self.diary_counts.insert(kind.to_owned(),1); }
        }
        self.policy("unknown_private",json!({"kind":kind,"event":event()}),effects);
    }

    /// Fim do turno: o rótulo de nova tentativa e os hooks abertos saem, e o total das falhas entra na nota de cada hook.
    fn end_turn_notices(&mut self,effects:&mut Vec<Effect>) {
        self.retry_label = None; self.hooks_running.clear(); self.flush_hook_fails(effects);
    }

    /// Processo, conexão ou conversa trocados: o que era do turno some sem aviso.
    fn drop_turn_notices(&mut self) {
        self.retry_label = None; self.hooks_running.clear(); self.stop_label = None;
    }

    /// A nota de cada hook é uma só: a falha que repetiu regrava a mesma linha com o total. Vários hooks dividem o
    /// mesmo nome (`PostToolUse:Bash`), então o sucesso de um não zera a conta do outro.
    fn flush_hook_fails(&mut self,effects:&mut Vec<Effect>) {
        let mut stale = Vec::new();
        for (name,fails) in self.hook_fails.iter_mut().filter(|(_,fails)|fails.count != fails.shown) {
            fails.shown = fails.count;
            stale.push((fails.id.clone(),name.clone(),format!("{} (falhou {} vezes)",fails.detail,fails.count),fails.count,fails.blocking));
        }
        for (id,name,detail,count,blocking) in stale { self.hook_notice(&id,&name,&detail,count,blocking,effects); }
    }

    /// `entry_id` fixo por hook: a fila troca o texto da linha que já existe em vez de empilhar outra.
    fn hook_notice(&mut self,id:&str,name:&str,detail:&str,count:u32,blocking:bool,effects:&mut Vec<Effect>) {
        let mut meta = json!({"subject":name});
        if !blocking { meta["key"] = json!(format!("hook:{name}")); }
        if count > 1 { meta["count"] = json!(count); }
        // Sem terminal o CLI não manda o comando: só o erro pode citar a pasta do plugin.
        if let Some(meta) = meta.as_object_mut() { meta.extend(hangar_notice_actions::hook_action(detail,None,hangar_notice_actions::exists_on_disk)); }
        self.policy("local_output",json!({"text":format!("Hook falhou — {detail}"),"hook_error":detail,"notice":"hook_failed","entry_id":id,"meta":meta}),effects);
    }

    /// Aviso da CLI na conversa. O mapa `meta`, mesmo vazio, é o que o marca como aviso para os clientes; a chave
    /// só vai no que pode ser ignorado: bloqueio real e defeito do Hangar ficam sem ela.
    fn cli_note(&mut self,ignore_key:Option<&str>,text:String,effects:&mut Vec<Effect>) {
        self.cli_note_with(ignore_key,Map::new(),text,effects);
    }

    /// `extra`: a ação do aviso (`action`, `plugin`), quando ele tem botão.
    fn cli_note_with(&mut self,ignore_key:Option<&str>,mut extra:Map<String,Value>,text:String,effects:&mut Vec<Effect>) {
        if let Some(key) = ignore_key { extra.insert("key".into(),json!(key)); }
        self.policy("local_output",json!({"text":text,"meta":extra}),effects);
    }

    /// Aviso que vale uma vez por vida do processo: o relançamento mostra de novo, a adoção pelo Rust não.
    fn notice_once(&mut self,key:&str,ignore_key:Option<&str>,text:String,effects:&mut Vec<Effect>) -> bool {
        self.notice_once_with(key,ignore_key,Map::new(),text,effects)
    }

    fn notice_once_with(&mut self,key:&str,ignore_key:Option<&str>,extra:Map<String,Value>,text:String,effects:&mut Vec<Effect>) -> bool {
        let new = self.unknown.insert(format!("notice:{key}"));
        if new && !self.replaying { self.cli_note_with(ignore_key,extra,text,effects); }
        new
    }

    /// MCP e plugin que não subiram, como o terminal avisa na abertura.
    /// Uma nota só: os plugins instalados trazem dezenas de conectores sem login, e uma nota por servidor
    /// enchia a conversa a cada processo novo. Os erros de cada servidor ficam no diário.
    fn startup_notices(&mut self,init:&Value,effects:&mut Vec<Effect>) {
        // O servidor que a pessoa configurou vem antes dos conectores dos plugins, que ficam no "e mais N".
        let servers = |status:&str| -> Vec<&str> {
            let mut names:Vec<&str> = init["mcp_servers"].as_array().into_iter().flatten()
                .filter(|server|server["status"] == status).map(|server|server["name"].as_str().unwrap_or("?")).collect();
            names.sort_by_key(|name|name.starts_with("plugin:"));
            names
        };
        let mut lines = Vec::new();
        // Quem está com problema, para a chave de ignorar: servidor novo na lista muda a chave e o aviso volta.
        let mut broken:Vec<&str> = Vec::new();
        for (status,one,many) in [("failed","Servidor MCP que não subiu","Servidores MCP que não subiram"),
            ("needs-auth","Servidor MCP que precisa de login","Servidores MCP que precisam de login")] {
            let names = servers(status);
            if names.is_empty() { continue; }
            broken.extend(names.iter().copied());
            let shown:Vec<String> = names.iter().take(5).map(|name|format!("`{name}`")).collect();
            let rest = if names.len() > 5 { format!(" e mais {}",names.len()-5) } else { String::new() };
            lines.push(format!("{}: {}{rest}",if names.len() == 1 { one } else { many },shown.join(", ")));
        }
        // Plugin de marketplace tem botão de reinstalar: nota própria. O resto (`inline[0]`, de `--plugin-dir`) fica junto.
        let mut reinstall = Vec::new();
        for plugin in init["plugin_errors"].as_array().into_iter().flatten() {
            let name = plugin["plugin"].as_str().unwrap_or("?");
            let line = format!("O plugin `{name}` não carregou: {}",clip(plugin["message"].as_str().unwrap_or(""),300));
            match hangar_plugins::PluginId::parse(name) {
                Ok(id) => reinstall.push((id,line)),
                Err(_) => { broken.push(name); lines.push(line); }
            }
        }
        let mut new = false;
        if !lines.is_empty() {
            let text = format!("⚙️ {}",lines.join("\n"));
            broken.sort_unstable();
            let ignore_key = format!("note:startup:{}",&hangar_core::pycompat::py::md5_hex(&broken.join("\n"))[..8]);
            new |= self.notice_once(&text.clone(),Some(&ignore_key),text,effects);
        }
        for (id,line) in reinstall {
            let text = format!("⚙️ {line}");
            let extra = Map::from_iter([("action".to_owned(),json!(hangar_notice_actions::ACTION_REINSTALL)),("plugin".to_owned(),json!(id.as_str()))]);
            new |= self.notice_once_with(&text.clone(),Some(&format!("note:plugin:{}",id.as_str())),extra,text,effects);
        }
        // O `init` chega a cada turno: o diário só registra o problema novo.
        if new && !self.replaying {
            self.diary("claude_init_problem",||json!({"mcp_servers":init["mcp_servers"],"plugin_errors":init["plugin_errors"]}),effects);
        }
    }

    fn on_stream(&mut self,event:&Value,effects:&mut Vec<Effect>) {
        match event["type"].as_str() {
            Some("message_start") => {
                self.tokens_closed += self.tokens_message.unwrap_or(self.token_chars/4);
                self.tokens_message = None; self.token_chars = 0;
                self.gen_start = Some(self.clock.monotonic_s);
                if self.turn_start.is_none() { self.start_turn(); }
                self.changed(effects,true);
            }
            Some("content_block_start") => {
                let block = &event["content_block"];
                match block["type"].as_str() {
                    // Ferramenta do servidor (`server_tool_use`/`mcp_tool_use`) não tem `tool_result` do usuário: o texto a encerra.
                    Some("text") => { if let Some(text) = self.preview.clear() { self.publish("preview",text,effects); } self.clear_activity(); }
                    Some("thinking") => { self.thinking.unblock(); self.thinking_start = Some(self.clock.monotonic_s); self.label = Some("Pensando…".into()); }
                    Some("tool_use" | "server_tool_use" | "mcp_tool_use") => {
                        self.tool_input.clear(); self.tool_name = string(&block["name"]);
                        self.tool_visible = true;
                        let name = self.tool_name.clone().unwrap_or_else(||"tool".into());
                        self.set_tool(&name,&json!({}));
                        self.publish("tool",live_tool_text(self.tool_name.as_deref().unwrap_or("tool"),json!({})),effects);
                    }
                    _ => {},
                }
                self.changed(effects,true);
            }
            Some("content_block_delta") => {
                let delta = &event["delta"];
                let piece = delta["text"].as_str().or_else(||delta["thinking"].as_str()).or_else(||delta["partial_json"].as_str()).unwrap_or("");
                self.token_chars += piece.chars().count() as u64;
                match delta["type"].as_str() {
                    Some("text_delta") => { if let Some(text) = self.preview.append(piece,self.clock.monotonic_s) { self.publish("preview",text,effects); } }
                    Some("thinking_delta") => { if let Some(text) = self.thinking.append(piece,self.clock.monotonic_s) { self.publish("thinking",text,effects); } }
                    Some("input_json_delta") if self.tool_name.is_some() => {
                        if let Some(text) = self.tool_input.append(piece,self.clock.monotonic_s) { self.publish_tool(text,effects); }
                    }
                    _ => {},
                }
            }
            Some("content_block_stop") => {
                if let Some(text) = self.preview.flush(self.clock.monotonic_s) { self.publish("preview",text,effects); }
                if let Some(text) = self.thinking.flush(self.clock.monotonic_s) { self.publish("thinking",text,effects); }
                if let Some(text) = self.tool_input.flush(self.clock.monotonic_s) { self.publish_tool(text,effects); }
                self.tool_name = None; self.tool_input.clear();
                if let Some(start) = self.thinking_start.take() { self.thought_s += self.clock.monotonic_s-start; }
            }
            Some("message_delta") => {
                self.tokens_message = event["usage"]["output_tokens"].as_u64();
                // tok/s real: do message_start ao fim, com o output_tokens que só chega aqui.
                if let (Some(tokens),Some(start),true) = (self.tokens_message,self.gen_start.take(),self.metadata["session_id"].is_string()) {
                    effects.push(Effect::Publish { channel:"rate".into(),data:json!({"tokens":tokens,
                        "seconds":(self.clock.monotonic_s-start).max(0.0),"conversation":self.metadata["session_id"]}) });
                }
            }
            _ => {},
        }
    }

    fn publish_tool(&mut self,text:String,effects:&mut Vec<Effect>) {
        let Some(name) = self.tool_name.clone() else { return };
        let input = partial_input(&text);
        self.label = Some(tool_label(&name,&input));
        self.tool_visible = true;
        self.publish("tool",live_tool_text(&name,input),effects);
        self.changed(effects,true);
    }

    fn apply_usage(&mut self,result:&Value,effects:&mut Vec<Effect>) {
        if let Some(cost) = result["total_cost_usd"].as_f64() { self.cost = Some(cost); }
        if let Some(models) = result["modelUsage"].as_object() {
            if let Some((model,usage)) = models.iter().filter(|(_,u)|u["contextWindow"].as_u64().is_some())
                .min_by_key(|(_,u)|std::cmp::Reverse(["inputTokens","cacheReadInputTokens","cacheCreationInputTokens"].iter().map(|key|u[*key].as_u64().unwrap_or(0)).sum::<u64>())) {
                self.context_window = usage["contextWindow"].as_u64();
                if self.model.is_none() { self.model = Some(model.clone()); }
                self.policy("session.patch_meta",json!({"context_window":self.context_window}),effects);
            }
        }
    }

    fn on_tick(&mut self,effects:&mut Vec<Effect>) {
        let now = self.clock.monotonic_s;
        if now >= self.reload_deadline {
            self.reload_deadline = now + 10.0;
            self.policy("reload_stamp",json!({}),effects);
        }
        if let Some(text) = self.preview.tick(now) { self.publish("preview",text,effects); }
        if let Some(text) = self.thinking.tick(now) { self.publish("thinking",text,effects); }
        if let Some(text) = self.tool_input.tick(now) { self.publish_tool(text,effects); }
        if self.init_warning.is_some_and(|deadline|now >= deadline) {
            self.init_warning = None;
            self.state.problema = Some("headless_sem_resposta".into()); self.changed(effects,true);
        }
        if self.effort_deadline.is_some_and(|deadline|now >= deadline) {
            self.effort_deadline = None;
            if let Some(intent) = self.effort_intent.as_mut() {
                intent["status"] = json!("unknown");
                let parent = intent["operation_id"].as_str().unwrap_or("").to_owned();
                self.state.problema = Some("headless_turno_erro".into());
                self.state.problema_detalhe = Some("esforço sem confirmação da CLI".into());
                for operation_id in [format!("{parent}:effort"),parent] {
                    effects.push(Effect::Reply { operation_id,disposition:Disposition::Unknown,payload:json!({"applied":false}) });
                }
                self.changed(effects,true);
            }
        }
        let mut expired = Vec::new();
        let mut wake_queue = false;
        for waiter in self.waiters.values_mut() {
            if !waiter.timed_out && now >= waiter.deadline {
                waiter.timed_out = true;
                if waiter.subtype == "reload_plugins" { wake_queue = true; }
                effects.push(Effect::Reply { operation_id:waiter.operation_id.clone(),disposition:Disposition::Unknown,
                    payload:json!({"error":"controle sem resposta"}) });
                expired.push((waiter.operation_id.clone(),waiter.payload.clone()));
            }
        }
        if wake_queue { self.wake_after_reload_plugins(effects); }
        for (operation_id,payload) in expired {
            if self.restore_failed_for(&operation_id,&payload,"sem resposta da CLI") { self.changed(effects,true); }
        }
        if self.label_deadline.is_some_and(|deadline|now >= deadline) {
            self.label_deadline = self.turn_start.map(|_|now+1.0); self.changed(effects,false);
        }
        if self.stop_label.is_some_and(|deadline|now >= deadline) { self.stop_label = None; self.changed(effects,false); }
        let mut slow = false;
        for hook in self.hooks_running.values_mut().filter(|hook|!hook.shown && now >= hook.started+HOOK_SLOW_S) { hook.shown = true; slow = true; }
        if slow { self.changed(effects,false); }
        // Prazos da superfície: janela dos desenhos, nova ligação e pedidos vencidos.
        let out = self.surface.as_mut().map(|surface|surface.tick(now)).unwrap_or_default();
        Self::surface_out(effects,out);
    }

    /// Segundos parada desde o último evento da CLI ou comando nosso, se nada está em aberto; `None` = não estaciona.
    /// Sem o socket a vista não sabe do turno nem das perguntas do processo: conta como aberta.
    pub fn park_idle(&self,now:f64) -> Option<f64> {
        if !self.background.is_empty() { return None; }
        self.foreground_idle(now)
    }

    /// A parada sem olhar o trabalho de fundo.
    fn foreground_idle(&self,now:f64) -> Option<f64> {
        let open = !self.alive || !self.transport_up || self.initializing || self.in_progress || !self.pending.is_empty() || self.question.is_some()
            || self.effort_intent.as_ref().is_some_and(|intent|intent["status"] == "prepared" || intent["status"] == "dispatching");
        (!open).then(||now - self.active_at)
    }

    /// Contexto do último turno quando compactar parada ainda aproveita o cache de 1 h; `None` = nada a fazer.
    fn idle_compact_tokens(&self) -> Option<u64> {
        let state = &self.idle_compact;
        if !state.live || state.done || state.tried || state.one_hour != Some(true) { return None; }
        Some(["input_tokens","cache_read_input_tokens","cache_creation_input_tokens"].iter().map(|k|self.usage[*k].as_u64().unwrap_or(0)).sum())
    }

    /// Segundos desde a última chamada à API, com a sessão parada e algo a compactar; `None` = não compacta.
    pub fn idle_compact_age(&self,now:f64) -> Option<f64> {
        self.idle_compact_tokens()?;
        // O comando de shell ao fundo sobrevive ao `/compact`, e o aviso do fim dele chega depois.
        if !self.background.values().all(|shell|*shell) { return None; }
        self.foreground_idle(now)?;
        Some(now - self.idle_compact.cache_at)
    }

    pub fn next_deadline(&self) -> Option<f64> {
        [self.preview.deadline(),self.thinking.deadline(),self.tool_input.deadline(),self.init_warning,self.label_deadline,self.stop_label,self.effort_deadline,Some(self.reload_deadline),
            self.surface.as_ref().and_then(Surface::deadline)]
            .into_iter().flatten().chain(self.waiters.values().filter(|w|!w.timed_out).map(|w|w.deadline))
            .chain(self.hooks_running.values().filter(|hook|!hook.shown).map(|hook|hook.started+HOOK_SLOW_S))
            .min_by(f64::total_cmp)
    }
}

/// Por que o turno parou, quando não foi o fim normal nem a pessoa parando.
const NORMAL_TERMINAL:[&str;5] = ["completed","aborted_streaming","aborted_tools","background_requested","tool_deferred"];

/// Erros do CLI que dizem que a conta não pode usar a API; limite e sobrecarga têm tratamento próprio.
pub const AUTH_ERRORS:[&str;4] = ["authentication_failed","oauth_org_not_allowed","account_on_hold","verification_required"];

/// A queda só com a linha da política da organização: sem login, ou com a rede fora; quem decide é o login do disco.
pub const POLICY_UNREAD:&str = "policy_unread";

pub fn auth_error(error:Option<&str>,status:Option<u64>) -> Option<String> {
    error.filter(|error|AUTH_ERRORS.contains(error)).map(str::to_owned)
        .or_else(||(status == Some(401)).then(||"api_401".to_owned()))
}

fn says(line:&str,signs:&[&str]) -> bool {
    let line=line.to_lowercase().replace('\u{2019}',"'");
    signs.iter().any(|sign|line.contains(sign))
}

/// O código de recusa de login que o stderr de uma queda mostra.
pub fn crash_refusal(lines:&[String]) -> Option<&'static str> {
    if lines.iter().any(|line|refuses_login(line)) { return Some("authentication_failed"); }
    lines.iter().any(|line|policy_unread(line)).then_some(POLICY_UNREAD)
}

/// A linha diz que o Claude ficou sem login.
pub fn refuses_login(line:&str) -> bool {
    says(line,&["not logged in","run /login","cannot be renewed","oauth token has expired","invalid api key","authentication_error"])
}

/// A linha diz que o Claude não leu a política da organização: sem login, ou numa falha de rede que passa.
pub fn policy_unread(line:&str) -> bool { says(line,&["organization's settings or policy"]) }

/// Por que o turno parou, e a linha em que parou. Só a linha de erro da API passa pela lista do que é
/// passageiro; a interrupção (`aborted_*`) não é resposta, e o resto que não acabou bem nunca continua.
fn turn_stop(result:&Value,failed:bool,error_line:Option<&Value>) -> (hangar_auto_continue::StopKind,Option<String>) {
    use hangar_auto_continue::StopKind;
    let result_id = result["uuid"].as_str().map(str::to_owned);
    let reason = result["terminal_reason"].as_str();
    if reason == Some("api_error") {
        let Some(line) = error_line else { return (StopKind::Other,result_id) };
        let line_id = line["uuid"].as_str().map(str::to_owned).or(result_id);
        return (hangar_auto_continue::classify_claude_line(&transcript_shape(line)),line_id);
    }
    let normal = result["subtype"] == "success" && !failed
        && matches!(reason,None | Some("completed" | "background_requested" | "tool_deferred"));
    (if normal { StopKind::Normal } else { StopKind::Other },result_id)
}

/// O stream manda os campos do erro em snake_case; o classificador lê os do transcript.
fn transcript_shape(event:&Value) -> Value {
    let mut line = event.clone();
    for (stream,transcript) in [("is_api_error_message","isApiErrorMessage"),("api_error","apiError"),("api_error_status","apiErrorStatus")] {
        if line[transcript].is_null() && !event[stream].is_null() { line[transcript] = event[stream].clone(); }
    }
    line
}

fn terminal_reason_text(reason:&str,result:&Value) -> Option<String> {
    Some(match reason {
        _ if NORMAL_TERMINAL.contains(&reason) => return None,
        "api_error" => return Some(result["api_error_status"].as_u64().map_or_else(||"erro da API".into(),|status|format!("erro da API ({status})"))),
        "blocking_limit" => "a conversa chegou ao limite do contexto",
        "rapid_refill_breaker" => "a compactação automática entrou em laço",
        "prompt_too_long" => "a conversa passou do tamanho do contexto",
        "image_error" => "a API recusou uma imagem",
        "model_error" => "erro do modelo",
        "malformed_tool_use_exhausted" => "o modelo errou o formato da ferramenta várias vezes",
        "stop_hook_prevented" | "hook_stopped" => "um hook parou o turno",
        "max_turns" => "limite de passos do turno",
        "budget_exhausted" => "orçamento do turno esgotado",
        "structured_output_retry_exhausted" => "a resposta estruturada falhou várias vezes",
        "tool_deferred_unavailable" => "a ferramenta adiada não está disponível",
        "turn_setup_failed" => "o turno não conseguiu começar",
        // Motivo novo de uma CLI futura pode ser normal: viraria nota em todo turno. Fica só no diário.
        _ => return None,
    }.to_owned())
}

/// Comando que a CLI não consegue conferir: ela não sabe o que ele vai apagar.
fn unchecked_command(request:&Value) -> bool { request["tool_name"] == "Bash" && request["decision_reason_type"] == "safetyCheck" }

/// Como um pedido de permissão se resolve sem a pessoa.
enum Settled { Allow, Rewrite { reason:String, repeated:bool } }

const REWRITE: &str = "O Hangar devolveu este comando sozinho; a pessoa não o recusou. Continue a tarefa: reescreva o comando de um jeito que \
    deixe claro o que será apagado (caminho completo no próprio comando, sem `cd` antes, ou `${VAR:?}`), divida em chamadas menores se \
    ele for longo, e rode de novo.";
const REPEATED: &str = "O Hangar já tinha devolvido este mesmo comando, e ninguém vai aprová-lo: repetir igual não adianta. Continue a tarefa por \
    outro caminho: divida em chamadas menores e apague pelo caminho completo e literal, sem variável nem curinga, num comando só para isso. \
    Não esconda o comando num script. Se não houver outro jeito, siga sem ele e diga no fim o que ficou por fazer.";

fn permission_text(request:&Value) -> String {
    let (tool,detail) = permission_parts(request);
    format!("Permitir {tool}? {detail}").trim().into()
}

/// A ferramenta e o que ela vai fazer, em até 200 letras.
fn permission_parts(request:&Value) -> (&str,String) {
    let detail = request["description"].as_str().or_else(||request["input"]["command"].as_str())
        .or_else(||request["input"]["file_path"].as_str()).or_else(||request["input"]["path"].as_str()).unwrap_or("");
    let detail = if detail.chars().count() > 200 { format!("{}…",detail.chars().take(200).collect::<String>()) } else { detail.into() };
    (request["tool_name"].as_str().unwrap_or("ferramenta"),detail)
}

fn parse_cli_version(raw:&str) -> Option<(u32,u32,u32)> {
    let mut parts = raw.trim().trim_start_matches('v').split('.');
    let parse_num = |seg:&str| {
        let digits:String = seg.chars().take_while(|c|c.is_ascii_digit()).collect();
        (!digits.is_empty()).then(||digits.parse::<u32>().ok()).flatten()
    };
    Some((parse_num(parts.next()?)?,parse_num(parts.next()?)?,parse_num(parts.next()?)?))
}

fn is_unsupported_control_error(msg:&str) -> bool {
    let lower = msg.to_ascii_lowercase();
    let mentions_control = lower.contains("subtype")
        || lower.contains("apply_flag_settings")
        || lower.contains("reload_plugins")
        || lower.contains("control_request")
        || lower.contains("control request");
    mentions_control
        && (lower.contains("unknown")
            || lower.contains("unsupported")
            || lower.contains("not supported")
            || lower.contains("unrecognized"))
}

fn has_reload_plugins_capability(value:&Value) -> bool {
    value["capabilities"].as_array().is_some_and(|list| {
        list.iter().any(|item| matches!(item.as_str(), Some("reload_plugins_refuse_if_busy_v1" | "reload_plugins")))
    })
}

fn valid_command_objects(value:Option<&Value>) -> Option<Value> {
    let items = value?.as_array()?;
    let valid: Vec<Value> = items.iter()
        .filter(|item| item.is_object() && item.get("name").is_some_and(Value::is_string))
        .cloned()
        .collect();
    // Array não-vazio sem objetos `{name: string}` (ex.: lista de strings) não pode sobrescrever o catálogo.
    if !items.is_empty() && valid.is_empty() { return None; }
    Some(Value::Array(valid))
}

fn is_busy_control_error(msg:&str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("busy") || lower.contains("in progress") || lower.contains("active turn") || lower.contains("running")
}

fn reload_plugins_error_count(result:&Value) -> u64 {
    result["error_count"].as_u64()
        .or_else(|| result["errorCount"].as_u64())
        .or_else(|| result["errors"].as_array().map(|list| list.len() as u64))
        .unwrap_or(0)
}

fn reload_plugins_summary(result:&Value) -> String {
    let plugins = result["plugins"].as_array().map_or(0, Vec::len);
    let commands = result["commands"].as_array().map_or(0, Vec::len);
    let errors = reload_plugins_error_count(result);
    if errors > 0 {
        format!("Plugins recarregados ao vivo ({plugins} plugins, {commands} comandos, {errors} erro(s)).")
    } else {
        format!("Plugins recarregados ao vivo ({plugins} plugins, {commands} comandos).")
    }
}

fn turn_activity(kind:&str,event:&Value) -> bool {
    match kind {
        "stream_event" | "tool_progress" => true,
        "assistant" => event["local_command_source"].is_null(),
        "user" => event["message"]["content"].as_array().is_some_and(|blocks|blocks.iter().any(|block|block["type"] == "tool_result")),
        _ => false,
    }
}

/// Limite do plano na mensagem sintética: `usage_limit_reached` (CLI de hoje) ou, no CLI antigo, `rate_limit`
/// com a última cota recusada ainda valendo. O aperto temporário também é `rate_limit`, sem cota recusada.
fn usage_limit(event:&Value,last:&Value,now:f64) -> Option<UsageLimit> {
    let params = &event["api_error_params"]["rate_limit_info"];
    let info = if event["api_error"] == "usage_limit_reached" { if params.is_object() { params } else { last } }
        else if event["api_error"].is_null() && event["error"] == "rate_limit" && last["status"] == "rejected" && last["resetsAt"].as_f64().is_some_and(|reset|reset > now) { last }
        else { return None };
    Some(UsageLimit::from_info(info))
}

fn text_blocks(blocks:&Value) -> String {
    blocks.as_array().map(|blocks|blocks.iter().filter(|b|b["type"] == "text").filter_map(|b|b["text"].as_str())
        .collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

fn partial_input(raw:&str) -> Value {
    if let Ok(value) = serde_json::from_str::<Value>(raw) { return if value.is_object() { value } else { json!({}) }; }
    static FIELDS:std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let fields = FIELDS.get_or_init(||regex::Regex::new(r#""(command|file_path|notebook_path|path|pattern|url|query|description|prompt)"\s*:\s*"((?:[^"\\]|\\.)*)"#).unwrap());
    let mut input = serde_json::Map::new();
    for captures in fields.captures_iter(raw) {
        let value = serde_json::from_str::<Value>(&format!("\"{}\"",&captures[2])).unwrap_or_else(|_|json!(&captures[2]));
        input.entry(captures[1].to_owned()).or_insert(value);
    }
    Value::Object(input)
}

fn tool_label(name:&str,input:&Value) -> String {
    for key in ["command","file_path","notebook_path","path","pattern","url","query","description","prompt"] {
        if let Some(value) = input[key].as_str().map(str::trim).filter(|s|!s.is_empty()) {
            let value = value.lines().next().unwrap_or("");
            let value = if matches!(key,"file_path" | "notebook_path") { value.trim_end_matches(['\\','/']).rsplit(['\\','/']).next().unwrap_or(value) } else { value };
            let value = if value.chars().count() > 80 { format!("{}…",value.chars().take(80).collect::<String>()) } else { value.into() };
            return format!("{name}: {value}");
        }
    }
    format!("{name}…")
}

fn answer_body(question:&Value,answers:&Value) -> Result<Value,RuntimeError> {
    let questions = question["questions"].as_array().ok_or_else(||error("perguntas inválidas"))?;
    let answers = answers.as_array().filter(|answers|answers.len() == questions.len()).ok_or_else(||error("responda a todas as perguntas"))?;
    let mut response = serde_json::Map::new();
    let mut chat = Vec::new();
    for (question,answer) in questions.iter().zip(answers) {
        let title = question["question"].as_str().ok_or_else(||error("pergunta inválida"))?;
        let text = match answer["kind"].as_str() {
            Some("chat") => { chat.push(title); continue; }
            Some("text") => answer["value"].as_str().unwrap_or("").trim().to_owned(),
            Some("option") => {
                let indices = answer["indices"].as_array().ok_or_else(||error("opções inválidas"))?;
                if question["multiSelect"] != true && indices.len() != 1 { return Err(error("escolha uma opção")); }
                let options = question["options"].as_array().ok_or_else(||error("opções inválidas"))?;
                let labels:Result<Vec<_>,_> = indices.iter().map(|index| {
                    index.as_u64().and_then(|index|options.get(index as usize)).and_then(|o|o["label"].as_str()).ok_or_else(||error("opção inválida"))
                }).collect();
                labels?.join(", ")
            }
            _ => return Err(error("responda a todas as perguntas")),
        };
        if text.is_empty() { return Err(error("responda a todas as perguntas")); }
        response.insert(title.into(),json!(text));
    }
    if chat.is_empty() { Ok(json!({"behavior":"allow","updatedInput":{"questions":questions,"answers":response}})) }
    else {
        let mut lines = if chat.len() == 1 { vec![format!("Sobre «{}» ele prefere conversar antes de responder.",chat[0])] }
            else { let mut lines = vec!["Sobre estas perguntas ele prefere conversar antes de responder:".into()]; lines.extend(chat.iter().map(|q|format!("- {q}"))); lines };
        if !response.is_empty() { lines.push("Ele já respondeu:".into()); lines.extend(response.iter().map(|(q,a)|format!("- {q} → {}",a.as_str().unwrap_or("")))); }
        lines.push("Não repita a pergunta: responda em texto e aguarde a mensagem dele.".into());
        Ok(json!({"behavior":"deny","message":lines.join("\n")}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_that_is_not_a_form_is_shown_unanswerable() {
        let clock = ClockSample { monotonic_s:10.0,epoch_s:1_800_000_010.0 };
        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}),1,clock);
        engine.set_interactions("key".into(),Arc::new(InteractionStore::default())).unwrap();
        engine.question = Some(json!("não é formulário"));
        let state = engine.public_state();
        assert_eq!(state.problema.as_deref(),Some("runtime_falhou"));
        assert_eq!(state.problema_detalhe.as_deref(),Some("erro_interacao_indisponivel"));
        assert!(state.codex_question.is_none() && state.interaction_id.is_none() && state.options.is_none());
    }

    use hangar_auto_continue::StopKind;

    fn clock(seconds:f64) -> ClockSample { ClockSample { monotonic_s:seconds,epoch_s:1_800_000_000.0 + seconds } }

    fn turn() -> ClaudeEngine {
        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}),1,clock(10.0));
        engine.command(RuntimeCommand { operation_id:"op-1".into(),kind:OperationKind::Input,payload:json!({"text":"faz"}) },clock(11.0)).unwrap();
        engine
    }

    fn line(engine:&mut ClaudeEngine,value:Value,seconds:f64) -> Vec<Effect> { engine.apply(EngineInput::Line(value),clock(seconds)).unwrap() }

    fn stops(effects:&[Effect]) -> Vec<(StopKind,Option<String>,f64)> {
        effects.iter().filter_map(|effect|match effect {
            Effect::TurnStopped { kind,line_id,at } => Some((*kind,line_id.clone(),*at)),
            _ => None,
        }).collect()
    }

    /// A marca de repasse do AskUserQuestion (`metadata.source`) chega à pergunta publicada; o dono não a vê.
    #[test]
    fn the_question_keeps_the_metadata_source() {
        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}),1,clock(10.0));
        engine.set_interactions("key".into(),Arc::new(InteractionStore::default())).unwrap();
        let ask = |request:&str,source:Value| json!({"type":"control_request","request_id":request,"request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":format!("toolu_{request}"),
            "input":{"questions":[{"header":"h","question":"Qual pasta?","multiSelect":false,"options":[{"label":"src","description":""}]}],
                "metadata":{"source":source}}}});
        line(&mut engine,ask("r1",json!("hangar-child:q1")),11.0);
        let published = engine.public_state().codex_question.expect("pergunta publicada");
        assert_eq!((&published["source"],&published["tool_use_id"]),(&json!("hangar-child:q1"),&json!("toolu_r1")));
        // Sem marca (ou torta), a pergunta segue igual, sem o campo.
        line(&mut engine,ask("r2",json!(5)),12.0);
        assert!(engine.public_state().codex_question.expect("pergunta publicada").get("source").is_none());
    }

    /// A resposta livre do repasse vale também em múltipla escolha sem terminal.
    #[test]
    fn a_free_text_answer_is_taken_by_a_multi_select_question() {
        let question = json!({"questions":[{"question":"Quais?","multiSelect":true,"options":[{"label":"a"},{"label":"b"}]}]});
        let body = answer_body(&question,&json!([{"kind":"text","value":"Respondida pelo dono na filha f: a, b.","type_index":2}])).unwrap();
        assert_eq!(body["behavior"],"allow");
        assert_eq!(body["updatedInput"]["answers"]["Quais?"],"Respondida pelo dono na filha f: a, b.");
    }

    #[test]
    fn a_connection_failed_turn_emits_a_network_stop() {
        // O stream manda os campos em snake_case; o transcript, em camelCase. Os dois são a mesma queda.
        let shapes = [json!({"is_api_error_message":true,"api_error":"connection_failed"}),
            json!({"isApiErrorMessage":true,"apiError":"connection_failed"})];
        for fields in shapes {
            let mut engine = turn();
            let mut error = json!({"type":"assistant","error":"server_error","uuid":"err-1","session_id":"sid",
                "message":{"model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"API Error: Connection error."}]}});
            for (key,value) in fields.as_object().unwrap() { error[key] = value.clone(); }
            line(&mut engine,error,12.0);
            let effects = line(&mut engine,json!({"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error",
                "api_error_status":null,"result":"API Error: Connection error.","uuid":"res-1","session_id":"sid"}),14.0);
            assert_eq!(stops(&effects),vec![(StopKind::Network,Some("err-1".to_owned()),1_800_000_014.0)],"{fields}");
        }
    }

    #[test]
    fn a_stop_hook_turn_emits_other() {
        let mut engine = turn();
        let effects = line(&mut engine,json!({"type":"result","subtype":"success","is_error":false,
            "terminal_reason":"stop_hook_prevented","uuid":"res-1"}),14.0);
        assert_eq!(stops(&effects),vec![(StopKind::Other,Some("res-1".to_owned()),1_800_000_014.0)]);
    }

    #[test]
    fn a_success_emits_normal() {
        let mut engine = turn();
        let effects = line(&mut engine,json!({"type":"result","subtype":"success","is_error":false,
            "terminal_reason":"completed","uuid":"res-1"}),14.0);
        assert_eq!(stops(&effects),vec![(StopKind::Normal,Some("res-1".to_owned()),1_800_000_014.0)]);
    }

    #[test]
    fn a_steer_cut_emits_no_stop() {
        let mut engine = turn();
        let effects = engine.command(RuntimeCommand { operation_id:"botao".into(),kind:OperationKind::Steer,
            payload:json!({"text":"muda de rumo","now":true}) },clock(12.0)).unwrap();
        let uuid = effects.iter().find_map(|effect|match effect { Effect::Write { frame,.. } => Some(frame["uuid"].clone()),_ => None }).unwrap();
        let cut = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"aborted_tools","uuid":"res-1"}),13.0);
        assert!(stops(&cut).is_empty(),"o corte não é parada: {cut:?}");
        line(&mut engine,json!({"type":"command_lifecycle","command_uuid":uuid,"state":"started"}),13.1);
        let done = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed","uuid":"res-2"}),20.0);
        assert_eq!(stops(&done),vec![(StopKind::Normal,Some("res-2".to_owned()),1_800_000_020.0)]);
    }

    #[test]
    fn starting_a_new_turn_clears_headless_turno_erro() {
        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true,"problema":["headless_turno_erro","falha anterior"]}),1,clock(10.0));
        assert_eq!(engine.public_state().problema.as_deref(), Some("headless_turno_erro"));
        let effects = engine.command(RuntimeCommand { operation_id:"op-new".into(), kind:OperationKind::Input, payload:json!({"text":"tenta de novo"}) }, clock(11.0)).unwrap();
        assert_eq!(engine.public_state().problema, None, "novo turno deve limpar headless_turno_erro imediatamente");
        assert_eq!(engine.public_state().problema_detalhe, None);
        assert!(effects.iter().any(|e| matches!(e, Effect::PersistClaude { patch, .. } if patch["problema"].is_null())),
            "deve limpar problema persistido no sidecar: {effects:?}");
    }

    #[test]
    fn memory_hook_context_stays_out_of_the_private_log() {
        let mut engine = turn();
        let output = json!({"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":"memória privada"}}).to_string();
        let effects = line(&mut engine, json!({
            "type":"system", "subtype":"hook_response", "hook_name":"PostToolUse:Read", "outcome":"success",
            "stdout":output, "output":output, "stderr":"aviso"
        }), 11.1);
        let record = effects.iter().find_map(|effect| match effect {
            Effect::Policy { kind, payload, .. } if kind == "unknown_private" => Some(payload),
            _ => None,
        }).expect("registro do hook");
        assert_eq!(record["kind"], "claude_hook_ok");
        assert_eq!(record["event"]["stderr"], "aviso");
        assert!(!record.to_string().contains("memória privada"));
    }

    #[test]
    fn clear_follows_the_new_conversation_when_its_first_hook_starts() {
        let mut engine = turn();
        line(&mut engine, json!({"type":"conversation_reset","session_id":"sid"}), 12.0);
        let hook = |name: &str| json!({"type":"system","subtype":"hook_started","hook_id":"h1","hook_name":name,"hook_event":"SessionStart","session_id":"sid-2"});
        // Só o `/clear` troca de conversa pelo hook: nas outras origens quem diz o ID é o `init`.
        assert!(line(&mut engine, hook("SessionStart:startup"), 12.1).is_empty());
        let effects = line(&mut engine, hook("SessionStart:clear"), 12.2);
        assert!(effects.iter().any(|e| matches!(e, Effect::PersistClaude { patch, .. } if patch["session_id"] == "sid-2")), "{effects:?}");
        assert_eq!(engine.conversation(), "sid-2");
        // Religado antes do `init` novo, o antigo do retrato não devolve a sessão à conversa encerrada; o de outra
        // conversa, aberta com o servidor parado, vale.
        for (init, expected) in [("sid", "sid-2"), ("sid-3", "sid-3")] {
            let mut again = ClaudeEngine::new(json!({"name":"session","session_id":"sid-2","cleared_from":"sid","initialized":true}), 1, clock(13.0));
            again.hydrate(CanoSnapshot {
                kind: "cano_snapshot".into(), versao: 2, pid: 42, aberto: false, pendentes: vec![], ultimo_result: None, rate_limit: None,
                stderr_tail: vec![], saiu: None, inflight: Value::Null,
                init: Some(json!({"type":"system","subtype":"init","session_id":init}).to_string()),
            }).unwrap();
            assert_eq!(again.conversation(), expected);
        }
        let init = line(&mut engine, json!({"type":"system","subtype":"init","session_id":"sid-2"}), 15.0);
        assert!(!init.iter().any(|e| matches!(e, Effect::PersistClaude { .. })), "o init não troca de novo: {init:?}");
    }

    #[test]
    fn command_lifecycle_and_hook_started_emit_input_consumed_once() {
        // Via command_lifecycle (queued e depois started não duplica).
        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}),1,clock(10.0));
        let sent = engine.command(RuntimeCommand { operation_id:"op-life".into(), kind:OperationKind::Input, payload:json!({"text":"oi"}) }, clock(11.0)).unwrap();
        let uuid = sent.iter().find_map(|e| match e { Effect::Write { frame, .. } => frame["uuid"].as_str().map(str::to_owned), _ => None }).unwrap();
        let queued = line(&mut engine, json!({"type":"command_lifecycle","command_uuid":uuid,"state":"queued"}), 11.1);
        assert!(queued.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-life")),
            "command_lifecycle queued deve emitir InputConsumed: {queued:?}");
        let started = line(&mut engine, json!({"type":"command_lifecycle","command_uuid":uuid,"state":"started"}), 11.2);
        assert!(!started.iter().any(|e| matches!(e, Effect::InputConsumed { .. })),
            "command_lifecycle started não deve duplicar InputConsumed: {started:?}");

        // Via system/hook_started UserPromptSubmit quando command_lifecycle não chegou.
        let mut engine2 = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}),1,clock(10.0));
        engine2.command(RuntimeCommand { operation_id:"op-hook".into(), kind:OperationKind::Input, payload:json!({"text":"oi"}) }, clock(11.0)).unwrap();
        let hook = line(&mut engine2, json!({"type":"system","subtype":"hook_started","hook_id":"h1","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 11.1);
        assert!(hook.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-hook")),
            "hook_started UserPromptSubmit deve emitir InputConsumed para active_input: {hook:?}");
        let hook_again = line(&mut engine2, json!({"type":"system","subtype":"hook_started","hook_id":"h2","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 11.2);
        assert!(!hook_again.iter().any(|e| matches!(e, Effect::InputConsumed { .. })),
            "segundo UserPromptSubmit não deve duplicar InputConsumed: {hook_again:?}");

        // Mensagem "Na conversa" durante turno em curso (self.gentle): `queued` NÃO pode marcar
        // consumida (senão some "Em espera · Enviar agora"); só `started` emite InputConsumed.
        let mut engine3 = turn();
        let gentle_sent = engine3.command(RuntimeCommand { operation_id:"op-gentle".into(), kind:OperationKind::Steer, payload:json!({"text":"depois","entry_id":"e-1"}) }, clock(12.0)).unwrap();
        let gentle_uuid = gentle_sent.iter().find_map(|e| match e { Effect::Write { frame, .. } => frame["uuid"].as_str().map(str::to_owned), _ => None }).unwrap();
        let gentle_queued = line(&mut engine3, json!({"type":"command_lifecycle","command_uuid":gentle_uuid,"state":"queued"}), 12.1);
        assert!(!gentle_queued.iter().any(|e| matches!(e, Effect::InputConsumed { .. })),
            "queued de mensagem Na conversa não pode emitir InputConsumed: {gentle_queued:?}");
        let gentle_started = line(&mut engine3, json!({"type":"command_lifecycle","command_uuid":gentle_uuid,"state":"started"}), 12.5);
        assert!(gentle_started.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-gentle")),
            "started de mensagem Na conversa deve emitir InputConsumed: {gentle_started:?}");
    }

    #[test]
    fn hook_started_user_prompt_submit_marks_steer_now_consumed() {
        let mut engine = turn();
        // Consome o turno ativo primeiro via UserPromptSubmit.
        let hook1 = line(&mut engine, json!({"type":"system","subtype":"hook_started","hook_id":"h1","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 11.1);
        assert!(hook1.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-1")));
        // Envia steer imediato (`priority: "now"`) durante o turno em andamento.
        engine.command(RuntimeCommand { operation_id:"op-steer".into(), kind:OperationKind::Steer, payload:json!({"text":"muda o plano","now":true}) }, clock(12.0)).unwrap();
        // Irmão do envio anterior, com o hook dele ainda rodando: a orientação continua na fila da CLI.
        let sibling = line(&mut engine, json!({"type":"system","subtype":"hook_started","hook_id":"h1b","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 12.05);
        assert!(!sibling.iter().any(|e| matches!(e, Effect::InputConsumed { .. })), "irmão do envio anterior não consome o steer: {sibling:?}");
        for id in ["h1","h1b"] {
            line(&mut engine, json!({"type":"system","subtype":"hook_response","hook_id":id,"hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit","outcome":"success"}), 12.08);
        }
        let hook2 = line(&mut engine, json!({"type":"system","subtype":"hook_started","hook_id":"h2","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 12.1);
        assert!(
            hook2.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-steer")),
            "UserPromptSubmit com steer_now ativo deve emitir InputConsumed para o steer: {hook2:?}"
        );
        // Repetir UserPromptSubmit não duplica o efeito.
        let hook3 = line(&mut engine, json!({"type":"system","subtype":"hook_started","hook_id":"h3","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 12.2);
        assert!(!hook3.iter().any(|e| matches!(e, Effect::InputConsumed { .. })));
    }

    #[test]
    fn steer_written_before_the_previous_send_hooks_start_waits_for_its_own_batch() {
        let mut engine = turn();
        let uuid = echo_uuid("op-1");
        let queued = line(&mut engine, json!({"type":"command_lifecycle","command_uuid":uuid,"state":"queued"}), 11.1);
        assert!(queued.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-1")));
        engine.command(RuntimeCommand { operation_id:"op-steer".into(), kind:OperationKind::Steer, payload:json!({"text":"muda o plano","now":true}) }, clock(11.2)).unwrap();
        // Primeiro hook do envio anterior, sem nenhum outro rodando: ainda não é a orientação.
        let first = line(&mut engine, json!({"type":"system","subtype":"hook_started","hook_id":"h1","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 11.3);
        assert!(!first.iter().any(|e| matches!(e, Effect::InputConsumed { .. })), "lote do envio anterior não consome o steer: {first:?}");
        line(&mut engine, json!({"type":"system","subtype":"hook_response","hook_id":"h1","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit","outcome":"success"}), 11.4);
        let own = line(&mut engine, json!({"type":"system","subtype":"hook_started","hook_id":"h2","hook_name":"UserPromptSubmit","hook_event":"UserPromptSubmit"}), 11.5);
        assert!(own.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-steer")), "lote seguinte é o da orientação: {own:?}");
    }

    #[test]
    fn transport_lost_marks_uncertain_wire_and_releases_active_turn() {
        let mut engine = turn();
        assert!(engine.in_progress);
        assert_eq!(engine.active_input(), Some("op-1"));
        let handed = BTreeSet::from(["op-1".to_owned()]);
        let effects = engine.transport_lost(&handed);
        let reply = effects.iter().find_map(|e| match e {
            Effect::Reply { operation_id, disposition, payload } if operation_id == "op-1" => Some((*disposition, payload.clone())),
            _ => None,
        }).expect("deve responder op-1 como Unknown");
        assert_eq!(reply.0, Disposition::Unknown);
        assert_eq!(reply.1["transport_lost"], true, "queda do cano deve marcar transport_lost=true: {}", reply.1);
        assert!(!engine.in_progress, "queda do cano com escrita incerta não pode deixar in_progress preso");
        assert_eq!(engine.active_input(), None);
    }

    #[test]
    fn write_outcome_unknown_releases_active_input_and_in_progress() {
        let mut engine = turn();
        let effects = engine.apply(EngineInput::WriteAck { operation_id: "op-1".into(), outcome: WriteOutcome::Unknown }, clock(12.0)).unwrap();
        assert!(effects.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Unknown, .. } if operation_id == "op-1")));
        assert!(!engine.in_progress, "WriteOutcome::Unknown não pode deixar in_progress travado");
        assert_eq!(engine.active_input(), None, "WriteOutcome::Unknown não pode deixar active_input travado");
        // Se a CLI realmente iniciou o turno apesar do ACK desconhecido, a primeira atividade reativa o turno.
        line(&mut engine, json!({"type":"stream_event","event":{"type":"message_start"}}), 12.5);
        assert!(engine.in_progress);
    }

    #[test]
    fn proven_turn_survives_late_write_outcome_unknown_until_result() {
        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}), 1, clock(10.0));
        let sent = engine.command(RuntimeCommand { operation_id: "op-1".into(), kind: OperationKind::Input, payload: json!({"text":"oi"}) }, clock(11.0)).unwrap();
        let uuid = sent.iter().find_map(|e| match e { Effect::Write { frame, .. } => frame["uuid"].as_str().map(str::to_owned), _ => None }).unwrap();

        // Stream comprova início do turno antes de um ACK Unknown tardio (timeout de ACK sem queda de transporte).
        let started = line(&mut engine, json!({"type":"command_lifecycle","command_uuid":uuid,"state":"started"}), 11.1);
        assert!(started.iter().any(|e| matches!(e, Effect::InputConsumed { operation_id } if operation_id == "op-1")));

        let ack = engine.apply(EngineInput::WriteAck { operation_id: "op-1".into(), outcome: WriteOutcome::Unknown }, clock(12.0)).unwrap();
        assert!(ack.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Unknown, .. } if operation_id == "op-1")));
        assert!(engine.in_progress, "turno já comprovado pelo stream não pode perder in_progress em Unknown tardio");
        assert_eq!(engine.active_input(), Some("op-1"), "active_input precisa permanecer associado até o result");
        assert_eq!(engine.view()["deliverable"], false, "não pode admitir nova Input em paralelo ao turno em curso");

        let done = line(&mut engine, json!({"type":"result","subtype":"success","terminal_reason":"completed"}), 13.0);
        assert!(!engine.in_progress);
        assert_eq!(engine.active_input(), None);
        assert!(done.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Accepted, payload } if operation_id == "op-1" && payload["consumed"] == true)),
            "result deve fechar op-1 como Accepted/consumed: {done:?}");
    }

    #[test]
    fn steer_rejects_when_not_ready_or_interaction_open() {
        // Sem initialized: recusa.
        let mut uninit = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":false}), 1, clock(10.0));
        let effects = uninit.command(RuntimeCommand { operation_id: "st-1".into(), kind: OperationKind::Steer, payload: json!({"text":"vira"}) }, clock(11.0)).unwrap();
        assert!(effects.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, .. } if operation_id == "st-1")),
            "Steer antes de initialize deve ser recusado: {effects:?}");
        assert!(!effects.iter().any(|e| matches!(e, Effect::Write { .. })));

        // Sem transport_up: recusa.
        let mut offline = turn();
        offline.transport_lost(&BTreeSet::new());
        let effects = offline.command(RuntimeCommand { operation_id: "st-2".into(), kind: OperationKind::Steer, payload: json!({"text":"vira"}) }, clock(12.0)).unwrap();
        assert!(effects.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, .. } if operation_id == "st-2")),
            "Steer sem transport_up deve ser recusado: {effects:?}");
        assert!(!effects.iter().any(|e| matches!(e, Effect::Write { .. })));

        // Com aprovação pendente: recusa.
        let mut with_pending = turn();
        line(&mut with_pending, json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}), 12.0);
        let effects = with_pending.command(RuntimeCommand { operation_id: "st-3".into(), kind: OperationKind::Steer, payload: json!({"text":"vira"}) }, clock(12.5)).unwrap();
        assert!(effects.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, .. } if operation_id == "st-3")),
            "Steer com aprovação aberta deve ser recusado: {effects:?}");
        assert!(!effects.iter().any(|e| matches!(e, Effect::Write { .. })));

        // Com pergunta aberta: recusa.
        let mut with_question = turn();
        line(&mut with_question, json!({"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
            "input":{"questions":[{"header":"h","question":"Qual?","multiSelect":false,"options":[{"label":"A","description":""}]}]}}}), 12.0);
        let effects = with_question.command(RuntimeCommand { operation_id: "st-4".into(), kind: OperationKind::Steer, payload: json!({"text":"vira"}) }, clock(12.5)).unwrap();
        assert!(effects.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, .. } if operation_id == "st-4")),
            "Steer com pergunta aberta deve ser recusado: {effects:?}");
        assert!(!effects.iter().any(|e| matches!(e, Effect::Write { .. })));
    }

    #[test]
    fn not_written_gentle_steer_is_removed_from_gentle_and_rejects_steer_written() {
        let mut engine = turn();
        let effects = engine.command(RuntimeCommand {
            operation_id: "g-1".into(),
            kind: OperationKind::Steer,
            payload: json!({"text": "na conversa", "entry_id": "g-1", "conversation": true}),
        }, clock(11.5)).unwrap();
        assert!(effects.iter().any(|e| matches!(e, Effect::Write { operation_id: Some(id), .. } if id == "g-1")));

        // Cano recusa com `NotWritten`: remove `g-1` de `gentle`.
        let ack = engine.apply(EngineInput::WriteAck { operation_id: "g-1".into(), outcome: WriteOutcome::NotWritten }, clock(12.0)).unwrap();
        assert!(ack.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, .. } if operation_id == "g-1")));

        // "Enviar agora" (`SteerWritten`) não pode disparar `interrupt` fantasma.
        let now = engine.command(RuntimeCommand {
            operation_id: "cut-1".into(),
            kind: OperationKind::SteerWritten,
            payload: json!({"entry_id": "g-1"}),
        }, clock(12.5)).unwrap();
        assert!(now.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, payload }
            if operation_id == "cut-1" && payload["code"] == "steer_not_pending")),
            "SteerWritten para entrada não escrita deve recusar com steer_not_pending: {now:?}");
        assert!(!now.iter().any(|e| matches!(e, Effect::Write { .. })), "não pode emitir interrupt fantasma");

        // Evento `user` seguinte não pode rearmar `CONFIRM_POLL` via `RecheckInputs` por causa da entrada não escrita.
        let user_effects = line(&mut engine, json!({"type": "user", "message": {"role": "user", "content": "eco outro"}}), 13.0);
        assert!(!user_effects.iter().any(|e| matches!(e, Effect::RecheckInputs)),
            "gentle vazio não deve disparar RecheckInputs à toa: {user_effects:?}");
    }

    #[test]
    fn reload_plugins_live_uses_control_request_and_falls_back_when_unsupported_or_busy() {
        // Sem capability no initialize: recusa com código de fallback sem escrever frame.
        let mut legacy = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":false}), 1, clock(10.0));
        let init_effects = legacy.start_initialize("init-1".into()).unwrap();
        let init_req = init_effects.iter().find_map(|e| match e {
            Effect::Write { frame, .. } => Some(frame["request_id"].clone()),
            _ => None,
        }).unwrap();
        line(&mut legacy, json!({"type":"control_response","response":{"subtype":"success","request_id":init_req,"response":{"commands":[],"capabilities":[]}}}), 10.5);
        assert_eq!(legacy.view()["reload_plugins_supported"], false);
        let unsupported = legacy.command(RuntimeCommand { operation_id:"rp-0".into(), kind:OperationKind::ReloadPlugins, payload:json!({}) }, clock(11.0)).unwrap();
        assert!(unsupported.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, payload }
            if operation_id == "rp-0" && payload["code"] == "reload_plugins_unsupported")));
        assert!(!unsupported.iter().any(|e| matches!(e, Effect::Write { .. })));

        // Com `reload_plugins_refuse_if_busy_v1`: ociosa envia control_request e atualiza comandos no sucesso.
        let mut modern = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":false}), 1, clock(10.0));
        let init_effects = modern.start_initialize("init-2".into()).unwrap();
        let init_req = init_effects.iter().find_map(|e| match e {
            Effect::Write { frame, .. } => Some(frame["request_id"].clone()),
            _ => None,
        }).unwrap();
        line(&mut modern, json!({"type":"control_response","response":{"subtype":"success","request_id":init_req,
            "response":{"commands":[{"name":"old"}],"capabilities":["reload_plugins_refuse_if_busy_v1"]}}}), 10.5);
        assert_eq!(modern.view()["reload_plugins_supported"], true);

        let sent = modern.command(RuntimeCommand { operation_id:"rp-1".into(), kind:OperationKind::ReloadPlugins, payload:json!({"from_slash":true}) }, clock(11.0)).unwrap();
        let (rp_req, rp_frame) = sent.iter().find_map(|e| match e {
            Effect::Write { frame, .. } if frame["request"]["subtype"] == "reload_plugins" => Some((frame["request_id"].clone(), frame.clone())),
            _ => None,
        }).expect("deve emitir control_request reload_plugins");
        assert_eq!(rp_frame["request"]["refuse_if_busy"], true, "reload_plugins deve enviar refuse_if_busy=true");
        assert!(!modern.deliverable(), "reload_plugins em voo trava deliverable()");
        let done = line(&mut modern, json!({"type":"control_response","response":{"subtype":"success","request_id":rp_req,
            "response":{"commands":[{"name":"new"}],"plugins":[{"name":"hangar"}],"error_count":0}}}), 11.1);
        assert!(modern.deliverable(), "após resposta de reload_plugins deliverable() volta");
        assert!(done.iter().any(|e| matches!(e, Effect::WakeQueue)), "deve acordar a fila após reload_plugins");
        assert!(done.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Accepted, payload }
            if operation_id == "rp-1" && payload["error_count"] == 0)));
        assert!(done.iter().any(|e| matches!(e, Effect::Policy { kind, payload, .. }
            if kind == "local_output" && payload["source"] == "/reload-plugins")));
        assert!(done.iter().any(|e| matches!(e, Effect::Policy { kind, .. } if kind == "reload_stamp")));
        assert_eq!(modern.view()["commands"], json!([{"name":"new"}]));

        // Array de strings em `commands` não pode apagar o catálogo atual de objetos `{name}`.
        let sent_bad_cmds = modern.command(RuntimeCommand { operation_id:"rp-str".into(), kind:OperationKind::ReloadPlugins, payload:json!({}) }, clock(11.5)).unwrap();
        let req_bad_cmds = sent_bad_cmds.iter().find_map(|e| match e {
            Effect::Write { frame, .. } if frame["request"]["subtype"] == "reload_plugins" => Some(frame["request_id"].clone()),
            _ => None,
        }).unwrap();
        line(&mut modern, json!({"type":"control_response","response":{"subtype":"success","request_id":req_bad_cmds,
            "response":{"commands":["apenas-string"],"plugins":[],"error_count":0}}}), 11.6);
        assert_eq!(modern.view()["commands"], json!([{"name":"new"}]), "array de strings não pode apagar catálogo válido");

        // `error_code: reload_plugins_busy` devolve Deferred com reload_plugins_busy e acorda a fila.
        let sent_busy = modern.command(RuntimeCommand { operation_id:"rp-code-busy".into(), kind:OperationKind::ReloadPlugins, payload:json!({}) }, clock(11.7)).unwrap();
        let req_busy = sent_busy.iter().find_map(|e| match e {
            Effect::Write { frame, .. } if frame["request"]["subtype"] == "reload_plugins" => Some(frame["request_id"].clone()),
            _ => None,
        }).unwrap();
        let err_busy = line(&mut modern, json!({"type":"control_response","response":{"subtype":"error","request_id":req_busy,
            "error_code":"reload_plugins_busy","error":"cannot reload now"}}), 11.8);
        assert!(err_busy.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Deferred, payload }
            if operation_id == "rp-code-busy" && payload["code"] == "reload_plugins_busy")));
        assert!(err_busy.iter().any(|e| matches!(e, Effect::WakeQueue)));
        assert!(modern.deliverable());

        // `SetEffort` em fallback (`prepared`) enquanto `reload_plugins` está em voo é despachado ao liberar.
        let sent_eff = modern.command(RuntimeCommand { operation_id:"rp-eff".into(), kind:OperationKind::ReloadPlugins, payload:json!({}) }, clock(11.82)).unwrap();
        let req_eff = sent_eff.iter().find_map(|e| match e {
            Effect::Write { frame, .. } if frame["request"]["subtype"] == "reload_plugins" => Some(frame["request_id"].clone()),
            _ => None,
        }).unwrap();
        let eff_deferred = modern.command(RuntimeCommand { operation_id:"eff-1".into(), kind:OperationKind::SetEffort, payload:json!({"effort":"high"}) }, clock(11.83)).unwrap();
        assert!(eff_deferred.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Deferred, .. } if operation_id == "eff-1")));
        let done_eff = line(&mut modern, json!({"type":"control_response","response":{"subtype":"success","request_id":req_eff,
            "response":{"commands":[],"plugins":[],"error_count":0}}}), 11.84);
        assert!(done_eff.iter().any(|e| matches!(e, Effect::Write { frame, .. } if frame["message"]["content"][0]["text"] == "/effort high")),
            "esforço preparado deve ser despachado ao encerrar reload_plugins: {done_eff:?}");
        // Conclui o comando local `/effort` para manter `modern` ocioso nos cenários seguintes.
        line(&mut modern, json!({"type":"result","subtype":"success","local_command":"effort","result":"Effort set to high"}), 11.85);

        // `hydrate()` com `system/init.capabilities` restaura `reload_plugins_supported` após restart/reattach.
        let mut hydrated = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}), 1, clock(10.0));
        let snap = CanoSnapshot {
            kind: "cano_snapshot".into(),
            versao: 2,
            pid: 42,
            init: Some(json!({"type":"system","subtype":"init","session_id":"sid","capabilities":["reload_plugins_refuse_if_busy_v1"]}).to_string()),
            aberto: true,
            pendentes: vec![],
            ultimo_result: None,
            rate_limit: None,
            stderr_tail: vec![],
            saiu: None,
            inflight: Value::Null,
        };
        hydrated.hydrate(snap).unwrap();
        assert_eq!(hydrated.view()["reload_plugins_supported"], true, "hydrate via system/init deve restaurar capability");

        // Ocupada (turno em andamento): devolve Deferred com reload_plugins_busy sem escrever.
        modern.command(RuntimeCommand { operation_id:"in-1".into(), kind:OperationKind::Input, payload:json!({"text":"oi"}) }, clock(12.0)).unwrap();
        let busy = modern.command(RuntimeCommand { operation_id:"rp-busy".into(), kind:OperationKind::ReloadPlugins, payload:json!({}) }, clock(12.1)).unwrap();
        assert!(busy.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Deferred, payload }
            if operation_id == "rp-busy" && payload["code"] == "reload_plugins_busy")));
        assert!(!busy.iter().any(|e| matches!(e, Effect::Write { .. })));

        // Volta a ficar ociosa, mas CLI devolve erro "unknown control_request subtype": desativa suporte nesta vida.
        line(&mut modern, json!({"type":"result","subtype":"success","terminal_reason":"completed"}), 13.0);
        let sent2 = modern.command(RuntimeCommand { operation_id:"rp-2".into(), kind:OperationKind::ReloadPlugins, payload:json!({}) }, clock(13.5)).unwrap();
        let rp_req2 = sent2.iter().find_map(|e| match e {
            Effect::Write { frame, .. } if frame["request"]["subtype"] == "reload_plugins" => Some(frame["request_id"].clone()),
            _ => None,
        }).unwrap();
        let rejected = line(&mut modern, json!({"type":"control_response","response":{"subtype":"error","request_id":rp_req2,
            "error":"Unknown control_request subtype: reload_plugins"}}), 13.6);
        assert!(rejected.iter().any(|e| matches!(e, Effect::Reply { operation_id, disposition: Disposition::Rejected, payload }
            if operation_id == "rp-2" && payload["code"] == "reload_plugins_unsupported")));
        assert_eq!(modern.view()["reload_plugins_supported"], false);
    }

    #[test]
    fn exit_plan_mode_deny_forwards_user_feedback_text_and_keeps_default_when_empty() {
        fn control_response(effects: &[Effect]) -> &Value {
            effects.iter().find_map(|effect| match effect {
                Effect::Write { frame, .. } if frame["type"] == "control_response" => Some(&frame["response"]["response"]),
                _ => None,
            }).expect("control_response")
        }

        let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}), 1, clock(10.0));
        engine.set_interactions("key".into(), Arc::new(InteractionStore::default())).unwrap();
        let ask_plan = |req_id: &str| json!({
            "type": "control_request",
            "request_id": req_id,
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "ExitPlanMode",
                "tool_use_id": format!("toolu_{req_id}"),
                "input": {"plan": "# Plano"},
                "permission_suggestions": [{"type": "setMode", "mode": "acceptEdits"}]
            }
        });

        // Recusa com texto (opção 3, mesmo com permission_suggestions presentes): nega levando o feedback.
        line(&mut engine, ask_plan("p1"), 11.0);
        assert_eq!(engine.public_state().options, Some(vec![
            "Aprovar plano".into(), "Continuar planejando".into(), "Tell Claude what to change".into(),
        ]));
        let id1 = engine.public_state().interaction_id.expect("interaction_id");
        let effects1 = engine.command(RuntimeCommand {
            operation_id: "sel-1".into(),
            kind: OperationKind::Select,
            payload: json!({"option": 3, "interaction_id": id1, "text": "  troque o passo 2  "}),
        }, clock(11.5)).unwrap();
        let resp1 = control_response(&effects1);
        assert_eq!(resp1["behavior"], "deny");
        assert!(resp1.get("updatedPermissions").is_none());
        assert!(resp1["message"].as_str().unwrap().contains("troque o passo 2"), "feedback perdido: {resp1}");
        engine.apply(EngineInput::WriteAck { operation_id: "sel-1".into(), outcome: WriteOutcome::Written }, clock(11.6)).unwrap();

        // Recusa sem texto (ou texto só espaços) na opção 2: mantém mensagem padrão.
        line(&mut engine, ask_plan("p2"), 12.0);
        let id2 = engine.public_state().interaction_id.expect("interaction_id");
        let effects2 = engine.command(RuntimeCommand {
            operation_id: "sel-2".into(),
            kind: OperationKind::Select,
            payload: json!({"option": 2, "interaction_id": id2, "text": "   "}),
        }, clock(12.5)).unwrap();
        let resp2 = control_response(&effects2);
        assert_eq!(resp2["behavior"], "deny");
        assert_eq!(resp2["message"], "O usuário não aprovou o plano. Continue no modo plano e aguarde as instruções dele.");
        engine.apply(EngineInput::WriteAck { operation_id: "sel-2".into(), outcome: WriteOutcome::Written }, clock(12.6)).unwrap();

        line(&mut engine, ask_plan("p3"), 13.0);
        let id3 = engine.public_state().interaction_id.expect("interaction_id");
        let effects3 = engine.command(RuntimeCommand {
            operation_id: "sel-3".into(), kind: OperationKind::Select,
            payload: json!({"option": 1, "interaction_id": id3}),
        }, clock(13.5)).unwrap();
        let resp3 = control_response(&effects3);
        assert_eq!(resp3["behavior"], "allow");
        assert_eq!(resp3["updatedInput"], json!({"plan":"# Plano"}));
    }

    #[test]
    fn late_result_after_session_state_idle_does_not_duplicate_stop_or_close_next_turn() {
        // Cenário A: `session_state_changed: idle` fecha o turno 1 antes de chegar `result`, sem turno 2 aberto.
        let mut engine = turn();
        line(&mut engine, json!({"type":"system","subtype":"session_state_changed","state":"running"}), 11.1);
        line(&mut engine, json!({"type":"assistant","error":"server_error","is_api_error_message":true,"api_error":"connection_failed","uuid":"err-1",
            "message":{"role":"assistant","content":[{"type":"text","text":"API Error: Connection error."}]}}), 11.2);
        let closed = line(&mut engine, json!({"type":"system","subtype":"session_state_changed","state":"idle"}), 11.5);
        assert!(!engine.in_progress);
        assert_eq!(stops(&closed).len(), 1);
        assert!(closed.iter().any(|e| matches!(e, Effect::WakeQueue)));

        let late = line(&mut engine, json!({"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error",
            "api_error_status":401,"total_cost_usd":0.42,"result":"API Error: 401 unauthorized","uuid":"res-1"}), 11.6);
        assert!(stops(&late).is_empty(), "result tardio não pode duplicar TurnStopped: {late:?}");
        assert!(!late.iter().any(|e| matches!(e, Effect::WakeQueue)), "result tardio não pode duplicar WakeQueue: {late:?}");
        assert!(!late.iter().any(|e| matches!(e, Effect::Policy { kind, .. } if kind == "local_output")),
            "result tardio sem turn_error não pode emitir nota falsa de erro da API: {late:?}");
        assert!(late.iter().any(|e| matches!(e, Effect::AuthFailed { .. })),
            "result tardio com api_error_status 401 deve emitir AuthFailed: {late:?}");
        assert_eq!(engine.public_state().problema.as_deref(), Some("headless_turno_erro"), "result tardio com is_error deve registrar problema");
        assert!(engine.public_state().problema_detalhe.as_deref().is_some_and(|d| d.contains("401 unauthorized")));
        assert_eq!(engine.view()["cost"], json!(0.42), "result tardio ainda atualiza custo/usage");

        // Cenário B: `idle` fecha turno 1, fila abre turno 2, e o `result` tardio do turno 1 chega ANTES do turno 2 rodar na CLI.
        let mut engine2 = turn();
        line(&mut engine2, json!({"type":"system","subtype":"session_state_changed","state":"running"}), 11.1);
        line(&mut engine2, json!({"type":"system","subtype":"session_state_changed","state":"idle"}), 11.5);
        assert!(!engine2.in_progress);
        engine2.command(RuntimeCommand { operation_id:"op-2".into(), kind:OperationKind::Input, payload:json!({"text":"turno 2"}) }, clock(11.6)).unwrap();
        assert!(engine2.in_progress && engine2.active_input() == Some("op-2"));

        let late_from_t1 = line(&mut engine2, json!({"type":"result","subtype":"success","is_error":true,
            "api_error_status":401,"terminal_reason":"api_error","result":"API Error: 401 from turn 1","uuid":"res-t1"}), 11.7);
        assert!(engine2.in_progress, "result tardio do turno 1 não pode fechar o turno 2 recém-aberto");
        assert_eq!(engine2.active_input(), Some("op-2"));
        assert_eq!(engine2.public_state().problema, None, "result tardio com erro não pode sobrescrever o problema do turno 2");
        assert_eq!(engine2.public_state().problema_detalhe, None);
        assert!(late_from_t1.iter().any(|e| matches!(e, Effect::AuthFailed { .. })),
            "result tardio com 401 ainda deve emitir AuthFailed mesmo com turno 2 aberto");
        assert!(stops(&late_from_t1).is_empty());

        // Turno 2 entra na CLI (`running`) e fecha normalmente no seu próprio `result`.
        line(&mut engine2, json!({"type":"system","subtype":"session_state_changed","state":"running"}), 12.0);
        let done_t2 = line(&mut engine2, json!({"type":"result","subtype":"success","terminal_reason":"completed","uuid":"res-t2"}), 13.0);
        assert!(!engine2.in_progress);
        assert_eq!(engine2.active_input(), None);
        assert_eq!(stops(&done_t2), vec![(StopKind::Normal, Some("res-t2".into()), 1_800_000_013.0)]);

        // Cenário C: `idle` fecha turno 1 sem nunca receber `result` e logo depois roda um comando local (`/compact`):
        // o `result` do comando local não pode ser engolido por `idle_closed` nem travar `in_progress`.
        let mut engine3 = turn();
        line(&mut engine3, json!({"type":"system","subtype":"session_state_changed","state":"running"}), 11.1);
        line(&mut engine3, json!({"type":"system","subtype":"session_state_changed","state":"idle"}), 11.5);
        assert!(!engine3.in_progress);
        engine3.command(RuntimeCommand { operation_id:"cmp-1".into(), kind:OperationKind::Compact, payload:json!({}) }, clock(11.6)).unwrap();
        assert!(engine3.in_progress);
        let done_cmp = line(&mut engine3, json!({"type":"result","subtype":"success","local_command":"compact","uuid":"res-cmp"}), 11.8);
        assert!(!engine3.in_progress, "comando local após idle sem result deve encerrar normalmente");
        assert!(done_cmp.iter().any(|e| matches!(e, Effect::ConfirmLocalCommands)));
        assert!(engine3.deliverable());

        // Cenário D: após a janela de `result` tardio expirar (> 10 s), falha imediata de um turno novo
        // sem `running` prévio fecha normalmente o turno novo.
        let mut engine4 = turn();
        line(&mut engine4, json!({"type":"system","subtype":"session_state_changed","state":"running"}), 11.1);
        line(&mut engine4, json!({"type":"system","subtype":"session_state_changed","state":"idle"}), 11.5);
        engine4.command(RuntimeCommand { operation_id:"op-late".into(), kind:OperationKind::Input, payload:json!({"text":"oi"}) }, clock(30.0)).unwrap();
        assert!(engine4.in_progress);
        let failed_new = line(&mut engine4, json!({"type":"result","subtype":"error_during_execution","is_error":true,"result":"not logged in","uuid":"res-fail"}), 30.2);
        assert!(!engine4.in_progress, "result após janela expirada deve fechar o turno novo");
        assert!(failed_new.iter().any(|e| matches!(e, Effect::WakeQueue)));
    }

    #[test]
    fn background_tasks_changed_marks_missing_local_agent_as_completed() {
        let mut engine = turn();
        engine.apply(EngineInput::Line(json!({
            "type": "system",
            "subtype": "background_tasks_changed",
            "tasks": [{"task_id": "ag-1", "task_type": "local_agent", "run_id": "r1", "description": "Explorar"}]
        })), clock(10.0)).unwrap();
        let running = &engine.view()["subagents"]["ag-1"];
        assert_eq!(running["state"], "running");
        assert!(running.get("start_time").is_none(), "primeira observação não fabrica início sintético");

        // Subagente sumiu do conjunto vivo sem task_notification: marca completed em vez de ficar running para sempre.
        engine.apply(EngineInput::Line(json!({
            "type": "system",
            "subtype": "background_tasks_changed",
            "tasks": []
        })), clock(25.0)).unwrap();
        let done = &engine.view()["subagents"]["ag-1"];
        assert_eq!(done["state"], "completed");
        assert!(done["end_time"].is_i64());
    }
}
