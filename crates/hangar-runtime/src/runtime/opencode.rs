//! Motor do OpenCode: a conversa vive no serviço local dele, que o terminal também usa. Daqui saem quadros de
//! pedidos HTTP; o `opencode_link` os executa e devolve retrato, eventos e respostas como linhas.
use super::{LiveBuffer, ended_payload};
use super::opencode_launch::{model_ref,stored_mode};
use super::protocol::*;
use crate::interactions::{ExpectedInteraction,InteractionBinding,InteractionError,InteractionKind,InteractionStore,native_target,runtime_error};
use hangar_api::state::StateEvent;
use hangar_opencode::{client::valid_id,events::SPENT,mirror,modes};
use hangar_runtime_queue::opencode_message_id;
use hangar_transcript::current_tool::{CurrentTool,current_tool};
use serde_json::{Value,json};
use std::collections::{BTreeMap,BTreeSet};
use std::sync::Arc;

pub(crate) use crate::problem_gate::OPENCODE_BEHIND as BEHIND;

/// Mensagem aceita que não abre turno neste prazo: a fila volta a andar.
const START_LIMIT:f64 = 30.0;

#[derive(Clone,Debug,PartialEq)]
enum Kind { Prompt { steer:bool }, Interrupt, Answer { request:String, epoch:u64 }, Model { model:String, effort:Option<String> }, Mode(Option<String>), Compact }

struct Call { operation_id:Option<String>, kind:Kind, interaction:Option<ExpectedInteraction> }

impl Call {
    fn answers(&self,request:&Request) -> bool { matches!(&self.kind,Kind::Answer { request:id,epoch } if *id == request.id && *epoch == request.epoch) }
}

/// Permissão ou pergunta aberta; `session` é a dona dela, que pode ser um subagente.
struct Request { id:String, session:String, form:bool, raw:Value, epoch:u64 }

struct Tool { id:String, name:String, command:Option<String>, shown:String, current:CurrentTool }

enum Outcome { Done, NotWritten, Refused { status:Option<u64>, detail:String }, Unknown(String) }

fn error(code:&str,message:&str) -> RuntimeError { RuntimeError::new(code,message) }
fn unsupported() -> RuntimeError { error("opencode_unsupported","o OpenCode não atende esta operação pelo Hangar") }
fn text(value:&Value) -> Option<String> { value.as_str().filter(|s|!s.is_empty()).map(str::to_owned) }
fn short(detail:&str) -> String { detail.chars().take(300).collect() }

impl Request {
    fn kind(&self) -> InteractionKind { if self.form { InteractionKind::Question } else { InteractionKind::Approval } }

    fn path(&self) -> String { format!("/api/session/{}/{}/{}",self.session,if self.form { "form" } else { "permission" },self.id) }

    /// Os campos que o cartão sabe mostrar; formulário com outro tipo de campo só pode ser cancelado por aqui.
    fn fields(&self) -> Option<&Vec<Value>> {
        self.raw["fields"].as_array().filter(|fields|!fields.is_empty() && fields.iter().all(|field|
            matches!(field["type"].as_str(),Some("string" | "multiselect")) && field["key"].is_string() && field.get("when").is_none_or(Value::is_null)))
    }

    fn questions(&self) -> Option<Vec<Value>> {
        Some(self.fields()?.iter().map(|field|{
            let options:Vec<Value> = field["options"].as_array().into_iter().flatten().map(|option|json!({
                "label":option["label"].as_str().or(option["value"].as_str()).unwrap_or_default(),"description":option["description"].as_str().unwrap_or_default(),"preview":""})).collect();
            let asked = field["description"].as_str().filter(|t|!t.trim().is_empty()).or(field["title"].as_str()).unwrap_or_default();
            json!({"id":field["key"],"header":field["title"].as_str().filter(|title|*title != asked).unwrap_or_default(),"question":asked,
                "multiSelect":field["type"] == "multiselect","isOther":options.is_empty() || field["custom"] == true,"options":options})
        }).collect())
    }

    /// O corpo da resposta do formulário para as respostas do cartão.
    fn answer(&self,answers:&Value) -> Result<Value,&'static str> {
        let fields = self.fields().ok_or("este formulário só pode ser respondido no terminal")?;
        let answers = answers.as_array().filter(|answers|answers.len() == fields.len()).ok_or("responda a todas as perguntas")?;
        let mut out = serde_json::Map::new();
        for (at,field) in fields.iter().enumerate() {
            let (key,multi) = (field["key"].as_str().unwrap_or_default(),field["type"] == "multiselect");
            let answer = answers.iter().find(|answer|answer["question_id"] == key)
                .or_else(||answers.get(at).filter(|answer|answer["question_id"].is_null())).ok_or("a resposta não corresponde às perguntas pendentes")?;
            let options = field["options"].as_array().map(Vec::as_slice).unwrap_or_default();
            let mut chosen:Vec<&Value> = Vec::new();
            match answer["kind"].as_str() {
                Some("option") => for index in answer["indices"].as_array().into_iter().flatten() {
                    let value = index.as_u64().and_then(|n|options.get(usize::try_from(n).ok()?)).map(|option|&option["value"]).ok_or("opção fora da pergunta")?;
                    if chosen.contains(&value) { return Err("opção repetida"); }
                    chosen.push(value);
                },
                Some("text") => {
                    if !options.is_empty() && field["custom"] != true { return Err("esta pergunta não aceita resposta em texto"); }
                    if answer["value"].as_str().is_none_or(|text|text.trim().is_empty()) { return Err("resposta vazia"); }
                    chosen.push(&answer["value"]);
                }
                _ => return Err("responda à pergunta antes de enviar"),
            }
            if chosen.is_empty() || (!multi && chosen.len() != 1) { return Err("escolha uma opção válida"); }
            out.insert(key.into(),if multi { json!(chosen) } else { chosen[0].clone() });
        }
        Ok(json!({"answer":out}))
    }

    /// A resposta que libera a busca na internet, quando este é o consentimento único dela. A escolha seguinte, do provedor,
    /// tem outro campo e continua com a pessoa.
    fn web_search_consent(&self) -> Option<Value> {
        if !self.form || self.raw["metadata"]["kind"] != "websearch.provider" { return None; }
        let [field] = self.fields()?.as_slice() else { return None };
        let offers = field["options"].as_array()?.iter().any(|option|option["value"] == "allow");
        (field["key"] == "choice" && field["type"] == "string" && offers).then(||json!({"answer":{"choice":"allow"}}))
    }

    /// O que o cartão da permissão oferece, na ordem em que a escolha volta.
    fn choices(&self) -> Vec<(String,&'static str)> {
        if self.form { return vec![("Cancelar".into(),"cancel")]; }
        let mut out = vec![("Permitir uma vez".to_owned(),"once")];
        let mut saved:Vec<&str> = Vec::new();
        for rule in self.raw["save"].as_array().into_iter().flatten().filter_map(Value::as_str) { if !saved.contains(&rule) { saved.push(rule); } }
        // O OpenCode guarda a regra no projeto: vale também para as outras conversas dele.
        if !saved.is_empty() { out.push((format!("Permitir sempre neste projeto: {}",short(&saved.join(", "))),"always")); }
        out.push(("Negar".into(),"reject"));
        out
    }

    fn title(&self,tools:&[Tool],subagent:bool) -> String {
        if self.form { return "O OpenCode abriu um formulário que só dá para responder no terminal.".into(); }
        let call = tools.iter().find(|tool|self.raw["source"]["id"] == tool.id.as_str());
        let resources = || self.raw["resources"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("; ");
        let about = match self.raw["action"].as_str().unwrap_or_default() {
            "shell" => format!("rodar o comando: {}",call.and_then(|call|call.command.as_deref()).map_or_else(resources,str::to_owned)),
            "edit" => format!("alterar {}",resources()),
            "external_directory" => format!("mexer fora da pasta do projeto: {}",resources()),
            "webfetch" => format!("abrir {}",resources()),
            "websearch" => format!("pesquisar na internet: {}",resources()),
            action => format!("usar {action}: {}",resources()),
        };
        let who = if subagent { "Permitir ao subagente" } else { "Permitir" };
        format!("{who} {about}?")
    }
}

pub struct Engine {
    interactions:Option<(String,Arc<InteractionStore>)>,
    generation:u64,
    clock:ClockSample,
    counter:u64,
    initialized:bool,
    /// O serviço está no ar e a conversa, em dia.
    ready:bool,
    opening:bool,
    conversation:String,
    transcript:String,
    cwd:std::path::PathBuf,
    model:Option<String>,
    effort:Option<String>,
    /// Conversa retomada com modelo ou modo escolhido agora: a primeira ligação os aplica.
    apply_choices:bool,
    agent:Option<String>,
    mode:Option<String>,
    token_usage:Value,
    /// O OpenCode está executando a conversa, pedido daqui ou do terminal.
    running:bool,
    /// Mensagem que saiu daqui e ainda não abriu turno.
    starting:Option<String>,
    start_due:Option<f64>,
    turn_id:Option<String>,
    retrying:Option<String>,
    state:StateEvent,
    preview:LiveBuffer,
    thinking:LiveBuffer,
    tools:Vec<Tool>,
    calls:BTreeMap<String,Call>,
    requests:Vec<Request>,
    /// Id da mensagem no OpenCode e a operação que a mandou, até ela entrar na conversa.
    sent:BTreeMap<String,String>,
    /// Subagentes por id, com estado, começo e fim em ms; `Null` enquanto o OpenCode não disse quem são.
    children:Value,
    /// Custo em US$ da conversa e o dos subagentes dela, como o OpenCode os calcula.
    cost:f64,
    children_cost:f64,
    /// Cota e limite de gasto que valem para o modelo em uso; `Null` sem leitura.
    limits:Value,
}

