
use hangar_claude_engine::{ClaudeEngine, protocol::*};
use hangar_claude_engine::model::{ModsCall,SurfaceEffect};
use serde_json::{Value, json};

#[test]
fn model_effort_intent_is_not_an_extra_cli_model_field() {
    let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true}),1,
        ClockSample { monotonic_s:0.0,epoch_s:1_800_000_000.0 });
    let effects = engine.command(RuntimeCommand { operation_id:"model".into(),kind:OperationKind::SetModel,
        payload:json!({"model":"test-model","effort":"high"}) },ClockSample { monotonic_s:1.0,epoch_s:1_800_000_001.0 }).unwrap();
    let request = effects.iter().find_map(|effect|match effect { Effect::Write { frame,.. }=>Some(&frame["request"]),_=>None }).unwrap();
    assert_eq!(request,&json!({"subtype":"set_model","model":"test-model"}));
}

#[test]
fn hydrated_reader_requests_usage_and_reload_stamp_without_viewers() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let snapshot = CanoSnapshot::parse(cano_snapshot_json()).unwrap();
    let effects = engine.hydrate(snapshot).unwrap();
    for service in ["last_usage","reload_stamp"] {
        assert!(effects.iter().any(|effect|matches!(effect,Effect::Policy { kind,.. } if kind == service)));
    }
}

fn clock(seconds:f64) -> ClockSample { ClockSample { monotonic_s:seconds,epoch_s:1_800_000_000.0 + seconds } }
fn engine(metadata:Value) -> ClaudeEngine { ClaudeEngine::new(metadata,1,clock(10.0)) }
fn line(engine:&mut ClaudeEngine,value:Value,seconds:f64) -> Vec<Effect> { engine.apply(EngineInput::Line(value),clock(seconds)).unwrap() }
fn command(kind:OperationKind,payload:Value) -> RuntimeCommand { RuntimeCommand { operation_id:"op-1".into(),kind,payload } }
fn writes(effects:&[Effect]) -> Vec<Value> { effects.iter().filter_map(|e|match e { Effect::Write { frame,.. } => Some(frame.clone()),_=>None }).collect() }

fn consumed(effects:&[Effect]) -> Vec<String> {
    effects.iter().filter_map(|e|match e { Effect::Reply { operation_id,payload,.. } if payload["consumed"] == true => Some(operation_id.clone()),_=>None }).collect()
}

#[test]
fn button_steer_cuts_the_turn_and_the_cut_is_not_a_stop() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let steer = |engine:&mut ClaudeEngine,id:&str,payload:Value,at:f64| writes(&engine.command(RuntimeCommand { operation_id:id.into(),
        kind:OperationKind::Steer,payload },clock(at)).unwrap());
    let input = writes(&engine.command(command(OperationKind::Input,json!({"text":"primeiro"})),clock(11.0)).unwrap());
    assert!(input[0].get("priority").is_none());
    assert!(steer(&mut engine,"recado",json!({"text":"[de: outra] oi"}),12.0)[0].get("priority").is_none(),"recado não corta o turno");
    let button = steer(&mut engine,"botao",json!({"text":"muda de rumo","now":true}),13.0);
    assert_eq!(button[0]["priority"],"now");
    assert!(steer(&mut engine,"botao-2",json!({"text":"e mais","now":true}),13.5)[0].get("priority").is_none(),"o mesmo corte não corta duas vezes");

    let cut = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"aborted_tools"}),14.0);
    assert_eq!(consumed(&cut),vec!["op-1".to_owned()]);
    assert!(!cut.iter().any(|e|matches!(e,Effect::WakeQueue)),"a fila espera o turno orientado");
    assert_eq!(engine.view()["in_progress"],true,"o corte não aparece como parada");
    line(&mut engine,json!({"type":"command_lifecycle","command_uuid":button[0]["uuid"],"state":"started"}),14.1);

    let done = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),20.0);
    assert_eq!(consumed(&done),vec!["botao".to_owned()]);
    assert!(done.iter().any(|e|matches!(e,Effect::WakeQueue)));
    assert_eq!(engine.view()["in_progress"],false);
}

/// "Na conversa": sem `priority`, a CLI a guarda até a pausa entre ferramentas. "Enviar agora" corta o turno pelo
/// `interrupt` e não escreve o texto de novo; a mensagem guardada vira o turno seguinte, como a do Orientar.
#[test]
fn conversation_waits_for_the_pause_and_send_now_cuts_without_rewriting() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"primeiro"})),clock(11.0)).unwrap();
    let gentle = writes(&engine.command(RuntimeCommand { operation_id:"conversa".into(),kind:OperationKind::Steer,
        payload:json!({"text":"olha isso","entry_id":"c1"}) },clock(12.0)).unwrap());
    assert_eq!(gentle.len(),1);
    assert!(gentle[0].get("priority").is_none(),"na conversa não corta: {}",gentle[0]);

    let tool = line(&mut engine,json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}),12.5);
    assert!(tool.iter().any(|e|matches!(e,Effect::RecheckInputs)),"a pausa relê o recibo da guardada");

    let now = writes(&engine.command(RuntimeCommand { operation_id:"agora".into(),kind:OperationKind::SteerWritten,
        payload:json!({"entry_id":"c1"}) },clock(13.0)).unwrap());
    assert_eq!(now.len(),1,"{now:?}");
    assert_eq!(now[0]["request"]["subtype"],"interrupt");
    assert!(now.iter().all(|frame|frame["type"] != "user"),"o texto não é reescrito");

    let cut = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"aborted_tools"}),14.0);
    assert!(!cut.iter().any(|e|matches!(e,Effect::WakeQueue)),"o corte não é parada");
    assert_eq!(engine.view()["in_progress"],true);
    line(&mut engine,json!({"type":"command_lifecycle","command_uuid":gentle[0]["uuid"],"state":"started"}),14.1);
    let done = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),20.0);
    assert_eq!(consumed(&done),vec!["conversa".to_owned()]);
    assert!(done.iter().any(|e|matches!(e,Effect::WakeQueue)));
}

#[test]
fn send_now_without_a_held_message_is_refused_with_a_code() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let refused = |engine:&mut ClaudeEngine| engine.command(RuntimeCommand { operation_id:"agora".into(),kind:OperationKind::SteerWritten,
        payload:json!({"entry_id":"c1"}) },clock(13.0)).unwrap();
    let code = |effects:Vec<Effect>| effects.into_iter().find_map(|e|match e { Effect::Reply { disposition:Disposition::Rejected,payload,.. } => payload["code"].as_str().map(str::to_owned),_=>None });
    assert_eq!(code(refused(&mut engine)).as_deref(),Some("steer_not_pending"));
    // Guardada que já começou também não tem o que adiantar.
    engine.command(command(OperationKind::Input,json!({"text":"primeiro"})),clock(11.0)).unwrap();
    let gentle = writes(&engine.command(RuntimeCommand { operation_id:"conversa".into(),kind:OperationKind::Steer,
        payload:json!({"text":"olha isso","entry_id":"c1"}) },clock(12.0)).unwrap());
    line(&mut engine,json!({"type":"command_lifecycle","command_uuid":gentle[0]["uuid"],"state":"started"}),12.5);
    assert_eq!(code(refused(&mut engine)).as_deref(),Some("steer_not_pending"));
    assert!(!line(&mut engine,json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}),12.6)
        .iter().any(|e|matches!(e,Effect::RecheckInputs)),"sem guardada, nada a reler");
}

/// "Na conversa" com a sessão parada abre o turno como mensagem comum: o eco a confirma. Só a guardada no meio
/// do turno espera o recibo do transcript.
#[test]
fn echo_confirms_the_conversation_message_that_opened_the_turn_but_not_a_held_one() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let opened = writes(&engine.command(command(OperationKind::Input,json!({"text":"abre","entry_id":"c0"})),clock(11.0)).unwrap()).remove(0);
    let echo = |engine:&mut ClaudeEngine,frame:&Value,at:f64| line(engine,json!({"type":"user","isReplay":true,"uuid":frame["uuid"],
        "message":{"role":"user","content":[{"type":"text","text":"x"}]}}),at);
    let echoed = |effects:&[Effect]| effects.iter().filter_map(|e|match e { Effect::InputEchoed { operation_id } => Some(operation_id.clone()),_=>None }).collect::<Vec<_>>();
    assert_eq!(echoed(&echo(&mut engine,&opened,11.5)),vec!["op-1".to_owned()]);

    let held = writes(&engine.command(RuntimeCommand { operation_id:"guardada".into(),kind:OperationKind::Steer,
        payload:json!({"text":"olha isso","entry_id":"c1"}) },clock(12.0)).unwrap()).remove(0);
    let effects = echo(&mut engine,&held,12.5);
    assert!(echoed(&effects).is_empty(),"{effects:?}");
    assert!(effects.iter().any(|e|matches!(e,Effect::RecheckInputs)));
}

/// O `interrupt` do "Enviar agora" que não foi escrito deixa a mensagem guardada: o botão vale de novo.
#[test]
fn send_now_not_written_keeps_the_held_message() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"primeiro"})),clock(11.0)).unwrap();
    engine.command(RuntimeCommand { operation_id:"conversa".into(),kind:OperationKind::Steer,
        payload:json!({"text":"olha isso","entry_id":"c1"}) },clock(12.0)).unwrap();
    let now = |engine:&mut ClaudeEngine,id:&str| writes(&engine.command(RuntimeCommand { operation_id:id.into(),kind:OperationKind::SteerWritten,
        payload:json!({"entry_id":"c1"}) },clock(13.0)).unwrap());
    assert_eq!(now(&mut engine,"agora")[0]["request"]["subtype"],"interrupt");
    engine.apply(EngineInput::WriteAck { operation_id:"agora".into(),outcome:WriteOutcome::NotWritten },clock(13.1)).unwrap();
    let again = now(&mut engine,"agora-2");
    assert_eq!(again.len(),1,"a guardada continua adiantável: {again:?}");
    assert_eq!(again[0]["request"]["subtype"],"interrupt");
}

/// Com duas guardadas, a CLI as roda em ordem: a primeira começa depois do corte pedido pela segunda. O corte
/// acaba ali, e o `result` dela fecha o turno e acorda a fila.
#[test]
fn an_earlier_held_message_starting_after_the_cut_releases_it() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"primeiro"})),clock(11.0)).unwrap();
    let held = |engine:&mut ClaudeEngine,id:&str,entry:&str| writes(&engine.command(RuntimeCommand { operation_id:id.into(),
        kind:OperationKind::Steer,payload:json!({"text":id,"entry_id":entry}) },clock(12.0)).unwrap()).remove(0);
    let a = held(&mut engine,"conversa-a","a");
    let _b = held(&mut engine,"conversa-b","b");
    engine.command(RuntimeCommand { operation_id:"agora".into(),kind:OperationKind::SteerWritten,payload:json!({"entry_id":"b"}) },clock(13.0)).unwrap();
    engine.apply(EngineInput::WriteAck { operation_id:"agora".into(),outcome:WriteOutcome::Written },clock(13.1)).unwrap();

    let cut = line(&mut engine,json!({"type":"result","subtype":"error_during_execution","terminal_reason":"aborted_tools"}),14.0);
    assert!(!cut.iter().any(|e|matches!(e,Effect::WakeQueue)),"o corte não é parada");
    line(&mut engine,json!({"type":"command_lifecycle","command_uuid":a["uuid"],"state":"started"}),14.1);
    let done = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),20.0);
    assert_eq!(consumed(&done),vec!["conversa-a".to_owned()]);
    assert!(done.iter().any(|e|matches!(e,Effect::WakeQueue)),"o turno da primeira acaba de verdade: {done:?}");
    assert_eq!(engine.view()["in_progress"],false);
}

#[test]
fn cut_steer_the_cli_cancels_frees_the_turn() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"primeiro"})),clock(11.0)).unwrap();
    let button = writes(&engine.command(RuntimeCommand { operation_id:"botao".into(),kind:OperationKind::Steer,
        payload:json!({"text":"muda de rumo","now":true}) },clock(12.0)).unwrap());
    line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"aborted_tools"}),13.0);
    let cancelled = line(&mut engine,json!({"type":"command_lifecycle","command_uuid":button[0]["uuid"],"state":"cancelled"}),13.1);
    assert!(cancelled.iter().any(|e|matches!(e,Effect::WakeQueue)));
    assert_eq!(engine.view()["in_progress"],false,"orientação que não vai rodar não prende o turno");
}

#[test]
fn init_timeout_not_deliverable() {
    let mut engine = engine(json!({"name":"session"}));
    let effects = engine.start_initialize("init".into()).unwrap();
    let request_id = writes(&effects)[0]["request_id"].clone();
    let timeout = engine.apply(EngineInput::Tick,clock(190.0)).unwrap();
    assert!(timeout.iter().any(|e|matches!(e,Effect::Reply { disposition:Disposition::Unknown,.. })));
    assert_eq!(engine.view()["iniciando"],true);
    assert_eq!(engine.view()["deliverable"],false);
    line(&mut engine,json!({"type":"control_response","response":{
        "request_id":request_id,"subtype":"success","response":{"commands":[]}}}),191.0);
    assert_eq!(engine.view()["iniciando"],false);
    assert_eq!(engine.view()["deliverable"],true);
}

#[test]
fn pending_plan_rules() {
    let mut engine = engine(json!({"name":"session","permission_mode":"plan","previous_non_plan":"bypassPermissions","initialized":true}));
    let read = line(&mut engine,json!({"type":"control_request","request_id":1,
        "request":{"subtype":"can_use_tool","tool_name":"Read","input":{}}}),10.0);
    assert_eq!(writes(&read)[0]["response"]["response"]["behavior"],"allow");
    for (index,tool) in ["ExitPlanMode","Edit","Write","MultiEdit","NotebookEdit"].into_iter().enumerate() {
        let effects = line(&mut engine,json!({"type":"control_request","request_id":index+2,
            "request":{"subtype":"can_use_tool","tool_name":tool,"input":{}}}),10.0);
        assert!(writes(&effects).is_empty());
    }
    assert_eq!(engine.view()["pending"].as_array().unwrap().len(),5);
}

fn ask(id:u64,tool:&str,input:Value) -> Value {
    json!({"type":"control_request","request_id":id,"request":{"subtype":"can_use_tool","tool_name":tool,"input":input}})
}

#[test]
fn bypass_releases_what_the_cli_still_asks_and_says_so() {
    let mut engine = engine(json!({"name":"session","permission_mode":"bypassPermissions","initialized":true}));
    let input = json!({"command":"make limpar"});
    let effects = line(&mut engine,ask(1,"Bash",input.clone()),10.0);
    let answer = &writes(&effects)[0]["response"];
    assert_eq!((&answer["request_id"],&answer["response"]["behavior"],&answer["response"]["updatedInput"]),(&json!(1),&json!("allow"),&input));
    assert!(format!("{effects:?}").contains("make limpar") && format!("{effects:?}").contains("local_output"));
    assert!(engine.view()["pending"].as_array().unwrap().is_empty());
    // A pergunta do agente e a aprovação do plano continuam da pessoa.
    assert!(writes(&line(&mut engine,ask(2,"ExitPlanMode",json!({"plan":"# P"})),11.0)).is_empty());
    assert!(writes(&line(&mut engine,ask(3,"AskUserQuestion",json!({"questions":[{"question":"Q?","options":[]}]})),12.0)).is_empty());
    assert_eq!(engine.view()["pending"].as_array().unwrap().len(),1);
    assert!(engine.view()["question"].is_object());
}

fn unchecked(id:u64,command:&str) -> Value {
    let mut event = ask(id,"Bash",json!({"command":command}));
    event["request"]["decision_reason_type"] = json!("safetyCheck");
    event["request"]["decision_reason"] = json!("MOTIVO");
    event
}
fn behavior(effects:&[Effect]) -> Option<Value> { writes(effects).first().map(|frame|frame["response"]["response"]["behavior"].clone()) }

#[test]
fn bypass_returns_an_unchecked_command_every_time_and_never_asks_the_person() {
    for mode in ["bypassPermissions","plan"] {
        let mut engine = engine(json!({"name":"session","permission_mode":mode,"previous_non_plan":"bypassPermissions","initialized":true}));
        let first = writes(&line(&mut engine,unchecked(1,"cd x; rm y/*"),10.0));
        let answer = &first[0]["response"]["response"];
        assert_eq!(answer["behavior"],"deny");
        assert!(answer["message"].as_str().unwrap().starts_with("MOTIVO"));
        let mut other_agent = unchecked(2,"cd x; rm y/*");
        other_agent["request"]["agent_id"] = json!("a1");
        let other = writes(&line(&mut engine,other_agent,11.0));
        assert_eq!(other[0]["response"]["response"],*answer,"o outro agente ainda não insistiu");
        let mut no_reason = unchecked(3,"rm z/*");
        no_reason["request"].as_object_mut().unwrap().remove("decision_reason");
        assert_eq!(behavior(&line(&mut engine,no_reason,11.0)),Some(json!("deny")));
        for id in 4..6 {
            let again = writes(&line(&mut engine,unchecked(id,"cd x; rm y/*"),12.0));
            let again = &again[0]["response"]["response"];
            assert_eq!(again["behavior"],"deny");
            assert_ne!(again["message"],answer["message"],"a insistência recebe outra orientação");
        }
        assert!(engine.view()["pending"].as_array().unwrap().is_empty());
    }
}

#[test]
fn reconnecting_keeps_the_saved_mode_and_returns_the_lost_answer_again() {
    let retained = |ask:Value| { let mut raw = snapshot();
        raw.init = Some(json!({"type":"system","subtype":"init","session_id":"sid","permissionMode":"bypassPermissions"}).to_string());
        raw.pendentes = vec![ask.to_string()]; raw };
    // A pessoa saiu do bypass no meio do turno; o `init` guardado ainda diz bypass.
    let mut manual = engine(json!({"name":"session","session_id":"sid","permission_mode":"manual","initialized":true}));
    let effects = manual.hydrate(retained(ask(1,"Bash",json!({"command":"ls"})))).unwrap();
    assert!(!format!("{effects:?}").contains("\"allow\""),"{effects:?}");
    assert_eq!(manual.view()["pending"].as_array().unwrap().len(),1);
    assert_eq!(manual.view()["permission_mode"],"manual");
    let mut bypass = engine(json!({"name":"session","session_id":"sid","permission_mode":"bypassPermissions","initialized":true}));
    line(&mut bypass,unchecked(1,"rm z/*"),10.0);
    bypass.reattach(retained(unchecked(1,"rm z/*"))).unwrap();
    assert!(bypass.view()["pending"].as_array().unwrap().is_empty(),"a devolução perdida na queda não é insistência");
}

#[test]
fn entering_bypass_releases_what_was_waiting() {
    let mut engine = engine(json!({"name":"session","permission_mode":"manual","initialized":true}));
    for event in [ask(1,"Bash",json!({"command":"ls"})),ask(2,"ExitPlanMode",json!({"plan":"# P"}))] {
        assert!(writes(&line(&mut engine,event,10.0)).is_empty(),"fora do bypass, pergunta");
    }
    let effects = line(&mut engine,json!({"type":"system","subtype":"status","permissionMode":"bypassPermissions"}),11.0);
    let sent = writes(&effects);
    assert_eq!(sent.len(),1,"{sent:?}");
    assert_eq!((&sent[0]["response"]["request_id"],&sent[0]["response"]["response"]["behavior"]),(&json!(1),&json!("allow")));
    assert_eq!(engine.view()["pending"].as_array().unwrap().len(),1);
}

/// Sem terminal, o cartão publicado é o que o app responde: o ID sai do próprio estado.
fn identified(engine:&mut ClaudeEngine) {
    engine.set_interactions("key".into(),std::sync::Arc::new(hangar_interactions::InteractionStore::default())).unwrap();
}
fn shown_id(engine:&ClaudeEngine) -> Option<String> { engine.view()["public_state"]["interaction_id"].as_str().map(str::to_owned) }
fn ack(engine:&mut ClaudeEngine,operation_id:&str) {
    engine.apply(EngineInput::WriteAck { operation_id:operation_id.into(),outcome:WriteOutcome::Written },clock(11.0)).unwrap();
}

#[test]
fn headless_permission_card_carries_the_id_that_answers_it() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    identified(&mut engine);
    line(&mut engine,json!({"type":"control_request","request_id":7,"request":{
        "subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),10.0);
    let state = engine.view()["public_state"].clone();
    assert_eq!(state["question"],"Permitir Bash? ls");
    let shown = shown_id(&engine);
    assert!(shown.is_some(),"permissão publicada sem interaction_id: {state}");
    let shown = shown.unwrap();
    assert_eq!(shown_id(&engine).as_deref(),Some(shown.as_str()),"o mesmo cartão mantém o ID");
    let missing = engine.command(command(OperationKind::Select,json!({"option":1})),clock(10.0)).unwrap_err();
    assert_eq!(missing.code,"erro_interacao_sem_identidade");
    let effects = engine.command(command(OperationKind::Select,json!({"option":1,"interaction_id":shown})),clock(10.0)).unwrap();
    assert_eq!(writes(&effects)[0]["response"]["request_id"],7);
    assert_eq!(writes(&effects)[0]["response"]["response"]["behavior"],"allow");
    ack(&mut engine,"op-1");
    assert!(shown_id(&engine).is_none(),"respondido, o cartão sai");
    line(&mut engine,json!({"type":"control_request","request_id":8,"request":{
        "subtype":"can_use_tool","tool_name":"Bash","input":{"command":"pwd"}}}),12.0);
    assert_ne!(shown_id(&engine).as_deref(),Some(shown.as_str()));
    let stale = engine.command(RuntimeCommand { operation_id:"op-2".into(),kind:OperationKind::Select,
        payload:json!({"option":1,"interaction_id":shown}) },clock(12.0)).unwrap_err();
    assert_eq!(stale.code,"erro_interacao_desatualizada");
}

#[test]
fn headless_question_and_plan_cards_carry_the_id_that_answers_them() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    identified(&mut engine);
    line(&mut engine,json!({"type":"control_request","request_id":1,"request":{
        "subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{
        "question":"Qual opção?","header":"Opção","multiSelect":false,"options":[{"label":"A","description":""}]}]}}}),10.0);
    let form = engine.view()["public_state"]["codex_question"].clone();
    let form_id = form["interaction_id"].as_str().map(str::to_owned);
    assert!(form_id.is_some(),"pergunta publicada sem interaction_id: {form}");
    let effects = engine.command(command(OperationKind::AnswerQuestions,json!({"request_id":1,
        "answers":[{"kind":"option","indices":[0]}],"interaction_id":form_id})),clock(10.0)).unwrap();
    assert_eq!(writes(&effects)[0]["response"]["response"]["updatedInput"]["answers"]["Qual opção?"],"A");
    ack(&mut engine,"op-1");
    line(&mut engine,json!({"type":"control_request","request_id":2,"request":{
        "subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":"# Plano"},"tool_use_id":"t1"}}),12.0);
    assert_eq!(engine.view()["public_state"]["question"],"Aprovar o plano?");
    let plan = shown_id(&engine);
    assert!(plan.is_some(),"plano publicado sem interaction_id");
    let effects = engine.command(RuntimeCommand { operation_id:"op-2".into(),kind:OperationKind::Select,
        payload:json!({"option":1,"interaction_id":plan}) },clock(12.0)).unwrap();
    assert_eq!(writes(&effects)[0]["response"]["request_id"],2);
    assert_eq!(writes(&effects)[0]["response"]["response"]["behavior"],"allow");
}

fn assert_unanswerable(state:&Value,problema:&str) {
    assert_eq!(state["problema"],problema,"{state}");
    assert!(state["problema_detalhe"].as_str().unwrap_or("").contains("erro_interacao_"),"código da identidade fora do detalhe: {state}");
    assert!(state["options"].is_null() && state["codex_question"].is_null() && state["interaction_id"].is_null()
        && state["claude_plan_pending"].is_null(),"cartão sem ID parece respondível: {state}");
}

#[test]
fn headless_card_without_identity_store_is_shown_unanswerable() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"control_request","request_id":7,"request":{
        "subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),10.0);
    assert_unanswerable(&engine.view()["public_state"],"runtime_falhou");
    line(&mut engine,json!({"type":"control_request","request_id":8,"request":{
        "subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Q?","options":[]}]}}}),10.0);
    assert_unanswerable(&engine.view()["public_state"],"runtime_falhou");
}

#[test]
fn headless_identity_error_keeps_the_existing_problem_and_its_own_code() {
    use hangar_interactions::{InteractionBinding, InteractionStore};
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let store = std::sync::Arc::new(InteractionStore::default());
    engine.set_interactions("key".into(),store.clone()).unwrap();
    line(&mut engine,json!({"type":"result","subtype":"error_max_turns","is_error":true,"result":"limite"}),10.0);
    // Outra vida tomou a chave: observar o cartão desta falha.
    store.bind(&InteractionBinding { key:"key".into(),conversation:"other".into(),generation:9 }).unwrap();
    line(&mut engine,json!({"type":"control_request","request_id":7,"request":{
        "subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":"# P"}}}),11.0);
    let state = engine.view()["public_state"].clone();
    assert_unanswerable(&state,"headless_turno_erro");
    assert!(state["problema_detalhe"].as_str().unwrap().starts_with("error_max_turns: limite"),"{state}");
}

#[test]
fn question_validates_current_request() {
    use hangar_interactions::{InteractionBinding, InteractionKind, InteractionStore, native_target};
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let store = std::sync::Arc::new(InteractionStore::default());
    engine.set_interactions("key".into(),store.clone()).unwrap();
    line(&mut engine,json!({"type":"control_request","request_id":1,"request":{
        "subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{
        "question":"Qual opção?","header":"Opção","multiSelect":true,
        "options":[{"label":"A","description":"Primeira"},{"label":"B","description":"Segunda"}]}]}}}),10.0);
    // A resposta leva a identidade da pergunta exibida, como o app manda.
    let binding = InteractionBinding { key:"key".into(),conversation:"sid".into(),generation:1 };
    let shown = store.observe(&binding,&native_target(InteractionKind::Question,"sid",&json!(1)),Some(engine.view()["question"].clone())).unwrap().unwrap();
    assert!(engine.command(command(OperationKind::AnswerQuestions,json!({"request_id":"1","answers":[],"interaction_id":shown})),clock(10.0)).is_err());
    let effects = engine.command(command(OperationKind::AnswerQuestions,json!({"request_id":1,"answers":[{"kind":"option","indices":[0,1]}],"interaction_id":shown})),clock(10.0)).unwrap();
    assert_eq!(writes(&effects)[0]["response"]["response"]["updatedInput"]["answers"]["Qual opção?"],"A, B");
}

#[test]
fn interrupt_denies_all_pending_first() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    for id in [1,2] { line(&mut engine,json!({"type":"control_request","request_id":id,
        "request":{"subtype":"can_use_tool","tool_name":"Edit","input":{}}}),10.0); }
    let effects = engine.command(command(OperationKind::Interrupt,json!({})),clock(10.0)).unwrap();
    let frames = writes(&effects);
    assert_eq!(frames.len(),3);
    assert_eq!(frames[0]["response"]["response"]["behavior"],"deny");
    assert_eq!(frames[1]["response"]["response"]["behavior"],"deny");
    assert_eq!(frames[2]["request"]["subtype"],"interrupt");
}

/// `_pode_estacionar` do Python: o tempo parado conta do último evento da CLI ou comando nosso, e qualquer
/// coisa em aberto (turno, permissão, pergunta, subida, esforço pendente, trabalho de fundo, processo morto) impede.
#[test]
fn park_idle_counts_from_the_last_activity_and_only_with_nothing_open() {
    const PARK:f64 = 65.0 * 60.0;
    let ready = || engine(json!({"name":"session","session_id":"sid","initialized":true,"permission_mode":"manual"}));
    let mut session = ready();
    assert_eq!(session.park_idle(10.0 + PARK),Some(PARK),"parada desde a abertura");
    session.command(command(OperationKind::Input,json!({"text":"oi"})),clock(100.0)).unwrap();
    assert_eq!(session.park_idle(100.0 + PARK),None,"turno em curso");
    line(&mut session,json!({"type":"result","subtype":"success","result":"ok"}),300.0);
    assert_eq!(session.park_idle(300.0 + PARK - 1.0),Some(PARK - 1.0),"o fim do turno é atividade");
    line(&mut session,json!({"type":"rate_limit_event","rate_limit_info":{}}),400.0);
    assert_eq!(session.park_idle(400.0 + PARK),Some(PARK),"qualquer evento da CLI é atividade");
    line(&mut session,json!({"type":"keep_alive"}),500.0);
    line(&mut session,json!({"type":"cano_stderr","linha":"aviso"}),600.0);
    assert_eq!(session.park_idle(400.0 + PARK),Some(PARK),"keep_alive e stderr do cano não são atividade");

    let mut permission = ready();
    line(&mut permission,json!({"type":"control_request","request_id":"p","request":{"subtype":"can_use_tool","tool_name":"Edit","input":{}}}),10.0);
    assert_eq!(permission.view()["pending"].as_array().unwrap().len(),1,"a permissão ficou em aberto");
    assert_eq!(permission.park_idle(10.0 + PARK * 2.0),None,"permissão em aberto");

    let mut question = ready();
    line(&mut question,json!({"type":"control_request","request_id":"q","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[]}}}),10.0);
    assert_eq!(question.park_idle(10.0 + PARK * 2.0),None,"pergunta em aberto");

    let starting = engine(json!({"name":"session","session_id":"sid"}));
    assert_eq!(starting.park_idle(10.0 + PARK * 2.0),None,"subida sem initialize");

    let effort = engine(json!({"name":"session","session_id":"sid","initialized":true,"effort_intent":{"operation_id":"e","value":"high","status":"prepared"}}));
    assert_eq!(effort.park_idle(10.0 + PARK * 2.0),None,"esforço pendente");
    for status in ["rejected","unknown"] {
        let settled = engine(json!({"name":"session","session_id":"sid","initialized":true,"effort_intent":{"operation_id":"e","value":"high","status":status}}));
        assert_eq!(settled.park_idle(10.0 + PARK),Some(PARK),"esforço {status} não está pendente");
    }

    let mut background = ready();
    line(&mut background,json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"t1","task_type":"local_bash","description":"build"}]}),10.0);
    assert_eq!(background.park_idle(10.0 + PARK * 2.0),None,"trabalho de fundo vivo");

    let mut dead = ready();
    line(&mut dead,json!({"type":"cano_saiu","code":0}),10.0);
    assert_eq!(dead.park_idle(10.0 + PARK * 2.0),None,"processo já morto não tem o que estacionar");
}

#[test]
fn subagent_does_not_close_parent() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),10.0);
    line(&mut engine,json!({"type":"result","subtype":"success","parent_tool_use_id":"child"}),11.0);
    assert_eq!(engine.view()["in_progress"],true);
}

#[test]
fn usage_last_call_is_context() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":39000,"output_tokens":4}}}),10.0);
    line(&mut engine,json!({"type":"result","subtype":"success","usage":{"input_tokens":500000}}),11.0);
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":0}}}),12.0);
    assert_eq!(engine.view()["usage"]["cache_read_input_tokens"],39000);
}

/// O `/compact` da sessão parada reconfere a parada no ator: o que chegou depois da vista do vigia cancela o pedido.
#[test]
fn idle_compact_rechecks_the_idle_time_inside_the_actor() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":250000,
        "cache_creation_input_tokens":10,"cache_creation":{"ephemeral_1h_input_tokens":10}}}}),20.0);
    line(&mut engine,json!({"type":"result","subtype":"success"}),21.0);
    assert_eq!(engine.view()["idle_compact_tokens"],250012);
    let early = engine.command(command(OperationKind::Compact,json!({"idle_after_s":3360.0})),clock(60.0)).err().unwrap();
    assert_eq!(early.code,"idle_compact_stale");
    let effects = engine.command(command(OperationKind::Compact,json!({"idle_after_s":3360.0})),clock(3400.0)).unwrap();
    assert_eq!(writes(&effects)[0]["message"]["content"][0]["text"],"/compact");
    assert_eq!(engine.view()["idle_compacted"],false);
    line(&mut engine,json!({"type":"system","subtype":"compact_boundary"}),3430.0);
    assert_eq!(engine.view()["idle_compacted"],true);
    assert!(engine.view()["idle_compact_tokens"].is_null());
}