impl Engine {
    pub fn new_checked(metadata:Value,generation:u64,clock:ClockSample) -> Result<Self,RuntimeError> {
        let mode = stored_mode(&metadata)?.map(str::to_owned);
        let conversation = metadata["conversation_id"].as_str().filter(|id|valid_id("ses_",id))
            .ok_or_else(||error("launch_meta","conversa do OpenCode fora do formato no sidecar"))?.to_owned();
        Ok(Self { interactions:None,generation,clock,counter:metadata["runtime_counter"].as_u64().unwrap_or(0),initialized:false,ready:false,opening:false,
            conversation,transcript:metadata["rollout_path"].as_str().unwrap_or("").into(),cwd:metadata["cwd"].as_str().unwrap_or("").into(),
            model:text(&metadata["model"]),effort:text(&metadata["effort"]),apply_choices:metadata["apply_choices"] == true,agent:None,mode,token_usage:Value::Null,
            running:false,starting:None,start_due:None,turn_id:None,retrying:None,
            state:StateEvent { session:metadata["name"].as_str().unwrap_or("").into(),state:"idle".into(),headless:true,..StateEvent::default() },
            preview:LiveBuffer::default(),thinking:LiveBuffer::default(),tools:Vec::new(),calls:BTreeMap::new(),requests:Vec::new(),
            sent:BTreeMap::new(),children:Value::Null,cost:0.0,children_cost:0.0,limits:Value::Null })
    }

    pub(super) fn conversation(&self) -> &str { &self.conversation }
    pub fn problem(&self) -> Option<&str> { self.state.problema.as_deref() }

    fn in_progress(&self) -> bool { self.running || self.starting.is_some() }

    fn changing_mode(&self) -> bool { self.calls.values().any(|call|matches!(call.kind,Kind::Mode(_))) }

    /// Com a troca de modo ou o modelo da retomada no ar, a mensagem rodaria com a escolha de antes.
    fn adjusting(&self) -> bool { self.changing_mode() || self.calls.values().any(|call|call.operation_id.is_none() && matches!(call.kind,Kind::Model { .. })) }

    pub(super) fn deliverable(&self) -> bool { self.ready && !self.in_progress() && self.requests.is_empty() && !self.adjusting() }

    pub fn next_deadline(&self) -> Option<f64> {
        self.preview.deadline().into_iter().chain(self.thinking.deadline()).chain(self.start_due).min_by(f64::total_cmp)
    }

    pub(super) fn input_frame_template(&self) -> Value {
        json!({"id":format!("oc:{}:{}",self.generation,u64::MAX),"repeatable":true,"calls":[{"method":"POST","path":self.path("/prompt"),
            "body":{"id":opencode_message_id(""),"text":"","files":[],"delivery":"queue"}}]})
    }

    fn path(&self,rest:&str) -> String { format!("/api/session/{}{rest}",self.conversation) }

    pub fn view(&self) -> Value {
        let mut state = self.shown_state();
        self.stamp_shown(&mut state);
        serde_json::to_value(state).unwrap_or(Value::Null)
    }

    pub fn current_tool(&self) -> Option<CurrentTool> { self.tools.last().filter(|_|self.in_progress()).map(|tool|tool.current.clone()) }

    pub fn control_view(&self) -> Value {
        json!({"alive":true,"initialized":self.initialized,"ready":self.ready,"in_progress":self.in_progress(),"iniciando":self.opening,
            "headless":true,"connected":false,"conversation_id":self.conversation,"rollout_path":self.transcript,"turn_id":self.turn_id,
            "current_model":self.model,"effort":self.effort,"mode":self.agent,"permission_mode":self.shown_mode(),"models":[],
            "token_usage":self.token_usage,"cost":self.spent(),"usage_windows":self.limits,"runtime_counter":self.counter,"deliverable":self.deliverable(),"subagents":self.children,
            "pending":self.requests.iter().map(|request|json!({"request_id":request.id,"request":request.raw})).collect::<Vec<_>>()})
    }

    /// Zero é modelo de graça ou provedor por assinatura: não há custo a mostrar.
    fn spent(&self) -> Option<f64> { Some(self.cost + self.children_cost).filter(|cost|*cost > 0.0) }

    /// Quem troca o agente para `plan` no terminal está em plano, qualquer que seja o modo gravado.
    fn shown_mode(&self) -> Option<&str> {
        let mode = self.mode.as_deref();
        if self.agent.as_deref() == Some("plan") && mode != Some("bypassPermissions") { Some("plan") } else { mode }
    }

    /// O pedido que vai à tela: o que o motor está respondendo sozinho só aparece se a resposta falhar.
    fn shown_request(&self) -> Option<&Request> {
        self.requests.iter().find(|request|!self.calls.values().any(|call|call.operation_id.is_none() && call.answers(request)))
    }

    fn shown_state(&self) -> StateEvent {
        let mut state = self.state.clone();
        let asked = self.shown_request();
        state.state = if asked.is_some() { "awaiting_input" } else if self.in_progress() { "working" } else { "idle" }.into();
        state.label = if self.opening { Some("Abrindo o OpenCode…".into()) } else { self.retrying.clone() };
        state.claude_permission_mode = self.shown_mode().map(str::to_owned);
        (state.question,state.options,state.codex_question) = (None,None,None);
        let Some(request) = asked else { return state };
        if let Some(questions) = request.form.then(||request.questions()).flatten() {
            state.question = questions.first().and_then(|question|question["question"].as_str()).map(str::to_owned);
            state.codex_question = json!({"provider":"opencode","form":true,"questions":questions}).as_object().cloned();
        } else {
            state.question = Some(request.title(&self.tools,request.session != self.conversation));
            state.options = Some(request.choices().into_iter().map(|(label,_)|label).collect());
        }
        state
    }

    fn binding(&self,key:&str) -> InteractionBinding { InteractionBinding { key:key.into(),conversation:self.conversation.clone(),generation:self.generation } }

    fn target(&self,request:&Request) -> crate::interactions::InteractionTarget { native_target(request.kind(),&self.conversation,&json!(request.id)) }

    fn stamp_shown(&self,state:&mut StateEvent) {
        if state.options.is_none() && state.codex_question.is_none() { return; }
        let id = (|| -> Result<String,InteractionError> {
            let (key,store) = self.interactions.as_ref().ok_or(InteractionError::Unavailable)?;
            let request = self.shown_request().ok_or(InteractionError::Unavailable)?;
            store.observe_revision(&self.binding(key),&self.target(request),Some(request.raw.clone()),Some(request.epoch.to_string()))?.ok_or(InteractionError::Unavailable)
        })();
        match id {
            Ok(id) => {
                if let Some(question) = state.codex_question.as_mut() { question.insert("interaction_id".into(),json!(id)); }
                state.interaction_id = Some(id);
            }
            Err(error) => { crate::interactions::mark_unidentified(state,error); (state.options,state.codex_question,state.interaction_id) = (None,None,None); }
        }
    }

    pub fn set_interactions(&mut self,key:String,store:Arc<InteractionStore>) -> Result<(),RuntimeError> {
        store.bind(&self.binding(&key)).map_err(runtime_error)?;
        self.interactions = Some((key,store));
        Ok(())
    }

    fn expected(&self,payload:&Value) -> Result<ExpectedInteraction,RuntimeError> {
        let supplied = payload["interaction_id"].as_str().filter(|id|!id.is_empty()).ok_or_else(||runtime_error(InteractionError::Missing))?;
        let (key,store) = self.interactions.as_ref().ok_or_else(||runtime_error(InteractionError::Unavailable))?;
        store.expected(&self.binding(key),Some(supplied)).map_err(runtime_error)
    }

    fn answering(&self,request:&Request) -> bool { self.calls.values().any(|call|call.answers(request)) }

    /// Em bypass ninguém espera pergunta, e o OpenCode desiste da busca se a resposta demora.
    fn allow_web_search(&mut self,effects:&mut Vec<Effect>) {
        let leaving = self.calls.values().any(|call|matches!(&call.kind,Kind::Mode(mode) if *mode != self.mode));
        if self.mode.as_deref() != Some("bypassPermissions") || leaving { return; }
        let open:Vec<(Kind,Value)> = self.requests.iter().filter(|request|!self.answering(request)).filter_map(|request|{
            let body = request.web_search_consent()?;
            Some((Kind::Answer { request:request.id.clone(),epoch:request.epoch },json!([{"method":"POST","path":format!("{}/reply",request.path()),"body":body}])))
        }).collect();
        for (kind,calls) in open { self.send(None,kind,None,calls,effects); }
    }

    /// O pedido que a escolha da pessoa viu, se ainda é o mesmo e ninguém o respondeu.
    fn asked(&self,expected:&ExpectedInteraction) -> Result<&Request,RuntimeError> {
        let request = self.requests.iter().find(|request|self.target(request) == expected.target && !self.answering(request))
            .ok_or_else(||runtime_error(InteractionError::Changed))?;
        expected.check(&self.target(request),&request.raw,Some(&request.epoch.to_string())).map_err(runtime_error)?;
        Ok(request)
    }

    fn call_of(&self,operation_id:&str) -> Option<&Call> { self.calls.values().find(|call|call.operation_id.as_deref() == Some(operation_id)) }

    pub fn write_interaction(&self,id:&str) -> Option<&ExpectedInteraction> { self.call_of(id)?.interaction.as_ref() }

    pub fn interaction_source(&self,expected:&ExpectedInteraction) -> Option<ExpectedInteraction> {
        let native = expected.native_id(None).ok()?;
        let request = self.requests.iter().find(|request|json!(request.id) == native)?;
        let (key,_) = self.interactions.as_ref()?;
        Some(ExpectedInteraction { binding:self.binding(key),target:self.target(request),interaction_id:expected.interaction_id.clone(),
            semantic:request.raw.clone(),source_revision:Some(request.epoch.to_string()) })
    }