/// O prazo do cache conta da última chamada à API: evento sem `usage` (trabalho de fundo, hooks) não o adia.
#[test]
fn idle_compact_age_counts_from_the_last_api_call() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":250000,
        "cache_creation_input_tokens":10,"cache_creation":{"ephemeral_1h_input_tokens":10}}}}),20.0);
    line(&mut engine,json!({"type":"result","subtype":"success"}),21.0);
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}),620.0);
    assert_eq!(engine.idle_compact_age(3400.0),Some(3380.0));
}

/// Comando de shell ao fundo não impede o resumo antes de o cache vencer, mas segura o processo; subagente impede os dois.
#[test]
fn idle_compact_ignores_background_shells_but_waits_for_agents() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":250000,
        "cache_creation_input_tokens":10,"cache_creation":{"ephemeral_1h_input_tokens":10}}}}),20.0);
    line(&mut engine,json!({"type":"result","subtype":"success"}),21.0);
    let shell = json!({"task_id":"b1","task_type":"local_bash","description":"npm run dev"});
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[shell]}),22.0);
    assert_eq!(engine.idle_compact_age(3400.0),Some(3380.0));
    assert_eq!(engine.park_idle(3400.0),None,"estacionar mataria o comando");
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[shell,{"task_id":"a1","run_id":"r","task_type":"local_agent"}]}),23.0);
    assert_eq!(engine.idle_compact_age(3400.0),None,"o subagente ainda vai devolver o resultado");
}

/// O `/compact` da sessão parada que nem saiu ao cano solta o turno e pode ser tentado de novo.
#[test]
fn an_unwritten_idle_compact_releases_the_turn_and_can_retry() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":250000,
        "cache_creation_input_tokens":10,"cache_creation":{"ephemeral_1h_input_tokens":10}}}}),20.0);
    line(&mut engine,json!({"type":"result","subtype":"success"}),21.0);
    engine.command(command(OperationKind::Compact,json!({"idle_after_s":3360.0})),clock(3400.0)).unwrap();
    assert_eq!(engine.view()["in_progress"],true);
    engine.apply(EngineInput::WriteAck { operation_id:"op-1".into(),outcome:WriteOutcome::NotWritten },clock(3400.1)).unwrap();
    assert_eq!(engine.view()["in_progress"],false);
    assert_eq!(engine.idle_compact_age(3401.0),Some(3381.0),"a tentativa recusada não conta como feita");
    let effects = engine.command(command(OperationKind::Compact,json!({"idle_after_s":3360.0})),clock(3401.0)).unwrap();
    assert_eq!(writes(&effects)[0]["message"]["content"][0]["text"],"/compact");
}

/// Ack `Unknown` do resumo não prova que ele parou: o turno segue até o `result`.
#[test]
fn an_unknown_ack_keeps_the_idle_compact_turn() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":2,"cache_read_input_tokens":250000,
        "cache_creation_input_tokens":10,"cache_creation":{"ephemeral_1h_input_tokens":10}}}}),20.0);
    line(&mut engine,json!({"type":"result","subtype":"success"}),21.0);
    engine.command(command(OperationKind::Compact,json!({"idle_after_s":3360.0})),clock(3400.0)).unwrap();
    engine.apply(EngineInput::WriteAck { operation_id:"op-1".into(),outcome:WriteOutcome::Unknown },clock(3400.1)).unwrap();
    assert_eq!(engine.view()["in_progress"],true);
}

#[test]
fn first_150ms_last_and_clear() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    let mut publications = Vec::new();
    for (time,event) in [(10.0,json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"Olá "}})),
        (10.1,json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"mundo"}}))] {
        publications.extend(line(&mut engine,json!({"type":"stream_event","event":event}),time));
    }
    publications.extend(engine.apply(EngineInput::Tick,clock(10.15)).unwrap());
    publications.extend(line(&mut engine,json!({"type":"assistant","message":{"content":[{"type":"text","text":"Olá mundo"}]}}),10.2));
    publications.extend(engine.apply(EngineInput::Tick,clock(10.3)).unwrap());
    let texts:Vec<_> = publications.into_iter().filter_map(|e|match e {
        Effect::Publish { channel,data } if channel == "preview" => Some(data["text"].clone()),_=>None }).collect();
    assert_eq!(texts,vec![json!("Olá "),json!("Olá mundo"),json!("")]);
}

/// A mensagem chega logo depois do primeiro pedaço, antes do envio seguinte: o fim leva o texto inteiro do bloco.
#[test]
fn block_end_carries_the_whole_text() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    let mut publications = Vec::new();
    for delta in [json!({"type":"thinking_delta","thinking":"Vou "}),json!({"type":"thinking_delta","thinking":"ver"}),
        json!({"type":"text_delta","text":"Sim, est"}),json!({"type":"text_delta","text":"á pronto."})] {
        publications.extend(line(&mut engine,json!({"type":"stream_event","event":{"type":"content_block_delta","delta":delta}}),10.0));
    }
    publications.extend(line(&mut engine,json!({"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Vou ver"},
        {"type":"text","text":"Sim, está pronto."}]}}),10.01));
    let ended = |channel:&str| publications.iter().filter_map(|e|match e {
        Effect::Publish { channel:c,data } if c == channel && data["text"] == "" => Some(data["ended"].clone()),_=>None }).collect::<Vec<_>>();
    assert_eq!(ended("preview"),vec![json!("Sim, está pronto.")]);
    assert_eq!(ended("thinking"),vec![json!("Vou ver")]);
}

#[test]
fn unknown_control_is_neutral() {
    let mut engine = engine(json!({"name":"session"}));
    let effects = line(&mut engine,json!({"type":"control_request","request_id":"future",
        "request":{"subtype":"future_method"}}),10.0);
    assert_eq!(writes(&effects)[0]["response"]["response"],json!({}));
    assert!(effects.iter().any(|e|matches!(e,Effect::Policy { kind,.. } if kind == "unknown_private")));
}

#[test]
fn clear_discards_old_control_and_queued_write() {
    let mut engine = engine(json!({"name":"session", "initialized":true, "session_id":"before"}));
    let effects = engine.command(command(OperationKind::SetModel,json!({"model":"next"})),clock(10.0)).unwrap();
    let request_id = writes(&effects)[0]["request_id"].clone();
    let reset = line(&mut engine,json!({"type":"system", "subtype":"init", "session_id":"after"}),11.0);
    assert!(reset.iter().any(|effect|matches!(effect,Effect::Reply { disposition:Disposition::Unknown,.. })));
    assert!(!engine.write_is_current("op-1"));
    line(&mut engine,json!({"type":"control_response", "response":{"request_id":request_id,
        "subtype":"success", "response":{}}}),12.0);
    assert_ne!(engine.view()["model"], "next");
    assert_eq!(engine.view()["conversation"], "after");
}

#[test]
fn effort_is_deferred_until_a_safe_boundary() {
    let mut engine = engine(json!({"name":"session","initialized":true,"effort":"medium"}));
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),10.0);
    let effects = engine.command(command(OperationKind::SetEffort,json!({"effort":"high"})),clock(11.0)).unwrap();
    assert!(writes(&effects).is_empty());
    assert_eq!(engine.view()["effort_intent"]["operation_id"],"op-1");
    let effects = line(&mut engine,json!({"type":"result","subtype":"success"}),12.0);
    assert!(effects.iter().any(|e|matches!(e,Effect::Write { operation_id:Some(id),.. } if id == "op-1:effort")));
    assert_eq!(engine.view()["effort"],"medium");
    line(&mut engine,json!({"type":"assistant","local_command_source":"/effort","message":{
        "content":[{"type":"text","text":"Set effort level to high (this session only)"}]}}),13.0);
    assert_eq!(engine.view()["effort"],"high");
}

/// Formato real da CLI: a SAÍDA vai no `local_command_source`, sem o nome do comando. Outra saída local no
/// meio não confirma nem recusa o esforço.
#[test]
fn effort_is_confirmed_by_the_cli_output_carried_in_the_source() {
    let mut engine = engine(json!({"name":"session","initialized":true,"effort":"medium"}));
    let effects = engine.command(command(OperationKind::SetEffort,json!({"effort":"low"})),clock(10.0)).unwrap();
    assert!(effects.iter().any(|e|matches!(e,Effect::Write { operation_id:Some(id),.. } if id == "op-1:effort")));
    line(&mut engine,json!({"type":"assistant","local_command_source":"<local-command-stdout>Total cost: $0</local-command-stdout>",
        "message":{"content":[{"type":"text","text":"Total cost: $0"}]}}),11.0);
    assert_eq!(engine.view()["effort_intent"]["status"],"dispatching");
    let out = "Set effort level to low (this session only): Quick, straightforward implementation with minimal overhead";
    let effects = line(&mut engine,json!({"type":"assistant","local_command_source":format!("<local-command-stdout>{out}</local-command-stdout>"),
        "message":{"content":[{"type":"text","text":out}]}}),12.0);
    assert_eq!(engine.view()["effort"],"low");
    assert!(effects.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Accepted,.. } if operation_id == "op-1")));
}

#[test]
fn effort_typed_by_the_user_keeps_its_slash_command_on_the_answer() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    engine.command(command(OperationKind::Steer,json!({"text":"/effort high"})),clock(11.0)).unwrap();
    let out = "Set effort level to high (this session only): Comprehensive implementation";
    let effects = line(&mut engine,json!({"type":"assistant","local_command_source":format!("<local-command-stdout>{out}</local-command-stdout>"),
        "message":{"content":[{"type":"text","text":out}]}}),12.0);
    // Saída de comando não é aviso: sem o mapa que faria os clientes desenhá-la como linha de aviso.
    assert!(effects.iter().any(|e|matches!(e,Effect::Policy { kind,payload,.. } if kind == "local_output" && payload["source"] == "/effort high" && payload["meta"].is_null())));
}

/// A CLI põe a SAÍDA no `local_command_source`, não o comando.
#[test]
fn local_answer_carries_the_slash_command_that_was_written() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    engine.command(command(OperationKind::Steer,json!({"text":"/btw"})),clock(11.0)).unwrap();
    let effects = line(&mut engine,json!({"type":"assistant",
        "local_command_source":"<local-command-stdout>/btw isn't available in this environment.</local-command-stdout>",
        "message":{"content":[{"type":"text","text":"/btw isn't available in this environment."}]}}),12.0);
    assert!(effects.iter().any(|e|matches!(e,Effect::Policy { kind,payload,.. } if kind == "local_output" && payload["source"] == "/btw")));
    let again = line(&mut engine,json!({"type":"assistant","local_command_source":"<local-command-stdout>x</local-command-stdout>",
        "message":{"content":[{"type":"text","text":"x"}]}}),13.0);
    assert!(again.iter().any(|e|matches!(e,Effect::Policy { kind,payload,.. } if kind == "local_output" && payload["source"].is_null())));
}

#[test]
fn late_ack_does_not_override_result() {
    let mut engine = engine(json!({"name":"session"}));
    let effects = engine.start_initialize("init".into()).unwrap();
    let request_id = writes(&effects)[0]["request_id"].clone();
    line(&mut engine,json!({"type":"control_response","response":{
        "request_id":request_id,"subtype":"success","response":{}}}),11.0);
    let effects = engine.apply(EngineInput::WriteAck { operation_id:"init".into(),outcome:WriteOutcome::Unknown },clock(12.0)).unwrap();
    assert!(!effects.iter().any(|e|matches!(e,Effect::Reply { disposition:Disposition::Unknown,.. })));
    assert_eq!(engine.view()["deliverable"],true);
}

#[test]
fn mods_call_needs_a_surface_and_a_live_attach() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    let refused = engine.mods_call(1,ModsCall::Show { site:"p".into() },7.0,clock(10.0)).err().unwrap();
    assert_eq!(refused.code,"erro_mod_botao_inexistente","sem superfície ligada");
    engine.enable_surface("ui:t".into());
    let effects = engine.mods_call(2,ModsCall::Show { site:"p".into() },7.0,clock(10.0)).unwrap();
    assert!(effects.iter().any(|effect|matches!(effect,Effect::Surface { effect:SurfaceEffect::Reply { token:2,result:Err(error) } }
        if error.code == "erro_mod_painel_inexistente")),"superfície ainda não ligada responde na hora");
}

fn surface_engine(metadata:Value) -> ClaudeEngine { let mut engine = engine(metadata); engine.enable_surface("ui:t".into()); engine }
fn surface_writes(effects:&[Effect]) -> Vec<Value> {
    effects.iter().filter_map(|e|match e { Effect::Surface { effect:SurfaceEffect::Write { frame, .. } }=>Some(frame.clone()),_=>None }).collect()
}
fn cano_snapshot_json() -> Value {
    serde_json::from_str(include_str!("fixtures/fresh_cano.json")).unwrap()
}

fn snapshot() -> CanoSnapshot { CanoSnapshot::parse(cano_snapshot_json()).unwrap() }
/// Motor com a superfície ligada e a faixa já desenhada (nenhum desenho em voo).
fn attached() -> ClaudeEngine {
    let mut engine = surface_engine(json!({"name":"session","initialized":true}));
    let attach = surface_writes(&engine.hydrate(snapshot()).unwrap())[0].clone();
    let effects = line(&mut engine,json!({"type":"control_response","response":{"subtype":"success","request_id":attach["request_id"],"response":{"surfaces":["desktop"]}}}),11.0);
    let band = surface_writes(&effects).into_iter().find(|frame|frame["request"]["subtype"] == "ui_render").unwrap();
    line(&mut engine,json!({"type":"control_response","response":{"subtype":"success","request_id":band["request_id"],
        "response":{"tree":{"type":"Text"},"hooked":true}}}),11.0);
    engine
}

#[test]
fn surface_attaches_only_when_initialize_offers_it() {
    for (capabilities,attaches) in [(json!(["ui_surface_v1"]),true),(json!([]),false)] {
        let mut engine = surface_engine(json!({"name":"session"}));
        let request_id = writes(&engine.start_initialize("init".into()).unwrap())[0]["request_id"].clone();
        let effects = line(&mut engine,json!({"type":"control_response","response":{"request_id":request_id,"subtype":"success",
            "response":{"commands":[],"capabilities":capabilities}}}),11.0);
        let attach = surface_writes(&effects).into_iter().find(|frame|frame["request"]["subtype"] == "ui_attach");
        assert_eq!(attach.is_some(),attaches);
        assert!(writes(&effects).iter().all(|frame|frame["request"]["subtype"] != "ui_attach"),"ui_attach nunca vai pelo diário");
    }
}

#[test]
fn hydrated_initialized_session_attaches_again() {
    let mut surfaced = surface_engine(json!({"name":"session","initialized":true}));
    let frames = surface_writes(&surfaced.hydrate(snapshot()).unwrap());
    assert_eq!(frames[0]["request"]["subtype"],"ui_attach");
    let mut plain = engine(json!({"name":"session","initialized":true}));
    assert!(surface_writes(&plain.hydrate(snapshot()).unwrap()).is_empty(),"sem superfície ligada nada sai");
}

#[test]
fn hydrate_with_the_process_gone_does_not_attach() {
    // A15: com `saiu` no retrato, o `ui_attach` iria a um processo morto e venceria em 15 s.
    let mut engine = surface_engine(json!({"name":"session","initialized":true}));
    let mut gone = cano_snapshot_json();
    gone["saiu"] = json!(0);
    assert!(surface_writes(&engine.hydrate(CanoSnapshot::parse(gone).unwrap()).unwrap()).is_empty());
    // Não iniciada: a ligação espera o `initialize` dizer se o processo aceita a superfície.
    let mut fresh = surface_engine(json!({"name":"session"}));
    assert!(surface_writes(&fresh.hydrate(snapshot()).unwrap()).is_empty());
}

#[test]
fn ui_lines_go_to_the_surface_and_never_to_the_unknown_log() {
    let mut engine = surface_engine(json!({"name":"session","initialized":true}));
    let attach = surface_writes(&engine.hydrate(snapshot()).unwrap())[0].clone();
    let effects = line(&mut engine,json!({"type":"control_response","response":{"subtype":"success","request_id":attach["request_id"],"response":{"surfaces":["desktop"]}}}),11.0);
    assert!(surface_writes(&effects).iter().any(|frame|frame["request"]["subtype"] == "ui_render"));
    assert!(!effects.iter().any(|e|matches!(e,Effect::Reply { .. })),"resposta ui_* não fecha operação da fila");
    let effects = line(&mut engine,json!({"type":"system","subtype":"ui_toast","plugin":"vitrine","text":"oi","timeout_ms":4000,"uuid":"u","session_id":"s"}),11.0);
    assert!(effects.iter().any(|e|matches!(e,Effect::Surface { effect:SurfaceEffect::Toast { text,.. } } if text == "oi")));
    assert!(!effects.iter().any(|e|matches!(e,Effect::Policy { kind,.. } if kind == "unknown_private" || kind == "local_output")));
}

#[test]
fn ui_copy_is_answered_off_the_journal() {
    let mut engine = attached();
    let effects = line(&mut engine,json!({"type":"control_request","request_id":"uuid-1","request":{"subtype":"ui_copy","surface":"desktop","client_id":"hangar","plugin":"vitrine","text":"Texto"}}),12.0);
    assert!(writes(&effects).is_empty(),"nada pelo diário");
    assert_eq!(surface_writes(&effects)[0]["response"]["response"],json!({"copied":true}));
    assert!(effects.iter().any(|e|matches!(e,Effect::Surface { effect:SurfaceEffect::Copied { text,.. } } if text == "Texto")));
}

#[test]
fn without_surface_ui_copy_keeps_the_empty_answer() {
    let mut engine = engine(json!({"name":"session","initialized":true}));
    let effects = line(&mut engine,json!({"type":"control_request","request_id":"uuid-1","request":{"subtype":"ui_copy","text":"x"}}),12.0);
    assert_eq!(writes(&effects)[0]["response"]["response"],json!({}));
}

#[test]
fn automatic_answers_never_reuse_an_operation_id() {
    let mut engine = engine(json!({"name":"session","permission_mode":"plan","previous_non_plan":"bypassPermissions","initialized":true}));
    let mut ids = Vec::new();
    for (request,subtype) in [(1,"can_use_tool"),(2,"can_use_tool"),(3,"hook_callback"),(4,"hook_callback")] {
        let effects = line(&mut engine,json!({"type":"control_request","request_id":request,
            "request":{"subtype":subtype,"tool_name":"Read","input":{}}}),10.0);
        ids.extend(effects.iter().filter_map(|e|match e { Effect::Write { operation_id:Some(id),.. } => Some(id.clone()),_=>None }));
    }
    let unique:std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!((ids.len(),unique.len()),(4,4),"resposta automática repetiu o ID da operação: {ids:?}");
}

fn notes(effects:&[Effect]) -> Vec<String> {
    effects.iter().filter_map(|e|match e { Effect::Policy { kind,payload,.. } if kind == "local_output" => payload["text"].as_str().map(str::to_owned),_=>None }).collect()
}

#[test]
fn request_cancelled_by_the_cli_leaves_a_note() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"control_request","request_id":7,"request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),10.0);
    let effects = line(&mut engine,json!({"type":"control_cancel_request","request_id":7}),11.0);
    // O cancelamento vem também do Parar, do fim do turno e do prazo da CLI: sem prova de que foi um hook, o texto é neutro.
    assert_eq!(notes(&effects),vec!["⚙️ Permitir Bash? ls — encerrado antes da sua resposta".to_owned()]);
    line(&mut engine,json!({"type":"control_request","request_id":8,"request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
        "input":{"questions":[{"question":"Qual pasta?","options":[]}]}}}),12.0);
    let effects = line(&mut engine,json!({"type":"control_cancel_request","request_id":8}),13.0);
    assert_eq!(notes(&effects),vec!["⚙️ Pergunta cancelada antes da resposta: Qual pasta?".to_owned()]);
    assert!(notes(&line(&mut engine,json!({"type":"control_cancel_request","request_id":9}),14.0)).is_empty(),"pedido desconhecido não vira nota");
}

#[test]
fn engine_session_keeps_its_fixed_route_over_the_model_the_cli_reports() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true,"engine_account":"kimi","model":"kimi-k3"}));
    line(&mut engine,json!({"type":"system","subtype":"init","session_id":"sid","model":"claude-base"}),10.0);
    assert_eq!(engine.view()["model"],"kimi-k3");
    let mut plain = self::engine(json!({"name":"session","session_id":"sid","initialized":true,"model":"old"}));
    line(&mut plain,json!({"type":"system","subtype":"init","session_id":"sid","model":"claude-new"}),10.0);
    assert_eq!(plain.view()["model"],"claude-new");
}

#[test]
fn working_label_keeps_the_subagent_step_and_compaction_end_only_after_compaction() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"task_started","task_id":"t","subagent_type":"Explore","description":"Lendo arquivos"}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"task_progress","task_id":"t"}),10.0);
    let label = |engine:&ClaudeEngine| engine.view()["public_state"]["label"].as_str().unwrap_or("").to_owned();
    assert!(label(&engine).starts_with("Explore: Lendo arquivos"),"passo sem descrição apagou o anterior: {}",label(&engine));
    line(&mut engine,json!({"type":"system","subtype":"compact_boundary"}),10.0);
    assert!(label(&engine).starts_with("Explore: Lendo arquivos"),"compact_boundary sem compactação limpou o rótulo: {}",label(&engine));
}

fn replies(effects:&[Effect]) -> Vec<(String,Disposition,Value)> {
    effects.iter().filter_map(|e|match e { Effect::Reply { operation_id,disposition,payload } => Some((operation_id.clone(),disposition.clone(),payload.clone())),_=>None }).collect()
}

#[test]
fn interrupt_without_a_turn_says_so_and_with_a_turn_answers_on_the_write() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let effects = engine.command(command(OperationKind::Interrupt,json!({})),clock(10.0)).unwrap();
    assert!(writes(&effects).is_empty(),"sem turno nada vai à CLI");
    assert!(replies(&effects).iter().any(|(id,disposition,payload)|id == "op-1" && *disposition == Disposition::Accepted && payload["interrupted"] == false),
        "sem turno a resposta diz que não havia o que interromper: {:?}",replies(&effects));
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),11.0);
    let effects = engine.command(RuntimeCommand { operation_id:"op-2".into(),kind:OperationKind::Interrupt,payload:json!({}) },clock(11.0)).unwrap();
    assert_eq!(writes(&effects)[0]["request"]["subtype"],"interrupt");
    let effects = engine.apply(EngineInput::WriteAck { operation_id:"op-2".into(),outcome:WriteOutcome::Written },clock(11.5)).unwrap();
    assert!(replies(&effects).iter().any(|(id,disposition,_)|id == "op-2" && *disposition == Disposition::Accepted),
        "o Parar responde quando o pedido chega à CLI, sem esperar a resposta dela");
}

#[test]
fn base_mode_not_restored_after_the_plan_shows_on_the_band() {
    for refused in [true,false] {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true,"permission_mode":"plan","previous_non_plan":"acceptEdits"}));
        identified(&mut engine);
        line(&mut engine,json!({"type":"control_request","request_id":1,"request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":"# P"}}}),10.0);
        let plan = shown_id(&engine);
        engine.command(command(OperationKind::Select,json!({"option":1,"interaction_id":plan})),clock(10.0)).unwrap();
        let effects = line(&mut engine,json!({"type":"system","subtype":"status","permissionMode":"default"}),11.0);
        let restore = writes(&effects).into_iter().find(|frame|frame["request"]["subtype"] == "set_permission_mode").expect("volta à base pedida");
        assert_eq!(restore["request"]["mode"],"acceptEdits");
        if refused {
            line(&mut engine,json!({"type":"control_response","response":{"subtype":"error","request_id":restore["request_id"],"error":"modo recusado"}}),12.0);
        } else {
            engine.apply(EngineInput::Tick,clock(30.0)).unwrap();
        }
        let state = engine.view()["public_state"].clone();
        assert_eq!(state["problema"],"headless_turno_erro","refused={refused}: a falha ao voltar à base ficou calada: {state}");
        assert!(state["problema_detalhe"].as_str().unwrap_or("").contains("acceptEdits"),"{state}");
    }
}

#[test]
fn subagent_lifecycle_follows_the_latest_run_of_each_agent() {
    // Eventos do Claude Code 2.1.296 em stream-json (sonda `lifeprobe-a`), na ordem em que saíram.
    let mut engine = engine(json!({"name":"session","session_id":"86d31b17-559c-4868-b84d-120b080d264d","initialized":true}));
    let agent = "a33dc15d3ed06eda5";
    let events = [
        json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":agent,"run_id":"0mv6r5zbx-f32cbd7a","task_type":"local_agent","subagent_type":"general-purpose","description":"Contador sleep 8 em background"}]}),
        json!({"type":"system","subtype":"task_started","task_id":agent,"run_id":"0mv6r5zbx-f32cbd7a","tool_use_id":"toolu_019oqFWW2fJ2VXfLmPSFMF5m","description":"Contador sleep 8 em background","subagent_type":"general-purpose","is_backgrounded":true,"spawn_depth":1,"task_type":"local_agent"}),
        json!({"type":"system","subtype":"task_progress","task_id":agent,"run_id":"0mv6r5zbx-f32cbd7a","description":"Running Run sleep 8 then echo done-one","subagent_type":"general-purpose","last_tool_name":"Bash"}),
        json!({"type":"system","subtype":"task_started","task_id":"b7x65u6s6","run_id":"0mv6r65tp-6e8f6c4d","owned_by_subagent":true,"description":"Run sleep 8 then echo done-one","is_backgrounded":false,"parent_task_id":agent,"task_type":"local_bash"}),
        json!({"type":"system","subtype":"task_notification","task_id":"b7x65u6s6","run_id":"0mv6r65tp-6e8f6c4d","status":"completed","output_file":"","summary":"Run sleep 8 then echo done-one"}),
    ];
    for event in events { line(&mut engine,event,10.0); }
    let subagents = engine.view()["subagents"].clone();
    assert_eq!(subagents,json!({agent:{"state":"running","run_id":"0mv6r5zbx-f32cbd7a","end_time":null}}),"só o subagente, em execução: {subagents}");
    line(&mut engine,json!({"type":"system","subtype":"task_updated","task_id":agent,"run_id":"0mv6r5zbx-f32cbd7a","patch":{"status":"completed","end_time":1791900303614u64}}),11.0);
    line(&mut engine,json!({"type":"system","subtype":"task_notification","task_id":agent,"run_id":"0mv6r5zbx-f32cbd7a","status":"completed","summary":"done-one"}),11.0);
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}),11.0);
    assert_eq!(engine.view()["subagents"][agent],json!({"state":"completed","run_id":"0mv6r5zbx-f32cbd7a","end_time":1791900303614u64}));
    // Retomado: mesmo agentId, execução nova.
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":agent,"run_id":"0mv6r6keb-8bab04c9","task_type":"local_agent","subagent_type":"general-purpose","description":"Contador sleep 8 em background"}]}),12.0);
    line(&mut engine,json!({"type":"system","subtype":"task_started","task_id":agent,"run_id":"0mv6r6keb-8bab04c9","task_type":"local_agent","subagent_type":"general-purpose"}),12.0);
    assert_eq!(engine.view()["subagents"][agent],json!({"state":"running","run_id":"0mv6r6keb-8bab04c9","end_time":null}));
    // Desfecho atrasado da execução anterior não mexe na atual.
    line(&mut engine,json!({"type":"system","subtype":"task_notification","task_id":agent,"run_id":"0mv6r5zbx-f32cbd7a","status":"failed"}),12.5);
    assert_eq!(engine.view()["subagents"][agent]["state"],"running");
    line(&mut engine,json!({"type":"system","subtype":"task_updated","task_id":agent,"run_id":"0mv6r6keb-8bab04c9","patch":{"status":"killed","end_time":1791900324539u64}}),13.0);
    assert_eq!(engine.view()["subagents"][agent],json!({"state":"stopped","run_id":"0mv6r6keb-8bab04c9","end_time":1791900324539u64}));
}

#[test]
fn a_code_mode_agent_ends_on_the_completed_result_of_its_own_call() {
    // Agent chamado de dentro de um script do Code Mode: nasce em segundo plano e o fim chega pelo resultado da chamada.
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let agent = "a99239389a4ec1a28";
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":agent,"run_id":"0mwz846wc-c6910257","task_type":"local_agent","subagent_type":"general-purpose","description":"ping test"}]}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"task_started","task_id":agent,"run_id":"0mwz846wc-c6910257","tool_use_id":"toolu_cc_fb0ad5c7","description":"ping test","subagent_type":"general-purpose","is_backgrounded":true,"spawn_depth":1,"task_type":"local_agent"}),10.0);
    assert_eq!(engine.view()["subagents"][agent]["state"],"running");
    line(&mut engine,json!({"type":"user","parent_tool_use_id":null,"timestamp":"2026-11-27T16:35:42.739Z",
        "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_cc_fb0ad5c7","content":[{"type":"text","text":"pong"}]}]},
        "tool_use_result":{"status":"completed","agentId":agent,"content":[{"type":"text","text":"pong"}]}}),11.0);
    assert_eq!(engine.view()["subagents"][agent],json!({"state":"completed","run_id":"0mwz846wc-c6910257","end_time":1795797342739i64}));
    // O turno acaba antes de a CLI tirar o agente do conjunto vivo: o encerrado não fica no rótulo.
    line(&mut engine,json!({"type":"result","subtype":"success","is_error":false}),12.0);
    let label = engine.view()["public_state"]["label"].clone();
    assert!(label.is_null(),"o subagente encerrado sai do rótulo: {label}");
    // A CLI ainda o lista no conjunto vivo depois do fim: continua fora do rótulo.
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":agent,"run_id":"0mwz846wc-c6910257","task_type":"local_agent","subagent_type":"general-purpose","description":"ping test"}]}),12.5);
    let label = engine.view()["public_state"]["label"].clone();
    assert!(label.is_null(),"o conjunto vivo atrasado não devolve o encerrado ao rótulo: {label}");
    assert_eq!(engine.view()["subagents"][agent]["state"],"completed");
}

#[test]
fn an_agent_launched_in_the_background_keeps_running_after_the_launch_result() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let agent = "ad4039a60cfe4be2a";
    line(&mut engine,json!({"type":"system","subtype":"task_started","task_id":agent,"run_id":"r1","task_type":"local_agent","is_backgrounded":true}),10.0);
    line(&mut engine,json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_cc_236f41e5","content":"Async agent launched successfully."}]},
        "tool_use_result":{"isAsync":true,"status":"async_launched","agentId":agent}}),10.5);
    assert_eq!(engine.view()["subagents"][agent]["state"],"running");
    line(&mut engine,json!({"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_cc_236f41e5","content":"falhou","is_error":true}]},
        "tool_use_result":{"status":"completed","agentId":agent}}),11.0);
    assert_eq!(engine.view()["subagents"][agent]["state"],"running","resultado com erro não encerra");
}

#[test]
fn echoed_user_message_with_our_uuid_proves_the_delivery() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let effects = engine.command(RuntimeCommand { operation_id:"msg".into(),kind:OperationKind::Input,payload:json!({"text":"Olá"}) },clock(10.0)).unwrap();
    let uuid = writes(&effects)[0]["uuid"].as_str().expect("mensagem escrita sem uuid").to_owned();
    let echoed = |effects:&[Effect]| effects.iter().filter_map(|e|match e { Effect::InputEchoed { operation_id } => Some(operation_id.clone()),_=>None }).collect::<Vec<_>>();
    let other = line(&mut engine,json!({"type":"user","isReplay":true,"uuid":"00000000-0000-5000-8000-000000000000","message":{"role":"user","content":"Olá"}}),10.5);
    assert!(echoed(&other).is_empty(),"eco de outra mensagem não prova esta");
    let echo = line(&mut engine,json!({"type":"user","isReplay":true,"uuid":uuid,"session_id":"sid","message":{"role":"user","content":[{"type":"text","text":"Olá"}]}}),11.0);
    assert_eq!(echoed(&echo),vec!["msg".to_owned()]);
    assert!(echoed(&line(&mut engine,json!({"type":"user","isReplay":true,"uuid":uuid,"message":{"role":"user","content":"Olá"}}),11.5)).is_empty(),"o mesmo eco confirma uma vez");
}

#[test]
fn background_agent_keeps_the_label_after_the_turn_ends_until_it_leaves_the_live_set() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let agent = "a33dc15d3ed06eda5";
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":agent,"run_id":"r1","task_type":"local_agent","subagent_type":"general-purpose","description":"Contador sleep 8 em background"}]}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"task_started","task_id":agent,"run_id":"r1","task_type":"local_agent","subagent_type":"general-purpose","description":"Contador sleep 8 em background","is_backgrounded":true}),10.0);
    line(&mut engine,json!({"type":"system","subtype":"task_started","task_id":"b1","run_id":"r2","task_type":"local_bash","description":"sleep 8","is_backgrounded":false}),10.0);
    line(&mut engine,json!({"type":"result","subtype":"success","is_error":false}),11.0);
    let label = engine.view()["public_state"]["label"].clone();
    assert_eq!(label,"general-purpose: Contador sleep 8 em background","o agente de fundo vivo some do rótulo no fim do turno: {label}");
    line(&mut engine,json!({"type":"system","subtype":"background_tasks_changed","tasks":[]}),20.0);
    assert!(engine.view()["public_state"]["label"].is_null(),"fora do conjunto vivo, o agente terminou");
}