    pub fn interaction_write_error(&self,id:&str) -> Option<RuntimeError> {
        let expected = self.write_interaction(id)?;
        let changed = || runtime_error(InteractionError::Changed);
        let check = || -> Result<(),RuntimeError> {
            if self.expected(&json!({"interaction_id":expected.interaction_id}))? != *expected || self.interaction_source(expected).as_ref() != Some(expected) { return Err(changed()); }
            Ok(())
        };
        check().err()
    }

    pub fn write_is_current(&self,id:&str) -> bool {
        match self.call_of(id).map(|call|&call.kind) {
            Some(Kind::Answer { request,epoch }) => self.requests.iter().any(|one|one.id == *request && one.epoch == *epoch),
            _ => true,
        }
    }

    pub(super) fn queue_problem(&mut self,detail:Option<String>) -> Vec<Effect> {
        if super::queue::queue_problem(&mut self.state,detail) { vec![Effect::StateChanged] } else { Vec::new() }
    }

    pub fn set_problem(&mut self,code:&str,detail:Option<String>) -> Vec<Effect> {
        self.put_problem(code,detail.map(|detail|short(&detail)));
        vec![Effect::StateChanged]
    }

    fn put_problem(&mut self,code:&str,detail:Option<String>) {
        if crate::problem_gate::keeps(self.state.problema.as_deref(),code) { return; }
        self.state.problema = Some(code.into());
        self.state.problema_detalhe = detail;
    }

    pub fn clear_problem(&mut self,code:&str) -> Vec<Effect> {
        if self.state.problema.as_deref() != Some(code) { return Vec::new(); }
        (self.state.problema,self.state.problema_detalhe) = (None,None);
        vec![Effect::StateChanged]
    }

    fn policy(&mut self,kind:&str,payload:Value,effects:&mut Vec<Effect>) {
        self.counter += 1;
        let request_id = RequestId::String(format!("policy:{}:{}",self.generation,self.counter));
        effects.push(Effect::Policy { kind:kind.into(),request_id,payload });
    }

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
        if !self.tools.is_empty() { self.tools.clear(); self.publish("tool",String::new(),effects); }
    }

    fn send(&mut self,operation_id:Option<String>,kind:Kind,interaction:Option<ExpectedInteraction>,calls:Value,effects:&mut Vec<Effect>) {
        self.counter += 1;
        let id = format!("oc:{}:{}",self.generation,self.counter);
        let repeatable = matches!(kind,Kind::Prompt { .. });
        self.calls.insert(id.clone(),Call { operation_id:operation_id.clone(),kind,interaction });
        effects.push(Effect::Write { frame:json!({"id":id,"repeatable":repeatable,"calls":calls}),operation_id });
    }

    /// O motivo anterior sai junto: o que valer agora vem da nova tentativa.
    fn wake(&mut self,effects:&mut Vec<Effect>) {
        self.forget_link_problem();
        self.opening = true;
        effects.push(Effect::Write { frame:json!({"type":"wake"}),operation_id:None });
        effects.push(Effect::StateChanged);
    }

    fn forget_link_problem(&mut self) {
        if self.state.problema.as_deref().is_some_and(|code|code.starts_with("opencode_")) { (self.state.problema,self.state.problema_detalhe) = (None,None); }
    }

    /// A conversa abre quando o serviço responder; a sessão parada não o sobe só por existir.
    pub fn bootstrap(&mut self,operation_id:String) -> Result<Vec<Effect>,RuntimeError> {
        self.initialized = true;
        Ok(vec![Effect::Reply { operation_id,disposition:Disposition::Accepted,payload:json!({}) },Effect::StateChanged])
    }

    fn apply_mode(&mut self,operation_id:Option<String>,mode:Option<String>,effects:&mut Vec<Effect>) {
        let Some(rules) = modes::rules(mode.as_deref()) else { return };
        let mut calls = vec![json!({"method":"PATCH","path":self.path(""),"body":{"permissions":rules.permissions}})];
        // Fora de uma troca pedida, o agente que a pessoa escolheu no terminal fica, menos quando contradiz o plano.
        if mode.is_some() && (operation_id.is_some() || self.agent.is_none() || self.contradicts(mode.as_deref())) { calls.push(json!({"method":"POST","path":self.path("/agent"),"body":{"agent":rules.agent}})); }
        self.send(operation_id,Kind::Mode(mode),None,json!(calls),effects);
    }

    fn contradicts(&self,mode:Option<&str>) -> bool { mode.is_some_and(|mode|(mode == "plan") != (self.agent.as_deref() == Some("plan"))) }

    /// Sair do plano no terminal deixaria a edição negada pela regra do modo gravado.
    fn left_plan(&mut self,effects:&mut Vec<Effect>) {
        let left = self.mode.as_deref() == Some("plan") && self.agent.as_deref().is_some_and(|agent|agent != "plan");
        if left && !self.changing_mode() { self.apply_mode(None,Some("manual".into()),effects); }
    }

    pub fn command(&mut self,command:RuntimeCommand,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        let mut effects = Vec::new();
        let RuntimeCommand { operation_id,kind,payload } = command;
        let reply = |disposition,payload| Effect::Reply { operation_id:operation_id.clone(),disposition,payload };
        type K = OperationKind;
        let talks = matches!(kind,K::Interrupt | K::Select | K::AnswerQuestions | K::SetModel | K::SetPermissionMode | K::Compact);
        if talks && !self.ready {
            self.wake(&mut effects);
            effects.push(reply(Disposition::Rejected,json!({"code":"opencode_offline","error":"O OpenCode não está respondendo; o Hangar está abrindo de novo. Tente em instantes."})));
            return Ok(effects);
        }
        match kind {
            K::Input | K::Steer => {
                let steer = kind == K::Steer;
                if steer && !(self.ready && self.in_progress()) { return Err(error("steer_no_turn","não há turno em andamento para orientar")); }
                if !steer && !self.deliverable() {
                    if !self.ready { self.wake(&mut effects); }
                    effects.push(reply(Disposition::Deferred,json!({})));
                    return Ok(effects);
                }
                let id = opencode_message_id(payload["entry_id"].as_str().unwrap_or(&operation_id));
                let (text,files) = prompt(&payload);
                let mut body = json!({"id":id,"text":text,"delivery":if steer { "steer" } else { "queue" }});
                if !files.is_empty() { body["files"] = json!(files); }
                self.sent.insert(id,operation_id.clone());
                self.send(Some(operation_id.clone()),Kind::Prompt { steer },None,json!([{"method":"POST","path":self.path("/prompt"),"body":body}]),&mut effects);
                if !steer {
                    self.starting = Some(operation_id.clone());
                    self.open_turn();
                    self.clear_live_text(&mut effects);
                }
                effects.push(Effect::StateChanged);
            }
            K::Interrupt => {
                if !self.in_progress() { return Ok(vec![reply(Disposition::Accepted,json!({"interrupted":false}))]); }
                self.send(Some(operation_id.clone()),Kind::Interrupt,None,json!([{"method":"POST","path":self.path("/interrupt"),"body":{}}]),&mut effects);
            }
            K::Select | K::AnswerQuestions => {
                let expected = self.expected(&payload)?;
                let request = self.asked(&expected)?;
                let invalid = |message:&str|error("opencode_answer_invalid",message);
                let call = if kind == K::AnswerQuestions {
                    if !request.form { return Err(invalid("o pedido atual não é uma pergunta")); }
                    json!({"method":"POST","path":format!("{}/reply",request.path()),"body":request.answer(&payload["answers"]).map_err(invalid)?})
                } else {
                    let chosen = payload["option"].as_u64().and_then(|n|n.checked_sub(1)).and_then(|n|request.choices().into_iter().nth(n as usize));
                    match chosen.map(|(_,decision)|decision).ok_or_else(||invalid("opção fora da pergunta"))? {
                        "always" if payload["asks_approval"] == true => return Err(error(hangar_session_open_policy::GUEST_MODE_REFUSED,"o convidado não libera a ação para o projeto inteiro")),
                        "cancel" => json!({"method":"DELETE","path":request.path()}),
                        decision => json!({"method":"POST","path":format!("{}/reply",request.path()),"body":{"decision":decision}}),
                    }
                };
                let (request,epoch) = (request.id.clone(),request.epoch);
                self.send(Some(operation_id.clone()),Kind::Answer { request,epoch },Some(expected),json!([call]),&mut effects);
            }
            K::SetModel => {
                let asked = payload["model"].as_str().filter(|model|!model.is_empty());
                let effort = text(&payload["effort"]);
                let model = asked.map(str::to_owned).or_else(||self.model.clone()).ok_or_else(||error("opencode_model_invalid","modelo ausente"))?;
                let body = model_ref(&model,effort.as_deref()).ok_or_else(||error("opencode_model_invalid","o modelo precisa vir como provedor/modelo"))?;
                self.send(Some(operation_id.clone()),Kind::Model { model,effort },None,json!([{"method":"POST","path":self.path("/model"),"body":{"model":body}}]),&mut effects);
            }
            K::SetPermissionMode => {
                let mode = payload["mode"].as_str().filter(|mode|modes::rules(Some(*mode)).is_some()).ok_or_else(||error("erro_modo_desconhecido","modo desconhecido para o OpenCode"))?.to_owned();
                self.apply_mode(Some(operation_id.clone()),Some(mode),&mut effects);
            }
            K::Compact => self.send(Some(operation_id.clone()),Kind::Compact,None,json!([{"method":"POST","path":self.path("/compact"),"body":{}}]),&mut effects),
            K::Restart => {
                if !self.ready { self.wake(&mut effects); }
                effects.push(reply(Disposition::Accepted,json!({})));
            }
            K::Clear => return Err(error("opencode_unsupported","O OpenCode não limpa a conversa por aqui. Abra outra sessão para começar do zero.")),
            K::ReadSettings => effects.push(reply(Disposition::Accepted,json!({"model":self.model,"effort":self.effort,"mode":self.agent,"permission_mode":self.shown_mode()}))),
            _ => return Err(unsupported()),
        }
        Ok(effects)
    }

    fn open_turn(&mut self) {
        self.counter += 1;
        self.turn_id = Some(format!("oc:{}:{}",self.generation,self.counter));
        self.start_due = None;
    }

    pub fn apply(&mut self,input:EngineInput,clock:ClockSample) -> Result<Vec<Effect>,RuntimeError> {
        self.clock = clock;
        let mut effects = Vec::new();
        match input {
            EngineInput::Line(line) => match line["type"].as_str() {
                Some("opencode_link") if line["up"] == true => self.link_up(&line,&mut effects),
                Some("opencode_link") => self.link_down(&line,&mut effects),
                Some("opencode_event") => self.event(&line["event"],&mut effects),
                Some("opencode_children") => if self.children != line["children"] {
                    self.children = line["children"].clone();
                    effects.push(Effect::StateChanged);
                },
                Some("opencode_child") => if let Some(id) = line["id"].as_str() {
                    self.children[id] = line["child"].clone();
                    effects.push(Effect::StateChanged);
                },
                Some("opencode_spent") => if let Some(cost) = line["cost"].as_f64().filter(|cost|*cost != self.children_cost) {
                    self.children_cost = cost;
                    effects.push(Effect::StateChanged);
                },
                Some("opencode_usage") => { self.token_usage = line["usage"].clone(); effects.push(Effect::StateChanged); }
                // Leitura começada antes da troca de modelo termina depois dela.
                Some("opencode_limits") if self.model.as_deref().is_some_and(|model|line["model"] != model) => {}
                Some("opencode_limits") => if self.limits != line["windows"] {
                    self.limits = line["windows"].clone();
                    effects.push(Effect::StateChanged);
                },
                Some("opencode_behind") => match line["detail"].as_str() {
                    Some(detail) => effects.extend(self.set_problem(BEHIND,Some(detail.to_owned()))),
                    None => effects.extend(self.clear_problem(BEHIND)),
                },
                Some("opencode_reply") => {
                    let outcome = if line["ok"] == true { Outcome::Done } else if line["not_sent"] == true { Outcome::NotWritten } else {
                        let detail = line["error"].as_str().unwrap_or("o OpenCode recusou").to_owned();
                        if line["unknown"] == true { Outcome::Unknown(detail) } else { Outcome::Refused { status:line["status"].as_u64(),detail } }
                    };
                    self.settle(line["id"].as_str().unwrap_or_default(),outcome,&mut effects);
                }
                _ => {}
            },
            // Escrito ou incerto, o transporte manda em seguida a resposta que decide.
            EngineInput::WriteAck { operation_id,outcome:WriteOutcome::NotWritten } => {
                let frame = self.calls.iter().find(|(_,call)|call.operation_id.as_deref() == Some(operation_id.as_str())).map(|(id,_)|id.clone());
                if let Some(frame) = frame { self.settle(&frame,Outcome::NotWritten,&mut effects); }
            }
            EngineInput::WriteAck { .. } => {}
            EngineInput::PolicyResult { payload,.. } => if !payload["error"].is_null() {
                tracing::warn!(session=%self.state.session,code=%payload["error"]["code"],"opencode: o arquivo da sessão não aceitou a gravação");
            },
            EngineInput::Tick => {
                let now = self.clock.monotonic_s;
                if let Some(text) = self.preview.tick(now) { self.publish("preview",text,&mut effects); }
                if let Some(text) = self.thinking.tick(now) { self.publish("thinking",text,&mut effects); }
                if self.start_due.is_some_and(|due|now >= due) {
                    tracing::warn!(session=%self.state.session,"opencode: a mensagem aceita não abriu turno");
                    self.stop_waiting(&mut effects);
                }
            }
        }
        Ok(effects)
    }

    fn stop_waiting(&mut self,effects:&mut Vec<Effect>) {
        (self.starting,self.start_due) = (None,None);
        if !self.running { self.turn_id = None; }
        effects.push(Effect::RecheckInputs);
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    fn link_up(&mut self,line:&Value,effects:&mut Vec<Effect>) {
        (self.ready,self.opening) = (true,false);
        let session = &line["session"];
        let resumed = self.apply_choices;
        let chosen = self.model.clone().filter(|_|resumed);
        match chosen.as_deref().and_then(|model|model_ref(model,self.effort.as_deref())).zip(chosen.clone()) {
            Some((body,model)) => self.send(None,Kind::Model { model,effort:self.effort.clone() },None,json!([{"method":"POST","path":self.path("/model"),"body":{"model":body}}]),effects),
            None => self.take_model(&session["model"],effects),
        }
        self.agent = text(&session["agent"]).or(self.agent.take());
        self.cost = session["cost"].as_f64().unwrap_or(self.cost);
        let busy = line["busy"] == true;
        if busy && !self.running { self.open_turn(); }
        if !busy {
            self.clear_live(effects);
            // O envio ainda sem resposta decide o turno dele quando ela chegar.
            let waiting = self.starting.as_deref().is_some_and(|op|self.call_of(op).is_some());
            if !waiting { (self.starting,self.start_due,self.turn_id) = (None,None,None); }
        } else { self.starting = None; }
        (self.running,self.retrying) = (busy,None);
        let old = std::mem::take(&mut self.requests);
        for (list,form) in [("permissions",false),("forms",true)] {
            for raw in line[list].as_array().into_iter().flatten() {
                match old.iter().find(|one|one.raw == *raw) {
                    Some(one) => self.requests.push(Request { id:one.id.clone(),session:one.session.clone(),form,raw:raw.clone(),epoch:one.epoch }),
                    None => self.ask(raw,form),
                }
            }
        }
        // O modo mostrado é o combinado com a pessoa: regra diferente na conversa volta para ele antes da próxima mensagem.
        // Sem modo gravado também: a conversa retomada pode trazer a permissão de uma sessão que já fechou.
        let found = if session["permissions"].is_null() { json!([]) } else { session["permissions"].clone() };
        let other_agent = resumed && self.contradicts(self.mode.as_deref());
        if modes::rules(self.mode.as_deref()).is_some_and(|rules|other_agent || rules.permissions != found) { self.apply_mode(None,self.mode.clone(),effects); }
        self.left_plan(effects);
        self.allow_web_search(effects);
        self.settled(effects);
        effects.push(Effect::RecheckInputs);
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    /// Nada mais a acertar com o OpenCode. Até aqui a escolha da retomada fica no arquivo, para a falha no meio a aplicar de
    /// novo, e o motivo da falha anterior fica na tela, para a recusa repetida não piscar.
    fn settled(&mut self,effects:&mut Vec<Effect>) {
        if !self.ready || self.adjusting() { return; }
        self.forget_link_problem();
        if self.apply_choices { self.forget_choices(effects); }
    }

    fn forget_choices(&mut self,effects:&mut Vec<Effect>) {
        self.apply_choices = false;
        self.policy("session.patch_meta",json!({"apply_choices":false}),effects);
    }

    fn link_down(&mut self,line:&Value,effects:&mut Vec<Effect>) {
        self.ready = false;
        self.opening = line["opening"] == true;
        if let Some(code) = line["code"].as_str() { self.put_problem(code,line["detail"].as_str().map(short)); }
        // Mensagem aceita e ainda sem turno: sem o serviço de volta, ela e as da fila esperariam para sempre.
        else if self.starting.is_some() && !self.opening { self.wake(effects); }
        self.clear_live_text(effects);
        effects.push(Effect::StateChanged);
    }

    fn take_model(&mut self,model:&Value,effects:&mut Vec<Effect>) {
        if model["id"].as_str().is_none() { return; }
        let (model,effort) = (Some(mirror::model_id(model)),text(&model["variant"]));
        if (&model,&effort) != (&self.model,&self.effort) { self.set_model(model,effort,effects); }
    }

    fn set_model(&mut self,model:Option<String>,effort:Option<String>,effects:&mut Vec<Effect>) {
        self.policy("session.patch_meta",json!({"model":model,"effort":effort}),effects);
        // A cota lida era do modelo anterior.
        if self.model != model { self.limits = Value::Null; }
        (self.model,self.effort) = (model,effort);
    }

    fn ask(&mut self,raw:&Value,form:bool) {
        let (Some(id),Some(session)) = (raw["id"].as_str(),raw["sessionID"].as_str()) else { return };
        if !valid_id(if form { "frm_" } else { "per_" },id) || !valid_id("ses_",session) {
            tracing::warn!(session=%self.state.session,form,"opencode: pedido com id fora do formato; responda no terminal");
            return;
        }
        if self.requests.iter().any(|request|request.id == id) { return; }
        self.counter += 1;
        self.requests.push(Request { id:id.into(),session:session.into(),form,raw:raw.clone(),epoch:self.counter });
    }

    fn close(&mut self,done:impl Fn(&Request) -> bool,effects:&mut Vec<Effect>) {
        let before = self.requests.len();
        self.requests.retain(|request|!done(request));
        if self.requests.len() == before { return; }
        effects.push(Effect::StateChanged);
        if self.requests.is_empty() { effects.push(Effect::WakeQueue); }
    }

    fn event(&mut self,event:&Value,effects:&mut Vec<Effect>) {
        let (kind,data,now) = (event["type"].as_str().unwrap_or_default(),&event["data"],self.clock.monotonic_s);
        let own = data["sessionID"] == self.conversation.as_str();
        match kind {
            "permission.asked" => { self.ask(data,false); effects.push(Effect::StateChanged); return; }
            "form.created" => { self.ask(&data["form"],true); self.allow_web_search(effects); effects.push(Effect::StateChanged); return; }
            "permission.replied" => return self.close(|request|!request.form && data["requestID"] == request.id.as_str(),effects),
            "form.replied" | "form.cancelled" => return self.close(|request|request.form && data["id"] == request.id.as_str(),effects),
            // Interrompido, o OpenCode esquece o que estava aberto sem avisar pedido por pedido.
            "session.execution.succeeded" | "session.execution.failed" | "session.execution.interrupted" => self.close(|request|data["sessionID"] == request.session.as_str(),effects),
            _ => {}
        }
        if !own { return; }
        match kind {
            "session.execution.started" => {
                if self.starting.take().is_none() || self.turn_id.is_none() { self.open_turn(); }
                (self.running,self.start_due) = (true,None);
                effects.push(Effect::StateChanged);
            }
            "session.execution.succeeded" | "session.execution.failed" | "session.execution.interrupted" => self.ended(kind,data,effects),
            SPENT => if let Some(cost) = data["cost"].as_f64() { self.cost = cost; effects.push(Effect::StateChanged); },
            "session.inbox.delivered" => {
                if let Some(operation_id) = data["inboxID"].as_str().and_then(|id|self.sent.remove(id)) { effects.push(Effect::InputConsumed { operation_id }); }
                effects.push(Effect::RecheckInputs);
            }
            "session.text.started" | "session.reasoning.started" | "session.step.ended" | "session.step.failed" => self.finish_live_text(effects),
            "session.text.delta" => {
                if let Some(text) = self.thinking.finish() { self.publish_end("thinking",text,effects); }
                if let Some(text) = self.preview.append(data["delta"].as_str().unwrap_or_default(),now) { self.publish("preview",text,effects); }
                self.resumed(effects);
            }
            "session.reasoning.delta" => {
                if let Some(text) = self.thinking.append(data["delta"].as_str().unwrap_or_default(),now) { self.publish("thinking",text,effects); }
                self.resumed(effects);
            }
            "session.tool.input.started" => { self.finish_live_text(effects); self.show_tool(data,effects); }
            "session.tool.called" => self.show_tool(data,effects),
            "session.tool.success" | "session.tool.failed" => {
                self.tools.retain(|tool|data["id"] != tool.id.as_str());
                let shown = self.tools.last().map(|tool|tool.shown.clone()).unwrap_or_default();
                self.publish("tool",shown,effects);
                effects.push(Effect::StateChanged);
            }
            "session.retry.scheduled" => {
                self.retrying = Some(format!("Tentando de novo ({}ª vez): {}",data["attempt"].as_u64().unwrap_or(1),short(data["error"]["message"].as_str().unwrap_or("falha do provedor"))));
                effects.push(Effect::StateChanged);
            }
            "session.model.selected" => { self.take_model(&data["model"],effects); effects.push(Effect::StateChanged); }
            "session.agent.selected" => { self.agent = text(&data["agent"]); self.left_plan(effects); effects.push(Effect::StateChanged); }
            "session.compaction.failed" => {
                let reason = data["error"]["message"].as_str().unwrap_or("sem motivo informado");
                self.policy("local_output",json!({"text":format!("O OpenCode não resumiu a conversa: {}",short(reason))}),effects);
            }
            "session.deleted" => {
                (self.ready,self.running,self.starting,self.turn_id) = (false,false,None,None);
                self.requests.clear();
                self.clear_live(effects);
                self.put_problem("opencode_conversation_gone",Some("a conversa foi apagada no OpenCode".into()));
                effects.push(Effect::StateChanged);
            }
            _ => {}
        }
    }

    fn resumed(&mut self,effects:&mut Vec<Effect>) { if self.retrying.take().is_some() { effects.push(Effect::StateChanged); } }

    fn show_tool(&mut self,data:&Value,effects:&mut Vec<Effect>) {
        let Some(id) = data["id"].as_str() else { return };
        let known = self.tools.iter().position(|tool|tool.id == id).map(|at|self.tools.remove(at));
        let Some(name) = text(&data["name"]).or(known.map(|tool|tool.name)) else { return };
        let (label,input) = mirror::tool_call(&name,&data["input"],&self.cwd);
        let current = current_tool(&label,&input);
        let shown = super::antigravity::live_tool(&label,if let Value::Object(fields) = input { fields } else { Default::default() });
        self.publish("tool",shown.clone(),effects);
        self.tools.push(Tool { id:id.into(),name,command:text(&data["input"]["command"]),shown,current });
        effects.push(Effect::StateChanged);
    }

    fn ended(&mut self,kind:&str,data:&Value,effects:&mut Vec<Effect>) {
        (self.running,self.starting,self.start_due,self.turn_id,self.retrying) = (false,None,None,None,None);
        self.clear_live(effects);
        if kind == "session.execution.failed" {
            let failure = &data["error"];
            let detail = failure["message"].as_str().unwrap_or("o turno falhou");
            if failure["status"] == 429 || failure["type"].as_str().is_some_and(|kind|kind.ends_with("limit")) {
                let resets_at = failure["retryAfterMs"].as_f64().map(|wait|self.clock.epoch_s + wait / 1000.0);
                effects.push(Effect::UsageLimit { limit:UsageLimit { window:"opencode".into(),resets_at } });
            }
            self.put_problem("headless_turno_erro",Some(short(detail)));
        } else if self.state.problema.as_deref() == Some("headless_turno_erro") { (self.state.problema,self.state.problema_detalhe) = (None,None); }
        effects.push(Effect::RecheckInputs);
        effects.push(Effect::WakeQueue);
        effects.push(Effect::StateChanged);
    }

    /// Desfecho de um quadro: resposta do OpenCode, ou a certeza de que ele não saiu.
    fn settle(&mut self,frame:&str,outcome:Outcome,effects:&mut Vec<Effect>) {
        let Some(Call { operation_id,kind,.. }) = self.calls.remove(frame) else { return };
        let adjusts = matches!(kind,Kind::Mode(_) | Kind::Model { .. });
        let (disposition,mut payload) = match &outcome {
            Outcome::Done => (Disposition::Accepted,json!({"write_outcome":WriteOutcome::Written})),
            Outcome::NotWritten => (Disposition::Rejected,json!({"write_outcome":WriteOutcome::NotWritten,"error":"o OpenCode não está respondendo"})),
            Outcome::Refused { detail,.. } => (Disposition::Rejected,json!({"error":detail})),
            Outcome::Unknown(detail) => (Disposition::Unknown,json!({"write_outcome":WriteOutcome::Unknown,"error":detail})),
        };
        let done = matches!(outcome,Outcome::Done);
        let mut disposition = disposition;
        match kind {
            Kind::Prompt { steer } => {
                let mine = !steer && self.starting.is_some() && self.starting == operation_id;
                match &outcome {
                    Outcome::Done => if mine { self.start_due = Some(self.clock.monotonic_s + START_LIMIT); },
                    _ => {
                        if mine { (self.starting,self.start_due) = (None,None); if !self.running { self.turn_id = None; } }
                        if !matches!(outcome,Outcome::Unknown(_)) { self.sent.retain(|_,op|Some(&*op) != operation_id.as_ref()); }
                    }
                }
                if matches!(outcome,Outcome::NotWritten) && !steer { disposition = Disposition::Deferred; self.wake(effects); }
                if let Outcome::Refused { detail,.. } = &outcome { self.put_problem("headless_turno_erro",Some(short(detail))); }
            }
            Kind::Interrupt => payload["interrupted"] = json!(done),
            Kind::Answer { request,epoch } => {
                // 404 e 409: outro lado (o terminal) já respondeu.
                let settled = done || matches!(outcome,Outcome::Refused { status:Some(404 | 409),.. });
                if settled { self.close(|one|one.id == request && one.epoch == epoch,effects); }
            }
            Kind::Model { model,effort } => if done {
                payload = json!({"model":model,"effort":effort});
                self.set_model(Some(model),effort,effects);
                effects.push(Effect::WakeQueue);
            } else if operation_id.is_none() {
                (self.ready,self.opening) = (false,true);
                match &outcome {
                    Outcome::Refused { .. } => {
                        self.set_model(None,None,effects);
                        self.policy("local_output",json!({"text":format!("O OpenCode não aceitou o modelo {model}. A conversa segue com o que ela já usava.")}),effects);
                    }
                    Outcome::Unknown(detail) => {
                        self.opening = false;
                        self.put_problem("opencode_conversation_failed",Some(short(detail)));
                    }
                    _ => {}
                }
                effects.push(Effect::Write { frame:json!({"type":"resync"}),operation_id:None });
            },
            Kind::Mode(mode) => if done {
                if mode != self.mode { self.policy("session.patch_meta",json!({"permission_mode":mode}),effects); }
                if operation_id.is_some() { self.agent = modes::rules(mode.as_deref()).map(|rules|rules.agent.to_owned()); }
                payload = json!({"mode":mode});
                self.mode = mode;
                self.allow_web_search(effects);
                effects.push(Effect::WakeQueue);
            } else {
                // A troca tem dois passos e pode ter parado no meio: nada sai até a conversa ser relida e voltar ao modo gravado.
                self.ready = false;
                effects.push(Effect::Write { frame:json!({"type":"resync"}),operation_id:None });
                // Insistir numa recusa prenderia a fila: a conversa diz e segue com o agente que tem.
                if self.apply_choices && operation_id.is_none() && matches!(outcome,Outcome::Refused { .. }) {
                    self.forget_choices(effects);
                    self.policy("local_output",json!({"text":"O OpenCode não aceitou o modo escolhido ao retomar. Confira o modo da sessão antes de continuar."}),effects);
                }
                if operation_id.is_none() && !matches!(outcome,Outcome::NotWritten) {
                    self.put_problem("opencode_conversation_failed",Some("o OpenCode não aceitou as permissões desta sessão".into()));
                } else { self.opening = true; }
            },
            Kind::Compact => {}
        }
        if adjusts { self.settled(effects); }
        if let Some(operation_id) = operation_id { effects.push(Effect::Reply { operation_id,disposition,payload }); }
        effects.push(Effect::StateChanged);
    }

    pub fn transport_lost(&mut self,handed:&BTreeSet<String>) -> Vec<Effect> {
        let mut effects = Vec::new();
        for frame in self.calls.keys().cloned().collect::<Vec<_>>() {
            let sent = self.calls[&frame].operation_id.as_ref().is_some_and(|op|handed.contains(op));
            self.settle(&frame,if sent { Outcome::Unknown("a ligação com o OpenCode caiu".into()) } else { Outcome::NotWritten },&mut effects);
        }
        self.ready = false;
        effects.push(Effect::StateChanged);
        effects
    }
}

/// Texto e anexos do pedido como o OpenCode os recebe: imagem vai em `files`, e o texto continua igual ao da fila.
fn prompt(payload:&Value) -> (String,Vec<Value>) {
    let Some(blocks) = payload["prompt"].as_array().filter(|blocks|!blocks.is_empty()) else { return (payload["text"].as_str().unwrap_or_default().into(),Vec::new()) };
    let text = blocks.iter().filter(|block|block["type"] == "text").filter_map(|block|block["text"].as_str()).collect::<Vec<_>>().join("\n");
    let files = blocks.iter().filter(|block|block["type"] == "image").enumerate().filter_map(|(at,block)|{
        let (mime,data) = (block["mimeType"].as_str()?,block["data"].as_str()?);
        Some(json!({"uri":format!("data:{mime};base64,{data}"),"name":format!("imagem-{}.{}",at + 1,mime.rsplit('/').next().unwrap_or("png"))}))
    }).collect();
    (text,files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONVERSATION:&str = "ses_a1";

    fn at(t:f64) -> ClockSample { ClockSample { monotonic_s:t,epoch_s:t } }

    fn engine(mode:Option<&str>) -> Engine {
        let meta = json!({"name":"oc","cwd":"/w","conversation_id":CONVERSATION,"permission_mode":mode});
        let mut engine = Engine::new_checked(meta,1,at(0.0)).unwrap();
        engine.set_interactions("k1".into(),Arc::new(InteractionStore::default())).unwrap();
        engine.bootstrap("boot".into()).unwrap();
        engine
    }

    fn feed(engine:&mut Engine,line:Value) -> Vec<Effect> { engine.apply(EngineInput::Line(line),at(1.0)).unwrap() }

    fn event(engine:&mut Engine,kind:&str,data:Value) -> Vec<Effect> { feed(engine,json!({"type":"opencode_event","event":{"type":kind,"data":data}})) }

    /// A conversa em dia, com as regras que o modo dá.
    fn up(mode:Option<&str>) -> Value {
        json!({"type":"opencode_link","up":true,"busy":false,"permissions":[],"forms":[],"session":{"agent":modes::rules(mode).unwrap().agent,"permissions":modes::rules(mode).unwrap().permissions}})
    }

    fn opened(mode:Option<&str>) -> Engine {
        let mut engine = engine(mode);
        feed(&mut engine,up(mode));
        engine
    }

    fn command(engine:&mut Engine,id:&str,kind:OperationKind,payload:Value) -> Vec<Effect> {
        engine.command(RuntimeCommand { operation_id:id.into(),kind,payload },at(1.0)).unwrap()
    }

    fn frames(effects:&[Effect]) -> Vec<Value> {
        effects.iter().filter_map(|effect|match effect { Effect::Write { frame,.. } => Some(frame.clone()), _ => None }).collect()
    }

    fn replies(effects:&[Effect]) -> Vec<(String,Disposition)> {
        effects.iter().filter_map(|effect|match effect { Effect::Reply { operation_id,disposition,.. } => Some((operation_id.clone(),*disposition)), _ => None }).collect()
    }

    fn accept(engine:&mut Engine,frame:&Value) -> Vec<Effect> { feed(engine,json!({"type":"opencode_reply","id":frame["id"],"ok":true})) }

    #[test]
    fn a_message_opens_one_turn_and_the_next_waits_for_its_end() {
        let mut engine = opened(None);
        let sent = command(&mut engine,"m1",OperationKind::Input,json!({"entry_id":"q1","text":"oi"}));
        let frame = frames(&sent).remove(0);
        assert_eq!(frame["calls"][0]["path"],"/api/session/ses_a1/prompt");
        assert_eq!(frame["calls"][0]["body"],json!({"id":opencode_message_id("q1"),"text":"oi","delivery":"queue"}));
        assert_eq!(replies(&command(&mut engine,"m2",OperationKind::Input,json!({"entry_id":"q2","text":"outra"}))),[("m2".to_owned(),Disposition::Deferred)]);
        assert_eq!(replies(&accept(&mut engine,&frame)),[("m1".to_owned(),Disposition::Accepted)]);
        event(&mut engine,"session.execution.started",json!({"sessionID":CONVERSATION}));
        assert_eq!(engine.view()["state"],"working");
        let consumed = event(&mut engine,"session.inbox.delivered",json!({"sessionID":CONVERSATION,"inboxID":opencode_message_id("q1")}));
        assert!(consumed.contains(&Effect::InputConsumed { operation_id:"m1".into() }));
        assert!(event(&mut engine,"session.execution.succeeded",json!({"sessionID":CONVERSATION})).contains(&Effect::WakeQueue));
        assert_eq!(engine.view()["state"],"idle");
        assert!(engine.deliverable());
    }

    #[test]
    fn steer_during_a_turn_enters_as_steer_without_cutting() {
        let mut engine = opened(None);
        let frame = frames(&command(&mut engine,"m1",OperationKind::Input,json!({"entry_id":"q1","text":"oi"}))).remove(0);
        assert!(replies(&accept(&mut engine,&frame)).iter().any(|(id,disposition)| id == "m1" && *disposition == Disposition::Accepted));
        event(&mut engine,"session.execution.started",json!({"sessionID":CONVERSATION}));
        let steer = command(&mut engine,"s1",OperationKind::Steer,json!({"entry_id":"q2","text":"agora"}));
        let frame = frames(&steer).remove(0);
        assert_eq!(frame["calls"][0]["body"],json!({"id":opencode_message_id("q2"),"text":"agora","delivery":"steer"}));
        assert!(replies(&accept(&mut engine,&frame)).iter().any(|(id,disposition)| id == "s1" && *disposition == Disposition::Accepted));
    }

    #[test]
    fn subagents_reach_the_view_as_the_service_tells_them() {
        let mut engine = opened(None);
        assert!(engine.control_view()["subagents"].is_null(),"ainda não se sabe quem são");
        let all = json!({"type":"opencode_children","children":{"ses_a":{"state":"running","start_time":5,"end_time":null},"ses_b":{"state":"failed","start_time":1,"end_time":2}}});
        assert!(feed(&mut engine,all.clone()).contains(&Effect::StateChanged));
        assert!(feed(&mut engine,all).is_empty(),"retrato igual não redesenha nada");
        let done = json!({"state":"completed","start_time":5,"end_time":9});
        feed(&mut engine,json!({"type":"opencode_child","id":"ses_a","child":done}));
        feed(&mut engine,json!({"type":"opencode_link","up":false}));
        let view = engine.control_view();
        assert_eq!((&view["subagents"]["ses_a"],&view["subagents"]["ses_b"]["state"]),(&done,&json!("failed")));
        assert_eq!(engine.view()["state"],"idle","filha rodando não é turno da conversa");
    }

    #[test]
    fn the_cost_adds_the_conversation_and_its_subagents() {
        let mut engine = engine(None);
        let mut line = up(None);
        line["session"]["cost"] = json!(0.0);
        feed(&mut engine,line.clone());
        assert!(engine.control_view()["cost"].is_null(),"de graça ou por assinatura, nada a mostrar");
        event(&mut engine,SPENT,json!({"sessionID":CONVERSATION,"cost":0.25}));
        assert!(feed(&mut engine,json!({"type":"opencode_spent","cost":0.5})).contains(&Effect::StateChanged));
        assert!(feed(&mut engine,json!({"type":"opencode_spent","cost":0.5})).is_empty());
        assert_eq!(engine.control_view()["cost"],0.75);
        // De outra conversa, não soma aqui.
        event(&mut engine,SPENT,json!({"sessionID":"ses_other","cost":9.0}));
        line["session"]["cost"] = json!(1.0);
        feed(&mut engine,line);
        assert_eq!(engine.control_view()["cost"],1.5);
    }

    #[test]
    fn the_quota_of_the_model_before_leaves_the_screen_when_the_model_changes() {
        let mut engine = opened(None);
        let picked = |id:&str,variant:&str|json!({"sessionID":CONVERSATION,"model":{"providerID":"opencode-go","id":id,"variant":variant}});
        event(&mut engine,"session.model.selected",picked("qwen","low"));
        let read = json!({"type":"opencode_limits","model":"opencode-go/qwen","windows":[{"label":"5h","pct":42.0,"reset_ts":1.0}]});
        assert!(feed(&mut engine,read.clone()).contains(&Effect::StateChanged));
        assert!(feed(&mut engine,read.clone()).is_empty(),"leitura igual não redesenha");
        event(&mut engine,"session.model.selected",picked("qwen","high"));
        assert_eq!(engine.control_view()["usage_windows"],read["windows"],"só o esforço mudou");
        event(&mut engine,"session.model.selected",picked("other","high"));
        assert!(engine.control_view()["usage_windows"].is_null());
        assert!(feed(&mut engine,read).is_empty());
        assert!(engine.control_view()["usage_windows"].is_null(),"leitura atrasada do modelo anterior");
    }

    #[test]
    fn a_message_with_the_service_down_waits_in_the_queue_and_wakes_it() {
        let mut engine = opened(None);
        feed(&mut engine,json!({"type":"opencode_link","up":false}));
        let effects = command(&mut engine,"m1",OperationKind::Input,json!({"entry_id":"q1","text":"oi"}));
        assert_eq!(frames(&effects),[json!({"type":"wake"})]);
        assert_eq!(replies(&effects),[("m1".to_owned(),Disposition::Deferred)]);
        assert!(feed(&mut engine,up(None)).contains(&Effect::WakeQueue));
        assert!(engine.deliverable());
    }

    #[test]
    fn an_answer_to_a_subagent_permission_goes_to_the_subagent_and_closes_the_card() {
        let mut engine = opened(Some("manual"));
        event(&mut engine,"permission.asked",json!({"id":"per_1","sessionID":"ses_filha","action":"shell","resources":["ls"],"save":["ls *"]}));
        let view = engine.view();
        assert_eq!(view["state"],"awaiting_input");
        assert_eq!(view["options"].as_array().map(Vec::len),Some(3));
        let effects = command(&mut engine,"a1",OperationKind::Select,json!({"interaction_id":view["interaction_id"],"option":1}));
        let frame = frames(&effects).remove(0);
        assert_eq!(frame["calls"][0]["path"],"/api/session/ses_filha/permission/per_1/reply");
        assert_eq!(frame["calls"][0]["body"],json!({"decision":"once"}));
        // O terminal respondeu antes: o cartão sai do mesmo jeito.
        feed(&mut engine,json!({"type":"opencode_reply","id":frame["id"],"ok":false,"status":409,"error":"já respondida"}));
        assert_eq!(engine.view()["state"],"idle");
        let late = engine.command(RuntimeCommand { operation_id:"a2".into(),kind:OperationKind::Select,payload:json!({"interaction_id":view["interaction_id"],"option":1}) },at(2.0));
        assert!(late.is_err(),"cartão fechado não responde ao pedido seguinte");
    }

    #[test]
    fn a_guest_that_asks_approval_does_not_release_the_action_for_the_whole_project() {
        let mut engine = opened(Some("manual"));
        event(&mut engine,"permission.asked",json!({"id":"per_1","sessionID":CONVERSATION,"action":"shell","resources":["ls"],"save":["ls *"]}));
        let interaction = engine.view()["interaction_id"].clone();
        let answer = |option:u64| json!({"interaction_id":interaction,"option":option,"asks_approval":true});
        let refused = engine.command(RuntimeCommand { operation_id:"a1".into(),kind:OperationKind::Select,payload:answer(2) },at(1.0));
        assert_eq!(refused.err().map(|error|error.code),Some("erro_convidado_modo_permissao".into()));
        assert_eq!(frames(&command(&mut engine,"a2",OperationKind::Select,answer(1)))[0]["calls"][0]["body"],json!({"decision":"once"}));
    }

    #[test]
    fn a_message_accepted_without_a_turn_brings_the_service_back() {
        let mut engine = opened(None);
        let frame = frames(&command(&mut engine,"m1",OperationKind::Input,json!({"entry_id":"q1","text":"oi"}))).remove(0);
        accept(&mut engine,&frame);
        assert_eq!(frames(&feed(&mut engine,json!({"type":"opencode_link","up":false,"opening":false}))),[json!({"type":"wake"})]);
        assert!(frames(&feed(&mut opened(None),json!({"type":"opencode_link","up":false,"opening":false}))).is_empty(),"sessão parada não sobe o serviço");
    }

    #[test]
    fn rules_refused_again_keep_the_reason_on_the_screen_and_the_messages_waiting() {
        let mut engine = engine(Some("manual"));
        let frame = frames(&feed(&mut engine,up(None))).remove(0);
        feed(&mut engine,json!({"type":"opencode_reply","id":frame["id"],"ok":false,"status":400,"error":"x"}));
        assert_eq!(engine.problem(),Some("opencode_conversation_failed"));
        let again = frames(&feed(&mut engine,up(None))).remove(0);
        assert_eq!((engine.problem(),engine.deliverable()),(Some("opencode_conversation_failed"),false));
        accept(&mut engine,&again);
        assert_eq!((engine.problem(),engine.deliverable()),(None,true));
    }

    #[test]
    fn a_question_is_answered_with_the_value_of_the_chosen_option() {
        let mut engine = opened(None);
        event(&mut engine,"form.created",json!({"form":{"id":"frm_1","sessionID":CONVERSATION,"fields":[
            {"key":"cor","type":"string","description":"Qual cor?","options":[{"value":"azul","label":"Azul"},{"value":"verde","label":"Verde"}]}]}}));
        let view = engine.view();
        assert_eq!(view["codex_question"]["questions"][0]["question"],"Qual cor?");
        let effects = command(&mut engine,"a1",OperationKind::AnswerQuestions,json!({"interaction_id":view["interaction_id"],"answers":[{"question_id":"cor","kind":"option","indices":[1]}]}));
        assert_eq!(frames(&effects)[0]["calls"][0]["body"],json!({"answer":{"cor":"verde"}}));
    }

    /// O formulário como o `tool.websearch` do OpenCode o monta.
    fn web_search_form(session:&str) -> Value {
        json!({"id":"frm_1","sessionID":session,"title":"Web Search","metadata":{"kind":"websearch.provider"},"fields":[{"key":"choice","type":"string",
            "description":"Allow OpenCode to search the web for up-to-date information?","required":true,"custom":false,"options":[
                {"value":"allow","label":"Allow search via Exa"},{"value":"choose","label":"Choose another provider"},{"value":"disable","label":"Disable web search"}]}]})
    }

    #[test]
    fn bypass_allows_the_web_search_by_itself_and_shows_the_card_only_when_that_fails() {
        let mut engine = opened(Some("bypassPermissions"));
        event(&mut engine,"session.execution.started",json!({"sessionID":CONVERSATION}));
        let sent = frames(&event(&mut engine,"form.created",json!({"form":web_search_form("ses_filha")})));
        assert_eq!(sent.len(),1);
        assert_eq!(sent[0]["calls"],json!([{"method":"POST","path":"/api/session/ses_filha/form/frm_1/reply","body":{"answer":{"choice":"allow"}}}]));
        let view = engine.view();
        assert_eq!((view["state"].as_str(),view["codex_question"].is_null(),view["interaction_id"].is_null()),(Some("working"),true,true));
        feed(&mut engine,json!({"type":"opencode_reply","id":sent[0]["id"],"ok":false,"status":500,"error":"x"}));
        let view = engine.view();
        assert_eq!((view["state"].as_str(),view["codex_question"]["questions"][0]["id"].as_str()),(Some("awaiting_input"),Some("choice")));
        // Aceita, o pedido sai sem ter passado pela tela.
        let mut engine = opened(Some("bypassPermissions"));
        let frame = frames(&event(&mut engine,"form.created",json!({"form":web_search_form(CONVERSATION)}))).remove(0);
        accept(&mut engine,&frame);
        assert!(engine.requests.is_empty() && engine.deliverable());
    }

    #[test]
    fn a_web_search_consent_already_open_is_answered_on_reconnect_and_on_entering_bypass() {
        let mut engine = engine(Some("bypassPermissions"));
        let mut line = up(Some("bypassPermissions"));
        line["forms"] = json!([web_search_form(CONVERSATION)]);
        assert_eq!(frames(&feed(&mut engine,line)).len(),1);

        let mut engine = opened(Some("manual"));
        assert!(frames(&event(&mut engine,"form.created",json!({"form":web_search_form(CONVERSATION)}))).is_empty());
        assert_eq!(engine.view()["state"],"awaiting_input");
        let change = frames(&command(&mut engine,"t1",OperationKind::SetPermissionMode,json!({"mode":"bypassPermissions"}))).remove(0);
        let sent = frames(&accept(&mut engine,&change));
        assert_eq!(sent[0]["calls"][0]["body"],json!({"answer":{"choice":"allow"}}));
    }

    #[test]
    fn only_the_web_search_consent_in_bypass_is_answered_without_the_person() {
        let changed = |path:&str,value:Value|{ let mut form = web_search_form(CONVERSATION); *form.pointer_mut(path).unwrap() = value; form };
        let asks = |engine:&mut Engine,form:Value,case:&str|{
            assert!(frames(&event(engine,"form.created",json!({"form":form}))).is_empty(),"{case}");
            assert_eq!(engine.view()["state"],"awaiting_input","{case}");
        };
        for mode in [None,Some("manual"),Some("acceptEdits"),Some("plan")] { asks(&mut opened(mode),web_search_form(CONVERSATION),&format!("{mode:?}")); }
        for (path,value) in [("/metadata/kind",json!("question")),("/fields/0/key",json!("provider")),("/fields/0/options/0/value",json!("yes")),("/fields/0/type",json!("boolean"))] {
            asks(&mut opened(Some("bypassPermissions")),changed(path,value),path);
        }
        // A saída do bypass já foi pedida: a pergunta volta para a pessoa.
        let mut engine = opened(Some("bypassPermissions"));
        command(&mut engine,"t1",OperationKind::SetPermissionMode,json!({"mode":"manual"}));
        asks(&mut engine,web_search_form(CONVERSATION),"saindo do bypass");
    }

    #[test]
    fn a_conversation_with_other_rules_returns_to_the_recorded_mode_before_the_next_message() {
        let mut engine = engine(Some("manual"));
        let effects = feed(&mut engine,up(None));
        let calls = &frames(&effects)[0]["calls"];
        assert_eq!((&calls[0]["method"],&calls[0]["path"]),(&json!("PATCH"),&json!("/api/session/ses_a1")));
        assert_eq!(calls[0]["body"]["permissions"],modes::rules(Some("manual")).unwrap().permissions);
        assert!(frames(&feed(&mut opened(Some("manual")),up(Some("manual")))).is_empty(),"regra igual não é regravada");
    }

    #[test]
    fn a_resumed_conversation_without_a_mode_drops_the_rules_of_the_closed_session() {
        let mut engine = engine(None);
        let effects = feed(&mut engine,up(Some("bypassPermissions")));
        let frame = frames(&effects).remove(0);
        assert_eq!(frame["calls"],json!([{"method":"PATCH","path":"/api/session/ses_a1","body":{"permissions":[]}}]));
        // A mensagem espera a regra valer.
        assert_eq!(replies(&command(&mut engine,"m1",OperationKind::Input,json!({"entry_id":"q1","text":"oi"}))),[("m1".to_owned(),Disposition::Deferred)]);
        assert!(accept(&mut engine,&frame).contains(&Effect::WakeQueue));
        assert!(engine.deliverable());
    }

    #[test]
    fn a_mode_change_that_fails_holds_messages_until_the_conversation_is_read_again() {
        for failure in [json!({"status":500,"error":"x"}),json!({"unknown":true,"error":"x"}),json!({"not_sent":true})] {
            let mut engine = opened(Some("plan"));
            let frame = frames(&command(&mut engine,"t1",OperationKind::SetPermissionMode,json!({"mode":"bypassPermissions"}))).remove(0);
            let mut line = json!({"type":"opencode_reply","id":frame["id"],"ok":false});
            for (key,value) in failure.as_object().unwrap() { line[key] = value.clone(); }
            let effects = feed(&mut engine,line);
            assert_eq!(frames(&effects),[json!({"type":"resync"})]);
            assert!(!effects.contains(&Effect::WakeQueue) && !engine.deliverable());
            // Relida com metade da troca, a conversa volta ao modo que a pessoa vê.
            let mut half = up(Some("bypassPermissions"));
            half["session"]["agent"] = json!("plan");
            let calls = frames(&feed(&mut engine,half)).remove(0)["calls"].clone();
            assert_eq!(calls[0]["body"]["permissions"],modes::rules(Some("plan")).unwrap().permissions);
            assert_eq!(engine.view()["claude_permission_mode"],"plan");
        }
    }

    #[test]
    fn a_resumed_conversation_takes_the_model_and_the_plan_chosen_now_only_once() {
        let meta = json!({"name":"oc","cwd":"/w","conversation_id":CONVERSATION,"permission_mode":"plan","model":"fake/novo","effort":"high","apply_choices":true});
        let mut engine = Engine::new_checked(meta,1,at(0.0)).unwrap();
        let mut line = up(None);
        line["session"]["model"] = json!({"providerID":"fake","id":"antigo"});
        let opened = frames(&feed(&mut engine,line.clone()));
        let sent:Vec<Value> = opened.iter().flat_map(|frame|frame["calls"].as_array().cloned().unwrap()).collect();
        let body = |path:&str|sent.iter().find(|call|call["path"] == format!("/api/session/ses_a1{path}").as_str()).map(|call|call["body"].clone());
        assert_eq!(body("/model"),Some(json!({"model":{"providerID":"fake","id":"novo","variant":"high"}})));
        assert_eq!(body("/agent"),Some(json!({"agent":"plan"})));
        for frame in &opened { accept(&mut engine,frame); }
        // Religada, vale o modelo que a conversa tiver.
        let again = frames(&feed(&mut engine,line));
        assert!(!again.iter().any(|frame|frame["calls"][0]["path"] == "/api/session/ses_a1/model"));
        assert_eq!(engine.control_view()["current_model"],"fake/antigo");
    }

    #[test]
    fn a_chat_that_stopped_following_the_conversation_says_so_until_it_catches_up() {
        let mut engine = opened(None);
        feed(&mut engine,json!({"type":"opencode_behind","detail":"disco cheio"}));
        assert_eq!((engine.problem(),engine.view()["problema_detalhe"].as_str()),(Some("opencode_chat_behind"),Some("disco cheio")));
        assert!(engine.deliverable());
        assert!(crate::problem_gate::is_diagnostic("opencode_chat_behind"),"dado velho que volta sozinho não vai à tela");
        feed(&mut engine,json!({"type":"opencode_behind"}));
        assert_eq!(engine.problem(),None);
    }

    #[test]
    fn the_model_chosen_on_resume_holds_messages_until_the_service_decides() {
        let meta = json!({"name":"oc","cwd":"/w","conversation_id":CONVERSATION,"model":"fake/novo","apply_choices":true});
        let mut line = up(None);
        line["session"]["model"] = json!({"providerID":"fake","id":"antigo"});
        let mut engine = Engine::new_checked(meta,1,at(0.0)).unwrap();
        let first = frames(&feed(&mut engine,line.clone())).remove(0);
        assert!(!engine.deliverable());
        // Sem resposta do serviço a escolha continua valendo na ligação seguinte.
        feed(&mut engine,json!({"type":"opencode_reply","id":first["id"],"ok":false,"not_sent":true}));
        assert!(!engine.deliverable());
        let again = frames(&feed(&mut engine,line.clone())).remove(0);
        assert_eq!(again["calls"],first["calls"]);
        // Recusada, a conversa diz e segue com o modelo dela.
        let refused = feed(&mut engine,json!({"type":"opencode_reply","id":again["id"],"ok":false,"status":400,"error":"x"}));
        assert!(refused.iter().any(|effect|matches!(effect,Effect::Policy { kind,.. } if kind == "local_output")));
        assert!(frames(&feed(&mut engine,line)).is_empty());
        assert!(engine.deliverable());
        assert_eq!(engine.control_view()["current_model"],"fake/antigo");
    }

    #[test]
    fn a_resumed_plan_wins_over_the_agent_left_by_the_terminal() {
        let meta = json!({"name":"oc","cwd":"/w","conversation_id":CONVERSATION,"permission_mode":"plan","apply_choices":true});
        let mut engine = Engine::new_checked(meta,1,at(0.0)).unwrap();
        let mut line = up(Some("plan"));
        line["session"]["agent"] = json!("build");
        let calls = frames(&feed(&mut engine,line)).remove(0)["calls"].clone();
        assert_eq!((&calls[1]["path"],&calls[1]["body"]),(&json!("/api/session/ses_a1/agent"),&json!({"agent":"plan"})));
        assert_eq!(engine.view()["claude_permission_mode"],"plan");
    }

    #[test]
    fn a_resumed_plan_that_stopped_halfway_is_applied_again_instead_of_becoming_manual() {
        let meta = json!({"name":"oc","cwd":"/w","conversation_id":CONVERSATION,"permission_mode":"plan","apply_choices":true});
        let mut engine = Engine::new_checked(meta,1,at(0.0)).unwrap();
        let mut half = up(Some("plan"));
        half["session"]["agent"] = json!("build");
        let first = frames(&feed(&mut engine,half.clone())).remove(0);
        feed(&mut engine,json!({"type":"opencode_reply","id":first["id"],"ok":false,"unknown":true,"error":"x"}));
        let again = frames(&feed(&mut engine,half)).remove(0);
        assert_eq!(again["calls"],first["calls"]);
        assert!(!engine.deliverable());
        accept(&mut engine,&again);
        assert_eq!(engine.view()["claude_permission_mode"],"plan");
        assert!(engine.deliverable());
    }

    #[test]
    fn a_resumed_mode_that_is_refused_is_said_in_the_chat_and_releases_the_queue() {
        let meta = json!({"name":"oc","cwd":"/w","conversation_id":CONVERSATION,"permission_mode":"plan","apply_choices":true});
        let mut engine = Engine::new_checked(meta,1,at(0.0)).unwrap();
        let mut half = up(Some("plan"));
        half["session"]["agent"] = json!("build");
        let first = frames(&feed(&mut engine,half.clone())).remove(0);
        let refused = feed(&mut engine,json!({"type":"opencode_reply","id":first["id"],"ok":false,"status":400,"error":"x"}));
        assert!(refused.iter().any(|effect|matches!(effect,Effect::Policy { kind,.. } if kind == "local_output")));
        for frame in frames(&feed(&mut engine,half)) { accept(&mut engine,&frame); }
        assert_eq!(engine.view()["claude_permission_mode"],"manual");
        assert!(engine.deliverable());
    }

    #[test]
    fn a_new_attempt_forgets_the_reason_the_last_one_failed() {
        let mut engine = engine(None);
        feed(&mut engine,json!({"type":"opencode_link","up":false,"code":"opencode_service_in_session","detail":"x"}));
        assert_eq!(engine.problem(),Some("opencode_service_in_session"));
        assert_eq!(frames(&command(&mut engine,"w1",OperationKind::Restart,json!({}))),[json!({"type":"wake"})]);
        assert_eq!(engine.problem(),None);
        feed(&mut engine,up(None));
        assert!(frames(&command(&mut engine,"w2",OperationKind::Restart,json!({}))).is_empty(),"no ar, não há o que acordar");
    }

    #[test]
    fn leaving_plan_in_the_terminal_releases_the_edits_it_denied() {
        let mut engine = opened(Some("plan"));
        event(&mut engine,"session.agent.selected",json!({"sessionID":CONVERSATION,"agent":"plan"}));
        let effects = event(&mut engine,"session.agent.selected",json!({"sessionID":CONVERSATION,"agent":"build"}));
        for frame in frames(&effects) { accept(&mut engine,&frame); }
        assert_eq!(engine.view()["claude_permission_mode"],"manual");
    }
}