#[test]
fn answering_after_the_process_died_is_a_closed_question_not_a_server_error() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    identified(&mut engine);
    line(&mut engine,json!({"type":"control_request","request_id":7,"request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),10.0);
    let shown = shown_id(&engine);
    line(&mut engine,json!({"type":"cano_saiu","rc":1}),11.0);
    let refused = engine.command(command(OperationKind::Select,json!({"option":1,"interaction_id":shown})),clock(11.0)).unwrap_err();
    assert_eq!(refused.code,"erro_interacao_desatualizada");
}

fn persisted_problem(effects:&[Effect]) -> Option<Value> {
    effects.iter().find_map(|e|match e { Effect::PersistClaude { patch,.. } if patch.get("problema").is_some() => Some(patch["problema"].clone()),_=>None })
}

#[test]
fn crash_stays_idle_with_the_reason_and_survives_into_the_next_life() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"cano_stderr","linha":"Error: not logged in"}),11.0);
    let effects = line(&mut engine,json!({"type":"cano_saiu","rc":3}),12.0);
    let state = engine.view()["public_state"].clone();
    assert_eq!(state["state"],"idle","queda mostra a faixa do problema, não 'Sessão encerrada': {state}");
    assert_eq!((state["problema"].as_str(),state["problema_detalhe"].as_str()),(Some("headless_processo_caiu"),Some("Error: not logged in\nrc=3")));
    assert_eq!(persisted_problem(&effects),Some(json!(["headless_processo_caiu","Error: not logged in\nrc=3"])),"o problema vai ao arquivo da sessão");
    let mut next = ClaudeEngine::new(json!({"name":"session","session_id":"sid","initialized":true,
        "problema":["headless_processo_caiu","Error: not logged in\nrc=3"]}),2,clock(20.0));
    assert_eq!(next.view()["public_state"]["problema"],"headless_processo_caiu","a vida seguinte ainda mostra a queda");
    let effects = line(&mut next,json!({"type":"result","subtype":"success","is_error":false}),21.0);
    assert!(next.view()["public_state"]["problema"].is_null());
    assert_eq!(persisted_problem(&effects),Some(Value::Null),"o turno bom limpa o arquivo da sessão");
}

/// O Claude que morre sem login avisa o vigia da troca de conta. Com o Code Mode ele cai já na partida, com a linha
/// da política da organização, que ele só lê logado.
#[test]
fn a_crash_without_login_asks_the_account_watcher() {
    let refusals = |effects:&[Effect]| effects.iter().filter_map(|e|match e { Effect::AuthFailed { code } => Some(code.clone()),_=>None }).collect::<Vec<_>>();
    let exit = |stderr:&str,rc:i64| {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
        line(&mut engine,json!({"type":"cano_stderr","linha":stderr}),11.0);
        refusals(&line(&mut engine,json!({"type":"cano_saiu","rc":rc}),12.0))
    };
    let code_mode = "Failed to resume session: This session is in Code Mode (experimental), which isn't available right now: Claude Code couldn't read your organization's settings or policy (starting Claude Code again may help).";
    assert_eq!(exit("Not logged in · Please run /login",1),vec!["authentication_failed".to_owned()]);
    assert_eq!(exit(code_mode,1),vec![hangar_claude_engine::POLICY_UNREAD.to_owned()],"a política ilegível pode ser a rede: o servidor confere o login do disco");
    assert!(exit("Error: ENOENT: no such file or directory",1).is_empty(),"queda sem sinal de login não troca de conta");
    assert!(exit("Not logged in · Please run /login",0).is_empty(),"saída limpa não é queda");
}

/// Só a queda do próprio processo, com linhas depois do último turno bom e sem aviso anterior nesta vida, avisa o vigia.
#[test]
fn a_crash_reports_the_login_only_once_and_only_for_fresh_lines() {
    let refusals = |effects:&[Effect]| effects.iter().filter(|e|matches!(e,Effect::AuthFailed { .. })).count();
    let fresh = || engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let login = json!({"type":"cano_stderr","linha":"OAuth token has expired. Please obtain a new token or refresh your existing token."});

    let mut asked = fresh();
    line(&mut asked,login.clone(),11.0);
    assert_eq!(refusals(&line(&mut asked,json!({"type":"cano_saiu","rc":-9,"asked":true}),12.0)),0,"parada pedida pelo Hangar");

    let mut twice = fresh();
    assert_eq!(refusals(&line(&mut twice,json!({"type":"result","subtype":"success","is_error":true,"api_error_status":401}),11.0)),1);
    line(&mut twice,login.clone(),12.0);
    assert_eq!(refusals(&line(&mut twice,json!({"type":"cano_saiu","rc":1}),13.0)),0,"o turno já avisou esta vida");

    let mut stale = fresh();
    line(&mut stale,login,11.0);
    line(&mut stale,json!({"type":"result","subtype":"success","is_error":false}),12.0);
    assert_eq!(refusals(&line(&mut stale,json!({"type":"cano_saiu","rc":-9}),13.0)),0,"linha de antes do turno bom");

    let mut relogged = fresh();
    line(&mut relogged,json!({"type":"result","subtype":"success","is_error":true,"api_error_status":401}),11.0);
    line(&mut relogged,json!({"type":"result","subtype":"success","is_error":false}),12.0);
    line(&mut relogged,json!({"type":"cano_stderr","linha":"Not logged in · Please run /login"}),13.0);
    assert_eq!(refusals(&line(&mut relogged,json!({"type":"cano_saiu","rc":1}),14.0)),1,"depois de um turno bom a queda volta a avisar");
}

/// A abertura que não acha o Claude, morto logo na partida, lê a recusa do stderr guardado pelo cano.
#[test]
fn the_crash_tail_tells_the_login_refusal() {
    let tail = |lines:&[&str]| lines.iter().map(|line|(*line).to_owned()).collect::<Vec<_>>();
    assert_eq!(hangar_claude_engine::crash_refusal(&tail(&["aviso","Not logged in · Please run /login"])),Some("authentication_failed"));
    assert_eq!(hangar_claude_engine::crash_refusal(&tail(&["Claude Code couldn't read your organization's settings or policy"])),
        Some(hangar_claude_engine::POLICY_UNREAD));
    assert_eq!(hangar_claude_engine::crash_refusal(&tail(&["Error: ENOENT: no such file or directory"])),None);
}

#[test]
fn clean_exit_is_not_a_crash() {
    for rc in [0,-15] {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
        let effects = line(&mut engine,json!({"type":"cano_saiu","rc":rc}),12.0);
        let state = engine.view()["public_state"].clone();
        assert_eq!(state["state"],"idle","rc={rc}: {state}");
        assert!(state["problema"].is_null() && persisted_problem(&effects).is_none(),"rc={rc} não é queda: {state}");
    }
}

#[test]
fn kill_or_exit_mid_turn_is_a_crash_and_lost_connection_is_visible() {
    // SIGKILL (OOM, kill -9) e qualquer saída no meio do turno cortam o trabalho: é queda, com o problema.
    for (rc,working) in [(-9,false),(0,true),(-15,true)] {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
        if working { line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),11.0); }
        let effects = line(&mut engine,json!({"type":"cano_saiu","rc":rc}),12.0);
        let state = engine.view()["public_state"].clone();
        assert_eq!((state["problema"].as_str(),state["problema_detalhe"].as_str()),(Some("headless_processo_caiu"),Some(format!("rc={rc}").as_str())),
            "rc={rc} working={working}: {state}");
        assert!(persisted_problem(&effects).is_some());
    }
    // Sem código de saída: o ator só entrega isto quando o cano morreu (com ele vivo, religa calado). É
    // queda como as outras, gravada no arquivo da sessão.
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let effects = line(&mut engine,json!({"type":"cano_saiu","rc":null}),12.0);
    let state = engine.view()["public_state"].clone();
    assert_eq!((state["problema"].as_str(),state["problema_detalhe"].as_str()),(Some("headless_processo_caiu"),Some("cano_closed sem código de saída")),"{state}");
    assert_eq!(persisted_problem(&effects),Some(json!(["headless_processo_caiu","cano_closed sem código de saída"])));
}

#[test]
fn an_answer_made_while_the_socket_was_down_is_not_written_after_reattach_and_can_be_repeated() {
    // A resposta escrita com o socket fora nunca saiu: na religação ela volta como não escrita (a pessoa
    // repete), nunca incerta, e o cartão do retrato é o mesmo.
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    identified(&mut engine);
    let request = json!({"type":"control_request","request_id":7,"request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}});
    line(&mut engine,request.clone(),10.0);
    let shown = shown_id(&engine).unwrap();
    engine.transport_lost(&Default::default());
    let effects = engine.command(command(OperationKind::Select,json!({"option":1,"interaction_id":shown})),clock(11.0)).unwrap();
    assert_eq!(writes(&effects).len(),1);
    let mut snapshot = cano_snapshot_json();
    snapshot["pendentes"] = json!([request.to_string()]);
    let effects = engine.reattach(CanoSnapshot::parse(snapshot).unwrap()).unwrap();
    let answer = replies(&effects).into_iter().find(|(id,_,_)|id == "op-1").expect("a resposta tem desfecho na religação");
    assert_eq!((answer.1,answer.2["write_outcome"].clone()),(Disposition::Rejected,json!("not_written")),"{answer:?}");
    assert_eq!(shown_id(&engine).as_deref(),Some(shown.as_str()),"o mesmo cartão segue aberto");
    let again = engine.command(RuntimeCommand { operation_id:"op-2".into(),kind:OperationKind::Select,
        payload:json!({"option":1,"interaction_id":shown}) },clock(12.0)).unwrap();
    assert_eq!(writes(&again)[0]["response"]["request_id"],7,"a pessoa responde de novo com o mesmo ID");
}

#[test]
fn process_exit_fails_pending_mods_calls() {
    let mut engine = attached();
    line(&mut engine,json!({"type":"system","subtype":"ui_panes","panes":[{"id":"p","title":"P","plugin":"m"}],"shown_id":"p","focused_id":null,"focus_requested_id":null}),12.0);
    engine.mods_call(5,ModsCall::Show { site:"p".into() },7.0,clock(12.0)).unwrap();
    let effects = line(&mut engine,json!({"type":"cano_saiu","rc":1}),13.0);
    assert!(effects.iter().any(|e|matches!(e,Effect::Surface { effect:SurfaceEffect::Reply { token:5,result:Err(error) } } if error.code == "erro_mod_clique_sem_resposta")));
    assert!(effects.iter().any(|e|matches!(e,Effect::Surface { effect:SurfaceEffect::Publish { data } } if data["panes"] == json!([]))));
}

#[test]
fn turn_start_redraws_the_band_with_is_working() {
    let mut engine = attached();
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),12.0);
    let effects = engine.apply(EngineInput::Tick,clock(12.2)).unwrap();
    let band = surface_writes(&effects).into_iter().find(|frame|frame["request"]["component"] == "AbovePrompt").expect("faixa pedida de novo");
    assert_eq!(band["request"]["props"]["isWorking"],true);
}

#[test]
fn conversation_reset_redraws_the_band_without_is_working() {
    let mut engine = attached();
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),12.0);
    let effects = engine.apply(EngineInput::Tick,clock(12.2)).unwrap();
    let working = surface_writes(&effects).into_iter().find(|frame|frame["request"]["component"] == "AbovePrompt").unwrap();
    line(&mut engine,json!({"type":"control_response","response":{"subtype":"success","request_id":working["request_id"],
        "response":{"tree":{"type":"Text"},"hooked":true}}}),12.3);
    line(&mut engine,json!({"type":"conversation_reset"}),12.4);
    assert_eq!(engine.view()["in_progress"],false);
    let effects = engine.apply(EngineInput::Tick,clock(12.6)).unwrap();
    let band = surface_writes(&effects).into_iter().find(|frame|frame["request"]["component"] == "AbovePrompt").expect("faixa pedida de novo");
    assert_eq!(band["request"]["props"]["isWorking"],false);
}

#[test]
fn surface_deadline_enters_the_engine_clock() {
    // Sem o prazo da superfície no relógio, o ator não acordaria para ligar de novo.
    let mut engine = surface_engine(json!({"name":"session","initialized":true}));
    engine.hydrate(snapshot()).unwrap();
    // Primeiro vence o carimbo de recarga (20); passado ele, o próximo é o prazo da ligação (10 + 15).
    assert_eq!(engine.next_deadline(),Some(20.0));
    engine.apply(EngineInput::Tick,clock(20.0)).unwrap();
    assert_eq!(engine.next_deadline(),Some(25.0),"prazo da ligação no relógio do motor");
    let effects = engine.apply(EngineInput::Tick,clock(25.0)).unwrap();
    assert!(surface_writes(&effects).is_empty(),"ligação vencida espera 1 s antes de tentar de novo");
    assert!(engine.next_deadline().is_some_and(|deadline|deadline <= 26.0 + 1e-9),"a nova tentativa entra no relógio");
    let effects = engine.apply(EngineInput::Tick,clock(26.0)).unwrap();
    assert_eq!(surface_writes(&effects)[0]["request"]["subtype"],"ui_attach");
}

#[test]
fn turn_already_running_when_the_engine_opens_is_working_until_result() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    assert_eq!(engine.view()["deliverable"],true);
    for (index,event) in [
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"meio"}}}),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}),
        json!({"type":"tool_progress","tool_use_id":"t1"}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}),
    ].into_iter().enumerate() {
        line(&mut engine,event,11.0+index as f64);
        assert_eq!(engine.view()["public_state"]["state"],"working","evento {index}");
        assert_eq!(engine.view()["deliverable"],false,"evento {index}");
    }
    line(&mut engine,json!({"type":"result","subtype":"success"}),20.0);
    assert_eq!(engine.view()["public_state"]["state"],"idle");
    assert_eq!(engine.view()["deliverable"],true);
}

#[test]
fn current_tool_follows_the_open_call_and_leaves_the_label_alone() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"TOKEN=abc cargo test -p x"}}]}}),11.0);
    let view = engine.view();
    assert_eq!(view["public_state"]["state"],"working");
    assert_eq!(view["current_tool"],json!({"family":"run","name":"Bash","target":"cargo test"}));
    assert!(view["public_state"]["label"].as_str().unwrap().starts_with("Bash: TOKEN=abc cargo test -p x"),"rótulo de sempre");
    assert!(view["public_state"].get("current_tool").is_none(),"fora do estado do chat");
    line(&mut engine,json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}),12.0);
    assert!(engine.view()["current_tool"].is_null(),"resultado chegou");
    line(&mut engine,json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"/a/app.rs"}}]}}),13.0);
    assert_eq!(engine.view()["current_tool"]["target"],"app.rs");
    line(&mut engine,json!({"type":"result","subtype":"success"}),14.0);
    assert!(engine.view()["current_tool"].is_null(),"turno acabou");
}

/// Ferramenta do servidor (`server_tool_use`) não tem `tool_result` do usuário: o texto que vem depois a encerra.
#[test]
fn current_tool_of_a_server_tool_ends_when_the_text_starts() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let stream = |event:Value| json!({"type":"stream_event","parent_tool_use_id":null,"event":event});
    line(&mut engine,stream(json!({"type":"message_start","message":{}})),11.0);
    line(&mut engine,stream(json!({"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"s1","name":"web_search"}})),11.1);
    assert_eq!(engine.view()["current_tool"]["family"],"web");
    line(&mut engine,stream(json!({"type":"content_block_stop","index":0})),11.2);
    line(&mut engine,stream(json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}})),11.3);
    assert!(engine.view()["current_tool"].is_null(),"o texto encerra a ferramenta do servidor");
}

#[test]
fn events_outside_a_turn_do_not_open_one() {
    for event in [
        json!({"type":"system","subtype":"init","session_id":"sid","model":"m"}),
        json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}),
        json!({"type":"keep_alive"}),
        json!({"type":"assistant","local_command_source":"cost","message":{"content":[{"type":"text","text":"Total cost: $0"}]}}),
        json!({"type":"user","message":{"content":"<local-command-stdout>ok</local-command-stdout>"}}),
        json!({"type":"stream_event","parent_tool_use_id":"t9","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"sub"}}}),
    ] {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
        line(&mut engine,event.clone(),11.0);
        assert_eq!(engine.view()["in_progress"],false,"{event}");
        assert_eq!(engine.view()["deliverable"],true,"{event}");
    }
}

fn usage_limits(effects:&[Effect]) -> Vec<UsageLimit> {
    effects.iter().filter_map(|e|match e { Effect::UsageLimit { limit }=>Some(limit.clone()),_=>None }).collect()
}

fn feed(engine:&mut ClaudeEngine,lines:&str,seconds:f64) -> Vec<Effect> {
    lines.lines().flat_map(|l|line(engine,serde_json::from_str(l).unwrap(),seconds)).collect()
}

#[test]
fn usage_limit_ends_the_turn_with_its_window_and_reset() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let effects = feed(&mut engine,include_str!("fixtures/claude_stream_five_hour.jsonl"),11.0);
    assert_eq!(usage_limits(&effects),vec![UsageLimit { window:"five_hour".into(),resets_at:Some(1791577800.0) }]);
}

#[test]
fn throttle_and_other_turn_errors_are_not_a_usage_limit() {
    for lines in [
        // `error:"rate_limit"` sem `usage_limit_reached` nem cota recusada: aperto temporário do servidor.
        concat!(r#"{"type":"assistant","error":"rate_limit","is_api_error_message":true,"api_error_status":429,"message":{"model":"<synthetic>","content":[{"type":"text","text":"API Error: rate limited"}]}}"#,"\n",
                r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"result":"API Error: rate limited"}"#),
        r#"{"type":"result","subtype":"error_max_turns","is_error":true,"result":"limite"}"#,
    ] {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
        let effects = feed(&mut engine,lines,11.0);
        assert!(usage_limits(&effects).is_empty(),"{lines}");
    }
}

#[test]
fn old_cli_rate_limit_counts_only_with_a_current_rejected_quota() {
    let reset = 1_800_000_000.0 + 3600.0;
    for (reset,expected) in [(reset,true),(1_700_000_000.0,false)] {
        let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
        let lines = format!("{}\n{}\n{}",
            json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":reset,"rateLimitType":"seven_day"}}),
            json!({"type":"assistant","error":"rate_limit","message":{"model":"<synthetic>","content":[{"type":"text","text":"You've hit your weekly limit"}]}}),
            json!({"type":"result","subtype":"success","is_error":true,"result":"You've hit your weekly limit"}));
        let found = usage_limits(&feed(&mut engine,&lines,11.0));
        assert_eq!(found.len() == 1,expected,"reset={reset}: {found:?}");
        if expected { assert_eq!(found[0],UsageLimit { window:"seven_day".into(),resets_at:Some(reset) }); }
    }
    // CLI de hoje com outro `api_error`: a cota recusada que sobrou não transforma o erro em limite.
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let lines = format!("{}\n{}\n{}",
        json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":reset,"rateLimitType":"seven_day"}}),
        json!({"type":"assistant","error":"rate_limit","api_error":"overloaded","message":{"model":"<synthetic>","content":[]}}),
        json!({"type":"result","subtype":"success","is_error":true,"api_error":"overloaded","result":"overloaded"}));
    assert!(usage_limits(&feed(&mut engine,&lines,11.0)).is_empty());
}

/// A abertura que sobe e responde o `initialize` limpa a queda gravada da vida anterior, na tela e
/// no arquivo da sessão, como o `open_succeeded` do Python; não espera o primeiro turno.
#[test]
fn a_good_open_clears_the_persisted_problem() {
    let mut engine = ClaudeEngine::new(json!({"name":"session","session_id":"sid",
        "problema":["headless_processo_caiu","Error: not logged in\nrc=3"]}),2,clock(20.0));
    let effects = engine.start_initialize("init".into()).unwrap();
    let request_id = writes(&effects)[0]["request_id"].clone();
    let effects = line(&mut engine,json!({"type":"control_response","response":{"request_id":request_id,"subtype":"success","response":{"commands":[]}}}),21.0);
    assert!(engine.view()["public_state"]["problema"].is_null(),"{}",engine.view()["public_state"]);
    assert_eq!(persisted_problem(&effects),Some(Value::Null),"o arquivo da sessão perde a queda antiga");
}

// ---- avisos que a CLI manda e a tela precisa mostrar (formatos em docs/decisoes/harnesses.md) ----

const FIXTURE_SID:&str = "00000000-0000-4000-8000-000000000001";

fn fixture(name:&str) -> Vec<Value> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude_events").join(name);
    std::fs::read_to_string(path).unwrap().lines().map(|row|serde_json::from_str(row).unwrap()).collect()
}
fn notice_engine() -> ClaudeEngine { engine(json!({"name":"session","session_id":FIXTURE_SID,"initialized":true})) }
fn turn_engine() -> ClaudeEngine {
    let mut engine = notice_engine();
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),9.0);
    engine
}
fn diary(effects:&[Effect]) -> Vec<String> {
    effects.iter().filter_map(|effect|match effect {
        Effect::Policy { kind,payload,.. } if kind == "unknown_private" => payload["kind"].as_str().map(str::to_owned),
        _ => None,
    }).collect()
}

#[test]
fn notice_init_mcp_failed_once_per_process() {
    let init = fixture("init.jsonl").remove(0);
    let mut engine = notice_engine();
    assert_eq!(notes(&line(&mut engine,init.clone(),11.0)),vec!["⚙️ Servidor MCP que não subiu: `quebrado`".to_owned()]);
    assert!(notes(&line(&mut engine,init.clone(),12.0)).is_empty(),"o mesmo processo não repete a nota");
    let mut relaunched = notice_engine();
    assert_eq!(notes(&line(&mut relaunched,init,13.0)).len(),1,"processo novo mostra de novo");
}

#[test]
fn notice_init_plugin_error() {
    let init = fixture("init.jsonl").remove(1);
    let shown = notes(&line(&mut notice_engine(),init,11.0));
    assert_eq!(shown.len(),1,"{shown:?}");
    assert!(shown[0].starts_with("⚙️ O plugin `inline[0]` não carregou: Failed to load plugin"),"{shown:?}");
    assert!(shown[0].chars().count() <= 360,"mensagem longa da CLI é cortada: {shown:?}");
}

#[test]
fn notice_init_clean_is_silent() {
    let effects = line(&mut notice_engine(),json!({"type":"system","subtype":"init","session_id":FIXTURE_SID,
        "mcp_servers":[{"name":"ok","status":"connected"},{"name":"docs","status":"pending"},{"name":"off","status":"disabled"}]}),11.0);
    assert!(notes(&effects).is_empty());
}

#[test]
fn notice_init_needs_auth() {
    let effects = line(&mut notice_engine(),json!({"type":"system","subtype":"init","session_id":FIXTURE_SID,
        "mcp_servers":[{"name":"github","status":"needs-auth"}]}),11.0);
    assert_eq!(notes(&effects),vec!["⚙️ Servidor MCP que precisa de login: `github`".to_owned()]);
}

#[test]
fn notice_init_many_servers_are_one_note() {
    let mut servers:Vec<Value> = (1..=8).map(|n|json!({"name":format!("plugin:x:falho{n}"),"status":"failed"})).collect();
    servers.push(json!({"name":"meu","status":"failed","source":"project"}));
    servers.extend((1..=3).map(|n|json!({"name":format!("login{n}"),"status":"needs-auth"})));
    let effects = line(&mut notice_engine(),json!({"type":"system","subtype":"init","session_id":FIXTURE_SID,"mcp_servers":servers}),11.0);
    assert_eq!(notes(&effects),vec!["⚙️ Servidores MCP que não subiram: `meu`, `plugin:x:falho1`, `plugin:x:falho2`, `plugin:x:falho3`, `plugin:x:falho4` e mais 4\n\
        Servidores MCP que precisam de login: `login1`, `login2`, `login3`".to_owned()]);
}

#[test]
fn notice_init_hydrate_does_not_repeat() {
    let mut snapshot = cano_snapshot_json();
    snapshot["init"] = json!(fixture("init.jsonl").remove(0).to_string());
    let mut adopted = notice_engine();
    let effects = adopted.hydrate(CanoSnapshot::parse(snapshot).unwrap()).unwrap();
    assert!(notes(&effects).is_empty(),"Rust reiniciado adota o mesmo processo: a nota já está na conversa");
    assert!(notes(&line(&mut adopted,fixture("init.jsonl").remove(0),12.0)).is_empty());
}

#[test]
fn notice_unhandled_system_goes_to_diary() {
    let mut engine = notice_engine();
    let effects = line(&mut engine,json!({"type":"system","subtype":"informational","content":"x","level":"info"}),11.0);
    assert_eq!(diary(&effects),vec!["system/informational".to_owned()]);
    let effects = line(&mut engine,json!({"type":"system","subtype":"hook_progress","hook_id":"h","hook_name":"Stop","hook_event":"Stop",
        "stdout":"","stderr":"","output":""}),12.0);
    assert!(diary(&effects).is_empty() && notes(&effects).is_empty());
}

fn shown_label(engine:&ClaudeEngine) -> String { engine.view()["public_state"]["label"].as_str().unwrap_or("").to_owned() }

#[test]
fn notice_api_retry_label_until_stream() {
    let retries = fixture("api_retry.jsonl");
    let mut engine = turn_engine();
    let effects = line(&mut engine,retries[0].clone(),11.0);
    assert!(shown_label(&engine).starts_with("Nova tentativa 1 de 2 em 1 s · erro 529"),"{}",shown_label(&engine));
    assert!(notes(&effects).is_empty() && diary(&effects) == vec!["claude_api_retry".to_owned()]);
    line(&mut engine,retries[1].clone(),12.0);
    assert!(shown_label(&engine).starts_with("Nova tentativa 2 de 2 em 2 s · erro 529"),"{}",shown_label(&engine));
    let effects = line(&mut engine,json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start","message":{}}}),13.0);
    assert!(!shown_label(&engine).contains("Nova tentativa"),"a resposta voltou: {}",shown_label(&engine));
    assert!(effects.iter().any(|effect|matches!(effect,Effect::StateChanged)));

    line(&mut engine,retries[0].clone(),14.0);
    let effects = line(&mut engine,json!({"type":"stream_event","parent_tool_use_id":"toolu_sub","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}}}),15.0);
    assert!(!shown_label(&engine).contains("Nova tentativa"),"o retry do subagente também passa: {}",shown_label(&engine));
    assert!(effects.iter().any(|effect|matches!(effect,Effect::StateChanged)),"sem desenho novo o rótulo fica preso na tela");

    line(&mut engine,retries[0].clone(),16.0);
    line(&mut engine,turn_end("completed",false),17.0);
    assert!(!shown_label(&engine).contains("Nova tentativa"));
}

#[test]
fn notice_api_retry_without_status() {
    let mut engine = turn_engine();
    line(&mut engine,fixture("api_retry.jsonl").remove(2),11.0);
    assert!(shown_label(&engine).starts_with("Nova tentativa 1 de 1 em 1 s · sem resposta da API"),"{}",shown_label(&engine));
}

#[test]
fn notice_api_retry_of_an_idle_session_shows_no_label() {
    let mut engine = notice_engine();
    line(&mut engine,fixture("api_retry.jsonl").remove(0),11.0);
    assert!(!shown_label(&engine).contains("Nova tentativa"),"chamada de fundo: {}",shown_label(&engine));
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),12.0);
    assert!(!shown_label(&engine).contains("Nova tentativa"),"o turno seguinte não herda: {}",shown_label(&engine));
}

#[test]
fn notice_hook_started_while_idle_shows_no_label() {
    let mut engine = notice_engine();
    line(&mut engine,json!({"type":"system","subtype":"hook_started","hook_id":"n","hook_name":"Notification","hook_event":"Notification"}),10.0);
    tick(&mut engine,14.0);
    assert!(!shown_label(&engine).contains("Rodando hook"),"hook assíncrono sem resposta: {}",shown_label(&engine));
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),15.0);
    assert!(!shown_label(&engine).contains("Rodando hook"),"o turno seguinte não herda: {}",shown_label(&engine));
}

fn hook_notes(effects:&[Effect]) -> Vec<(String,Value)> {
    effects.iter().filter_map(|effect|match effect {
        Effect::Policy { kind,payload,.. } if kind == "local_output" => Some((payload["text"].as_str().unwrap_or("").to_owned(),payload["notice"].clone())),
        _ => None,
    }).collect()
}
fn tick(engine:&mut ClaudeEngine,seconds:f64) -> Vec<Effect> { engine.apply(EngineInput::Tick,clock(seconds)).unwrap() }

#[test]
fn notice_hook_slow_label_after_three_seconds() {
    let hooks = fixture("hooks.jsonl");
    let mut engine = turn_engine();
    let effects = line(&mut engine,hooks[2].clone(),10.0);
    assert!(!shown_label(&engine).contains("Rodando hook"));
    assert!(!effects.iter().any(|effect|matches!(effect,Effect::StateChanged)),"hook que começou não muda a tela");
    // Com turno aberto o relógio do turno também tem prazo: o do hook se prova pelo rótulo antes e depois dos 3 s.
    tick(&mut engine,12.9);
    assert!(!shown_label(&engine).contains("Rodando hook"),"{}",shown_label(&engine));
    let effects = tick(&mut engine,13.1);
    assert!(effects.iter().any(|effect|matches!(effect,Effect::StateChanged)));
    assert!(shown_label(&engine).starts_with("Rodando hook PreToolUse:Bash…"),"{}",shown_label(&engine));
    assert!(engine.next_deadline().is_some_and(|deadline|deadline > 13.1),"prazo vencido não volta: {:?}",engine.next_deadline());
    line(&mut engine,hooks[3].clone(),14.0);
    assert!(!shown_label(&engine).contains("Rodando hook"));

    line(&mut engine,hooks[0].clone(),20.0);
    let effects = line(&mut engine,hooks[1].clone(),20.5);
    assert!(notes(&effects).is_empty() && !shown_label(&engine).contains("Rodando hook"),"hook rápido não aparece");
}

#[test]
fn notice_hook_failure_is_one_note_per_process_with_the_total() {
    let hooks = fixture("hooks.jsonl");
    let mut engine = turn_engine();
    line(&mut engine,hooks[4].clone(),10.0);
    let effects = line(&mut engine,hooks[5].clone(),10.2);
    let first = hook_notes(&effects);
    assert_eq!(first,vec![("Hook falhou — PostToolUse:Bash: falhou-de-proposito".to_owned(),json!("hook_failed"))]);
    let row = note_rows(&effects).remove(0);
    for at in [11.0,12.0] {
        line(&mut engine,hooks[4].clone(),at);
        assert!(notes(&line(&mut engine,hooks[5].clone(),at+0.2)).is_empty(),"repetição só soma");
    }
    // Outro hook com o mesmo nome (`PostToolUse:Bash`) passando não fecha a soma do que falha.
    let mut passed = hooks[5].clone();
    passed["hook_id"] = json!("outro"); passed["outcome"] = json!("success"); passed["exit_code"] = json!(0);
    passed["stderr"] = json!(""); passed["output"] = json!("");
    assert!(notes(&line(&mut engine,passed,13.2)).is_empty());
    line(&mut engine,hooks[4].clone(),14.0);
    assert!(notes(&line(&mut engine,hooks[5].clone(),14.2)).is_empty());
    let effects = line(&mut engine,turn_end("completed",false),16.0);
    assert_eq!(notes(&effects),vec!["Hook falhou — PostToolUse:Bash: falhou-de-proposito (falhou 4 vezes)".to_owned()]);
    assert_eq!(note_rows(&effects),vec![row.clone()],"o total regrava a linha da primeira nota");

    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),17.0);
    line(&mut engine,hooks[4].clone(),17.1);
    assert!(notes(&line(&mut engine,hooks[5].clone(),17.2)).is_empty(),"turno novo não avisa de novo");
    let effects = line(&mut engine,turn_end("completed",false),18.0);
    assert_eq!(notes(&effects),vec!["Hook falhou — PostToolUse:Bash: falhou-de-proposito (falhou 5 vezes)".to_owned()]);
    assert_eq!(note_rows(&effects),vec![row]);
    assert!(notes(&line(&mut engine,turn_end("completed",false),19.0)).is_empty(),"sem falha nova o total não é regravado");
}

fn note_meta(effects:&[Effect]) -> Vec<Value> {
    effects.iter().filter_map(|effect|match effect {
        Effect::Policy { kind,payload,.. } if kind == "local_output" => Some(payload["meta"].clone()),
        _ => None,
    }).collect()
}

#[test]
fn notice_meta_on_hook_failure() {
    let hooks = fixture("hooks.jsonl");
    let mut engine = turn_engine();
    line(&mut engine,hooks[4].clone(),10.0);
    assert_eq!(note_meta(&line(&mut engine,hooks[5].clone(),10.2)),vec![json!({"key":"hook:PostToolUse:Bash","subject":"PostToolUse:Bash","action":"fix_hook"})]);
    for at in [11.0,12.0,13.0] {
        line(&mut engine,hooks[4].clone(),at);
        line(&mut engine,hooks[5].clone(),at+0.2);
    }
    let effects = line(&mut engine,turn_end("completed",false),16.0);
    assert_eq!(note_meta(&effects),vec![json!({"key":"hook:PostToolUse:Bash","subject":"PostToolUse:Bash","count":4,"action":"fix_hook"})]);
}

#[test]
fn notice_hook_from_a_missing_plugin_folder_offers_reinstall() {
    let missing = std::env::temp_dir().join(format!("hangar-no-plugin-{}",std::process::id())).join(".claude/plugins/cache/mk/pl/1.0");
    let failure = json!({"type":"system","subtype":"hook_response","hook_id":"s","hook_name":"SessionStart:compact",
        "hook_event":"SessionStart","stderr":format!("/bin/sh: 1: {}/hooks/run.sh: not found",missing.display()),"outcome":"error","exit_code":127});
    let meta = note_meta(&line(&mut notice_engine(),failure,10.0)).remove(0);
    assert_eq!((meta["action"].as_str(),meta["plugin"].as_str()),(Some("reinstall_plugin"),Some("pl@mk")));
}

#[test]
fn notice_init_marketplace_plugin_error_is_its_own_note_with_reinstall() {
    let init = json!({"type":"system","subtype":"init","session_id":FIXTURE_SID,"mcp_servers":[{"name":"quebrado","status":"failed"}],
        "plugin_errors":[{"plugin":"pl@mk","type":"generic-error","message":"pasta sumiu"},
                         {"plugin":"inline[0]","type":"generic-error","message":"manifesto quebrado"}]});
    let effects = line(&mut notice_engine(),init,11.0);
    assert_eq!(notes(&effects),vec![
        "⚙️ Servidor MCP que não subiu: `quebrado`\nO plugin `inline[0]` não carregou: manifesto quebrado".to_owned(),
        "⚙️ O plugin `pl@mk` não carregou: pasta sumiu".to_owned()]);
    let metas = note_meta(&effects);
    assert!(metas[0]["key"].as_str().unwrap().starts_with("note:startup:") && metas[0].get("action").is_none(),"{metas:?}");
    assert_eq!(metas[1],json!({"key":"note:plugin:pl@mk","action":"reinstall_plugin","plugin":"pl@mk"}));
}

#[test]
fn notice_meta_on_cli_notes() {
    let startup_key = |name:&str| {
        let init = json!({"type":"system","subtype":"init","session_id":FIXTURE_SID,"mcp_servers":[{"name":name,"status":"needs-auth"}]});
        note_meta(&line(&mut notice_engine(),init,11.0)).remove(0)["key"].as_str().unwrap().to_owned()
    };
    let (one,other) = (startup_key("github"),startup_key("slack"));
    assert!(one.starts_with("note:startup:") && other.starts_with("note:startup:") && one != other,"{one} × {other}");
    assert_eq!(one,startup_key("github"),"o mesmo conjunto de servidores dá a mesma chave");

    let mut engine = notice_engine();
    let update = system("notification",json!({"key":"update","text":"Nova versão disponível","priority":"high"}));
    assert_eq!(note_meta(&line(&mut engine,update,11.0)),vec![json!({"key":"note:notification:update"})]);
    // Bloqueio real não tem chave: os clientes não oferecem "Ignorar".
    assert_eq!(note_meta(&line(&mut engine,turn_end("blocking_limit",true),12.0)),vec![json!({})]);
    let refusal = system("model_refusal_no_fallback",json!({"original_model":"claude-opus-5-5","request_id":null,
        "api_refusal_explanation":"pedido fora da política","content":"x"}));
    assert_eq!(note_meta(&line(&mut engine,refusal,13.0)),vec![json!({})]);
}

fn note_rows(effects:&[Effect]) -> Vec<String> {
    effects.iter().filter_map(|effect|match effect {
        Effect::Policy { kind,payload,.. } if kind == "local_output" => payload["entry_id"].as_str().map(str::to_owned),
        _ => None,
    }).collect()
}

#[test]
fn notice_hook_failure_with_changing_message_is_one_note() {
    let mut engine = turn_engine();
    let mut shown = Vec::new();
    for at in 0..3 {
        shown.extend(notes(&line(&mut engine,json!({"type":"system","subtype":"hook_response","hook_id":format!("h{at}"),
            "hook_name":"PostToolUse:Edit","hook_event":"PostToolUse","stderr":format!("lint falhou em arquivo{at}.rs"),
            "outcome":"error","exit_code":1}),11.0+at as f64)));
    }
    assert_eq!(shown,vec!["Hook falhou — PostToolUse:Edit: lint falhou em arquivo0.rs".to_owned()]);
    let effects = line(&mut engine,turn_end("completed",false),20.0);
    assert_eq!(notes(&effects),vec!["Hook falhou — PostToolUse:Edit: lint falhou em arquivo0.rs (falhou 3 vezes)".to_owned()]);
}

/// O caso do `SessionStart:compact` que falha a cada compactação: uma linha só, com o total.
#[test]
fn notice_hook_failure_outside_a_turn_rewrites_the_same_note() {
    let mut engine = notice_engine();
    let failure = json!({"type":"system","subtype":"hook_response","hook_id":"s","hook_name":"SessionStart:compact",
        "hook_event":"SessionStart","stderr":"sem rede","outcome":"error","exit_code":1});
    let first = line(&mut engine,failure.clone(),10.0);
    assert_eq!(notes(&first),vec!["Hook falhou — SessionStart:compact: sem rede".to_owned()]);
    let second = line(&mut engine,failure.clone(),11.0);
    assert_eq!(notes(&second),vec!["Hook falhou — SessionStart:compact: sem rede (falhou 2 vezes)".to_owned()]);
    assert_eq!(note_rows(&second),note_rows(&first),"sem turno o total sai na hora, na mesma linha");
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),12.0);
    assert!(notes(&line(&mut engine,turn_end("completed",false),13.0)).is_empty(),"nada pendente no fim do turno");
    line(&mut engine,json!({"type":"conversation_reset"}),14.0);
    let again = line(&mut engine,failure,15.0);
    assert_eq!(notes(&again),vec!["Hook falhou — SessionStart:compact: sem rede".to_owned()],"conversa nova avisa de novo");
    assert_ne!(note_rows(&again),note_rows(&first));
}

#[test]
fn notice_hook_block_reaches_the_person_when_the_model_would_not_see_it() {
    let mut engine = turn_engine();
    let block = |name:&str,id:&str| json!({"type":"system","subtype":"hook_response","hook_id":id,"hook_name":name,
        "hook_event":name.split(':').next().unwrap(),"stderr":"prompt recusado pela regra","outcome":"error","exit_code":2});
    let blocked = line(&mut engine,block("SessionStart:startup","u"),10.0);
    assert_eq!(notes(&blocked),vec!["Hook falhou — SessionStart:startup: prompt recusado pela regra".to_owned()]);
    assert_eq!(note_meta(&blocked),vec![json!({"subject":"SessionStart:startup","action":"fix_hook"})],"bloqueio não tem chave de ignorar");
    assert!(notes(&line(&mut engine,block("UserPromptSubmit","b"),10.5)).is_empty(),"o prompt barrado já é bolha retida");
    assert!(notes(&line(&mut engine,block("PreToolUse:Bash","p"),11.0)).is_empty(),"o motivo vai ao modelo pelo tool_result");
    assert!(notes(&line(&mut engine,block("Stop","s"),12.0)).is_empty(),"o motivo vai ao modelo, que segue o turno");
}

#[test]
fn notice_hook_failure_without_message() {
    let mut engine = notice_engine();
    let effects = line(&mut engine,json!({"type":"system","subtype":"hook_response","hook_id":"h","hook_name":"Stop",
        "hook_event":"Stop","stdout":"","stderr":"","output":"","outcome":"error"}),11.0);
    assert_eq!(notes(&effects),vec!["Hook falhou — Stop: sem mensagem de erro".to_owned()]);
}

#[test]
fn notice_turn_end_from_transcript_clears_labels() {
    let hooks = fixture("hooks.jsonl");
    let mut engine = turn_engine();
    line(&mut engine,fixture("api_retry.jsonl").remove(0),10.0);
    line(&mut engine,hooks[4].clone(),10.0); line(&mut engine,hooks[5].clone(),10.1);
    line(&mut engine,hooks[4].clone(),10.2); line(&mut engine,hooks[5].clone(),10.3);
    line(&mut engine,hooks[2].clone(),10.5);
    tick(&mut engine,14.0);
    let effects = engine.transcript_turn_end();
    let label = shown_label(&engine);
    assert!(!label.contains("Rodando hook") && !label.contains("Nova tentativa"),"{label}");
    assert_eq!(notes(&effects),vec!["Hook falhou — PostToolUse:Bash: falhou-de-proposito (falhou 2 vezes)".to_owned()]);
}

#[test]
fn notice_hook_block_is_diary_only() {
    let hooks = fixture("hooks.jsonl");
    let mut engine = notice_engine();
    let effects:Vec<Effect> = hooks[6..=9].iter().enumerate().flat_map(|(at,row)|line(&mut engine,row.clone(),10.0+at as f64*0.1)).collect();
    assert!(notes(&effects).is_empty(),"exit 2 é o hook decidindo: {:?}",notes(&effects));
    assert_eq!(diary(&effects),vec!["claude_hook".to_owned(),"claude_hook_ok".to_owned()],"sucesso não gasta o teto das falhas");
    // Hook assíncrono que responde depois do turno (já fora de `hooks_running`): a falha ainda aparece.
    let effects = line(&mut engine,hooks[5].clone(),11.0);
    assert_eq!(notes(&effects).len(),1);
    assert!(!effects.iter().any(|effect|matches!(effect,Effect::StateChanged)),"nada no rótulo mudou");
}

#[test]
fn notice_hook_label_leaves_on_reattach() {
    let hooks = fixture("hooks.jsonl");
    let mut engine = turn_engine();
    line(&mut engine,hooks[2].clone(),10.0);
    tick(&mut engine,13.5);
    assert!(shown_label(&engine).starts_with("Rodando hook"));
    engine.reattach(CanoSnapshot::parse(cano_snapshot_json()).unwrap()).unwrap();
    assert!(!shown_label(&engine).contains("Rodando hook"),"{}",shown_label(&engine));
}

fn system(subtype:&str,fields:Value) -> Value {
    let mut event = json!({"type":"system","subtype":subtype,"session_id":FIXTURE_SID});
    for (key,value) in fields.as_object().unwrap() { event[key] = value.clone(); }
    event
}

#[test]
fn notice_notification_high_once() {
    let mut engine = notice_engine();
    let update = system("notification",json!({"key":"update","text":"Nova versão disponível","priority":"high"}));
    assert_eq!(notes(&line(&mut engine,update.clone(),11.0)),vec!["⚙️ Nova versão disponível".to_owned()]);
    assert!(notes(&line(&mut engine,update,12.0)).is_empty());
    let changed = system("notification",json!({"key":"update","text":"Versão instalada","priority":"immediate"}));
    assert_eq!(notes(&line(&mut engine,changed,13.0)).len(),1,"mesmo key com texto novo é aviso novo");
}

#[test]
fn notice_notification_low_is_diary_only() {
    let effects = line(&mut notice_engine(),system("notification",json!({"key":"tip","text":"Dica","priority":"medium"})),11.0);
    assert!(notes(&effects).is_empty());
    assert_eq!(diary(&effects),vec!["claude_notification".to_owned()]);
}

#[test]
fn notice_refusal_fallback_each_time() {
    let mut engine = notice_engine();
    let refusal = system("model_refusal_fallback",json!({"trigger":"refusal","direction":"retry","scope":"session",
        "original_model":"claude-opus-5-5","fallback_model":"claude-sonnet-5-5","request_id":null,"content":"x"}));
    for at in [11.0,12.0] {
        assert_eq!(notes(&line(&mut engine,refusal.clone(),at)),vec!["⚙️ O claude-opus-5-5 recusou; nova tentativa no claude-sonnet-5-5".to_owned()]);
    }
    let mut local = refusal;
    local["scope"] = json!("local");
    assert_eq!(notes(&line(&mut engine,local,13.0)),
        vec!["⚙️ O claude-opus-5-5 recusou; nova tentativa no claude-sonnet-5-5 (só esta resposta; a sessão segue no claude-opus-5-5)".to_owned()]);
}

#[test]
fn notice_refusal_without_fallback() {
    let effects = line(&mut notice_engine(),system("model_refusal_no_fallback",json!({"original_model":"claude-opus-5-5",
        "request_id":null,"api_refusal_explanation":"pedido fora da política","content":"x"})),11.0);
    assert_eq!(notes(&effects),vec!["⚙️ O claude-opus-5-5 recusou responder: pedido fora da política".to_owned()]);
}

fn turn_end(reason:&str,is_error:bool) -> Value {
    json!({"type":"result","subtype":"success","is_error":is_error,"result":"fim","terminal_reason":reason})
}

#[test]
fn notice_terminal_reason_hook_stop() {
    let mut engine = notice_engine();
    for (reason,at) in [("stop_hook_prevented",11.0),("hook_stopped",31.0)] {
        let effects = line(&mut engine,turn_end(reason,false),at);
        assert!(notes(&effects).is_empty(),"hook que segura o turno é rotina, não nota: {:?}",notes(&effects));
        assert!(effects.iter().any(|effect|matches!(effect,Effect::StateChanged)));
        assert_eq!(turn_note(&engine),json!("Um hook parou o turno"));
        // Fora do `label`: parada, a sessão ainda manda nele o agente em segundo plano.
        assert_eq!(shown_label(&engine),"");
        assert!(engine.view()["public_state"]["problema"].is_null(),"turno sem erro não abre faixa");
        tick(&mut engine,at+7.9);
        assert_eq!(turn_note(&engine),json!("Um hook parou o turno"));
        let effects = tick(&mut engine,at+8.1);
        assert!(effects.iter().any(|effect|matches!(effect,Effect::StateChanged)),"a nota sai sozinha");
        assert!(turn_note(&engine).is_null());
    }
    line(&mut engine,turn_end("stop_hook_prevented",false),50.0);
    line(&mut engine,json!({"type":"command_lifecycle","state":"started"}),51.0);
    assert!(turn_note(&engine).is_null(),"o turno seguinte não herda: {}",turn_note(&engine));
    line(&mut engine,turn_end("completed",false),52.0);
    assert!(turn_note(&engine).is_null(),"fim normal não tem nota");
}

fn turn_note(engine:&ClaudeEngine) -> Value { engine.view()["public_state"]["turn_note"].clone() }

#[test]
fn notice_terminal_reason_normal_is_silent() {
    let mut engine = notice_engine();
    for (reason,is_error) in [("completed",false),("aborted_tools",false),("aborted_streaming",false),("background_requested",false)] {
        assert!(notes(&line(&mut engine,turn_end(reason,is_error),11.0)).is_empty(),"{reason}");
    }
}

#[test]
fn notice_terminal_reason_context_limits() {
    let mut engine = notice_engine();
    assert_eq!(notes(&line(&mut engine,turn_end("blocking_limit",true),11.0)),vec!["⚙️ Turno parado: a conversa chegou ao limite do contexto".to_owned()]);
    assert_eq!(notes(&line(&mut engine,turn_end("rapid_refill_breaker",true),12.0)),vec!["⚙️ Turno parado: a compactação automática entrou em laço".to_owned()]);
}

#[test]
fn notice_terminal_reason_skips_usage_limit_and_login() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    let stream = include_str!("fixtures/claude_stream_five_hour.jsonl").lines()
        .map(|row|{ let mut event:Value = serde_json::from_str(row).unwrap();
            if event["type"] == "result" { event["terminal_reason"] = json!("api_error"); } event }).collect::<Vec<_>>();
    let effects:Vec<Effect> = stream.into_iter().flat_map(|event|line(&mut engine,event,11.0)).collect();
    assert_eq!(usage_limits(&effects).len(),1);
    assert!(notes(&effects).iter().all(|note|!note.contains("Turno parado")),"o limite já tem aviso: {:?}",notes(&effects));
    assert!(!engine.view()["public_state"]["problema_detalhe"].as_str().unwrap_or("").starts_with("erro da API"));

    let mut engine = notice_engine();
    let effects = line(&mut engine,json!({"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login","terminal_reason":"api_error"}),11.0);
    assert_eq!(engine.view()["public_state"]["problema"],"headless_sem_login");
    assert!(notes(&effects).is_empty(),"{:?}",notes(&effects));
}

#[test]
fn notice_diary_stops_after_the_cap() {
    let mut engine = notice_engine();
    let mut logged = 0;
    for at in 0..40 {
        let effects = line(&mut engine,json!({"type":"system","subtype":"future_unknown_system_event","state":"idle"}),11.0+at as f64);
        logged += diary(&effects).len();
    }
    assert_eq!(logged,30,"depois do teto o motor nem pede a gravação");
}

#[test]
fn notice_terminal_reason_in_error_strip() {
    let mut engine = notice_engine();
    let failed = fixture("result.jsonl").into_iter().find(|row|row["terminal_reason"] == "api_error").unwrap();
    let effects = line(&mut engine,failed,11.0);
    assert_eq!(notes(&effects),vec!["⚙️ Turno parado: erro da API (529)".to_owned()]);
    let state = engine.view()["public_state"].clone();
    assert_eq!(state["problema"],"headless_turno_erro");
    assert!(state["problema_detalhe"].as_str().unwrap().starts_with("erro da API (529) — success: API Error: 529"),"{state}");
}

#[test]
fn notice_terminal_reason_api_error_with_the_error_reply_adds_no_second_note() {
    let mut engine = notice_engine();
    line(&mut engine,json!({"type":"assistant","error":"authentication_failed","message":{"model":"<synthetic>",
        "content":[{"type":"text","text":"Failed to refresh OAuth token"}]}}),10.0);
    let failed = fixture("result.jsonl").into_iter().find(|row|row["terminal_reason"] == "api_error").unwrap();
    let effects = line(&mut engine,failed,11.0);
    assert!(notes(&effects).is_empty(),"a resposta de erro já é o aviso: {:?}",notes(&effects));
    let state = engine.view()["public_state"].clone();
    assert_eq!(state["problema"],"headless_turno_erro");
    assert!(state["problema_detalhe"].as_str().unwrap().starts_with("erro da API (529) — "),"a faixa guarda o motivo: {state}");
}

#[test]
fn notice_terminal_reason_unknown_value() {
    let effects = line(&mut notice_engine(),turn_end("xyz",false),11.0);
    assert!(notes(&effects).is_empty(),"motivo desconhecido não vira nota: {:?}",notes(&effects));
    assert!(diary(&effects).contains(&"claude_terminal_reason".to_owned()));
}

#[test]
fn effort_uses_apply_flag_settings_live_even_mid_turn_on_modern_cli() {
    // Mesmo havendo `effort_intent` `"prepared"` antigo herdado do metadata, a aplicação ao vivo o limpa
    // para que o fim do turno não sobrescreva o esforço com `/effort <antigo>`.
    let mut engine = engine(json!({
        "name":"session","session_id":"sid","initialized":true,
        "effort_intent":{"operation_id":"old-eff","value":"low","status":"prepared"}
    }));
    line(&mut engine,json!({"type":"system","subtype":"init","session_id":"sid","claude_code_version":"2.1.50"}),10.5);
    engine.command(command(OperationKind::Input,json!({"text":"trabalhe"})),clock(11.0)).unwrap();
    assert_eq!(engine.view()["in_progress"],true);

    let sent = engine.command(RuntimeCommand { operation_id:"eff-1".into(),kind:OperationKind::SetEffort,
        payload:json!({"effort":"high"}) },clock(12.0)).unwrap();
    let frames = writes(&sent);
    assert_eq!(frames.len(),1);
    assert_eq!(frames[0]["type"],"control_request");
    assert_eq!(frames[0]["request"],json!({"subtype":"apply_flag_settings","settings":{"effortLevel":"high"}}));
    let req_id = frames[0]["request_id"].clone();

    let done = line(&mut engine,json!({"type":"control_response","response":{"subtype":"success","request_id":req_id,"response":{}}}),12.5);
    assert_eq!(engine.view()["effort"],"high");
    assert!(engine.view()["effort_intent"].is_null(),"sucesso de apply_flag_settings limpa effort_intent antigo");
    assert_eq!(engine.view()["in_progress"],true,"troca ao vivo não interfere no turno aberto");
    assert!(done.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Accepted,payload }
        if operation_id == "eff-1" && payload["applied"] == true)));
    assert!(done.iter().any(|e|matches!(e,Effect::Policy { kind,payload,.. }
        if kind == "session.patch_meta" && payload["effort"] == "high")));

    // Fim do turno não dispara `/effort low` residual.
    let end = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),13.0);
    assert!(writes(&end).is_empty());
}

#[test]
fn effort_live_drops_inherited_prepared_intent_when_result_arrives_before_control_response() {
    let mut engine = engine(json!({
        "name":"session","session_id":"sid","initialized":true,
        "effort_intent":{"operation_id":"old-eff","value":"low","status":"prepared"}
    }));
    line(&mut engine,json!({"type":"system","subtype":"init","session_id":"sid","claude_code_version":"2.1.50"}),10.5);
    engine.command(command(OperationKind::Input,json!({"text":"trabalhe"})),clock(11.0)).unwrap();

    let sent = engine.command(RuntimeCommand { operation_id:"eff-1".into(),kind:OperationKind::SetEffort,
        payload:json!({"effort":"high"}) },clock(12.0)).unwrap();
    let req_id = writes(&sent)[0]["request_id"].clone();

    let end = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),12.5);
    assert!(writes(&end).is_empty(),"o fim do turno não pode despachar o `/effort low` herdado: {:?}",writes(&end));
    assert!(engine.view()["effort_intent"].is_null());

    let done = line(&mut engine,json!({"type":"control_response","response":{"subtype":"success","request_id":req_id,"response":{}}}),13.0);
    assert_eq!(engine.view()["effort"],"high");
    assert!(done.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Accepted,payload }
        if operation_id == "eff-1" && payload["applied"] == true)));
}

#[test]
fn effort_falls_back_to_slash_command_when_apply_flag_settings_is_unsupported() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut engine,json!({"type":"system","subtype":"init","session_id":"sid","claude_code_version":"2.1.50"}),10.5);

    let sent = engine.command(RuntimeCommand { operation_id:"eff-1".into(),kind:OperationKind::SetEffort,
        payload:json!({"effort":"max"}) },clock(11.0)).unwrap();
    let req_id = writes(&sent)[0]["request_id"].clone();

    // Erro de esforço não suportado pelo modelo NÃO desliga `apply_flag_settings` nem cai no fallback.
    let bad = engine.command(RuntimeCommand { operation_id:"eff-bad".into(),kind:OperationKind::SetEffort,
        payload:json!({"effort":"xhigh"}) },clock(11.1)).unwrap();
    let bad_req_id = writes(&bad)[0]["request_id"].clone();
    let bad_resp = line(&mut engine,json!({"type":"control_response","response":{"subtype":"error","request_id":bad_req_id,"error":"Effort level 'xhigh' is not supported for this model"}}),11.2);
    assert!(bad_resp.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Rejected,.. } if operation_id == "eff-bad")));
    assert!(writes(&bad_resp).is_empty());

    // Erro de subtipo desconhecido marca recusa e cai imediatamente no `/effort` legado sem travar o pai.
    let fallback = line(&mut engine,json!({"type":"control_response","response":{"subtype":"error","request_id":req_id,"error":"Unknown control request subtype: apply_flag_settings"}}),11.5);
    let fb_frames = writes(&fallback);
    assert_eq!(fb_frames.len(),1);
    assert_eq!(fb_frames[0]["type"],"user");
    assert_eq!(fb_frames[0]["message"]["content"][0]["text"],"/effort max");

    // Se o fallback `/effort` não puder ser escrito, o `operation_id` pai também recebe Reply, sem deixar a espera pendente.
    let ack_fail = engine.apply(EngineInput::WriteAck { operation_id:"eff-1:effort".into(),outcome:WriteOutcome::NotWritten },clock(11.6)).unwrap();
    assert!(ack_fail.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Rejected,.. } if operation_id == "eff-1")));

    // Chamada seguinte já vai direto ao caminho legado sem repetir `apply_flag_settings`.
    let again = engine.command(RuntimeCommand { operation_id:"eff-2".into(),kind:OperationKind::SetEffort,
        payload:json!({"effort":"low"}) },clock(12.0)).unwrap();
    assert!(writes(&again).is_empty(),"com turno aberto no modo legado, o pedido é adiado em vez de tentar apply_flag_settings");
    assert!(again.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Deferred,.. } if operation_id == "eff-2")));
}

#[test]
fn steer_during_compaction_uses_priority_next_on_cli_2_1_339_without_cutting() {
    let mut modern = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut modern,json!({"type":"system","subtype":"init","session_id":"sid","claude_code_version":"2.1.339"}),10.5);
    modern.command(command(OperationKind::Input,json!({"text":"trabalhe"})),clock(11.0)).unwrap();
    line(&mut modern,json!({"type":"system","subtype":"status","status":"compacting"}),11.5);

    let steered = writes(&modern.command(RuntimeCommand { operation_id:"st-1".into(),kind:OperationKind::Steer,
        payload:json!({"text":"depois do resumo faça X","now":true,"entry_id":"e1"}) },clock(12.0)).unwrap());
    assert_eq!(steered.len(),1);
    assert_eq!(steered[0]["priority"],"next","durante compactação não pode cortar com priority=now");

    let done = line(&mut modern,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),15.0);
    assert_eq!(modern.view()["in_progress"],false,"não abriu corte de turno");
    assert!(done.iter().any(|e|matches!(e,Effect::WakeQueue)));

    // Com CLI anterior ao suporte a `priority: "next"`, continua usando `now`.
    let mut old = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    line(&mut old,json!({"type":"system","subtype":"init","session_id":"sid","claude_code_version":"2.1.280"}),10.5);
    old.command(command(OperationKind::Input,json!({"text":"trabalhe"})),clock(11.0)).unwrap();
    line(&mut old,json!({"type":"system","subtype":"status","status":"compacting"}),11.5);
    let old_steer = writes(&old.command(RuntimeCommand { operation_id:"st-old".into(),kind:OperationKind::Steer,
        payload:json!({"text":"muda","now":true}) },clock(12.0)).unwrap());
    assert_eq!(old_steer[0]["priority"],"now");
}

#[test]
fn session_state_changed_idle_closes_open_turn_without_result_and_respects_pending_approval() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"oi"})),clock(11.0)).unwrap();
    assert_eq!(engine.view()["in_progress"],true);

    // Um `idle` residual do turno anterior chegando ANTES de a CLI sinalizar entrada no turno atual
    // não pode encerrar prematuramente `op-1`.
    let stale_idle = line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"idle"}),11.1);
    assert_eq!(engine.view()["in_progress"],true);
    assert!(consumed(&stale_idle).is_empty());

    // A CLI entra no turno (`running`), e com aprovação pendente o `idle` continua preservando o turno.
    line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"running"}),11.2);
    line(&mut engine,json!({"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),11.5);
    let kept = line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"idle"}),12.0);
    assert_eq!(engine.view()["in_progress"],true);
    assert!(consumed(&kept).is_empty());

    // Depois que o pedido pendente sai, `session_state_changed: idle` fecha o turno mesmo sem `result`.
    line(&mut engine,json!({"type":"control_cancel_request","request_id":"req-1"}),12.5);
    let closed = line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"idle"}),13.0);
    assert_eq!(engine.view()["in_progress"],false);
    assert_eq!(consumed(&closed),vec!["op-1".to_owned()]);
    assert!(closed.iter().any(|e|matches!(e,Effect::WakeQueue)));
    assert!(closed.iter().any(|e|matches!(e,Effect::TurnStopped { kind:hangar_auto_continue::StopKind::Other,line_id:None,.. })));

    // Segundo `idle` já parado é no-op (sem duplicar TurnStopped nem WakeQueue).
    let repeat = line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"idle"}),14.0);
    assert!(!repeat.iter().any(|e|matches!(e,Effect::WakeQueue | Effect::TurnStopped { .. })));
}

#[test]
fn session_state_changed_idle_reports_turn_error_and_does_not_leak_it_into_next_turn() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"oi"})),clock(11.0)).unwrap();
    line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"running"}),11.2);
    line(&mut engine,json!({"type":"assistant","error":"authentication_failed","is_api_error_message":true,
        "message":{"model":"<synthetic>","content":[{"type":"text","text":"Invalid API key"}]}}),11.5);

    let closed = line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"idle"}),12.0);
    assert_eq!(engine.view()["in_progress"],false);
    assert!(closed.iter().any(|e|matches!(e,Effect::AuthFailed { code } if code == "authentication_failed")),"{closed:?}");

    engine.command(RuntimeCommand { operation_id:"op-2".into(),kind:OperationKind::Input,payload:json!({"text":"de novo"}) },clock(13.0)).unwrap();
    let next = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),14.0);
    assert!(!next.iter().any(|e|matches!(e,Effect::AuthFailed { .. })),"o erro do turno anterior não pode voltar: {next:?}");
}

#[test]
fn turn_end_emits_input_consumed_when_write_ack_already_finalized_active_input() {
    let mut engine = engine(json!({"name":"session","session_id":"sid","initialized":true}));
    engine.command(command(OperationKind::Input,json!({"text":"turno longo"})),clock(11.0)).unwrap();
    let acked = engine.apply(EngineInput::WriteAck { operation_id:"op-1".into(),outcome:WriteOutcome::Written },clock(11.1)).unwrap();
    assert!(acked.iter().any(|e|matches!(e,Effect::Reply { operation_id,disposition:Disposition::Accepted,.. } if operation_id == "op-1")));

    // Como o WriteAck já finalizou `op-1`, o `result` emite InputConsumed em vez de um segundo Effect::Reply.
    let done = line(&mut engine,json!({"type":"result","subtype":"success","terminal_reason":"completed"}),20.0);
    assert!(done.iter().any(|e|matches!(e,Effect::InputConsumed { operation_id } if operation_id == "op-1")),"{done:?}");
    assert!(!done.iter().any(|e|matches!(e,Effect::Reply { operation_id,.. } if operation_id == "op-1")),"{done:?}");

    // O mesmo vale para `transcript_turn_end` e para `session_state_changed: idle`.
    engine.command(RuntimeCommand { operation_id:"op-2".into(),kind:OperationKind::Input,payload:json!({"text":"segundo"}) },clock(21.0)).unwrap();
    engine.apply(EngineInput::WriteAck { operation_id:"op-2".into(),outcome:WriteOutcome::Written },clock(21.1)).unwrap();
    let deaf_done = engine.transcript_turn_end();
    assert!(deaf_done.iter().any(|e|matches!(e,Effect::InputConsumed { operation_id } if operation_id == "op-2")),"{deaf_done:?}");
    assert!(!deaf_done.iter().any(|e|matches!(e,Effect::Reply { operation_id,.. } if operation_id == "op-2")),"{deaf_done:?}");

    engine.command(RuntimeCommand { operation_id:"op-3".into(),kind:OperationKind::Input,payload:json!({"text":"terceiro"}) },clock(30.0)).unwrap();
    engine.apply(EngineInput::WriteAck { operation_id:"op-3".into(),outcome:WriteOutcome::Written },clock(30.1)).unwrap();
    line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"running"}),30.2);
    let idle_done = line(&mut engine,json!({"type":"system","subtype":"session_state_changed","state":"idle"}),31.0);
    assert!(idle_done.iter().any(|e|matches!(e,Effect::InputConsumed { operation_id } if operation_id == "op-3")),"{idle_done:?}");
    assert!(!idle_done.iter().any(|e|matches!(e,Effect::Reply { operation_id,.. } if operation_id == "op-3")),"{idle_done:?}");
}
