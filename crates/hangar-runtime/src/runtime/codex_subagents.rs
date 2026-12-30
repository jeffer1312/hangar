use super::{Engine,Rpc,error};
use super::super::protocol::{Disposition,Effect,OperationKind,RuntimeError};
use hangar_codex::proto::{self as wire,ClientRequest};
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};
use std::sync::{Arc,Mutex,Weak,atomic::{AtomicU64,Ordering}};

pub(super) const UNAVAILABLE:&str = "erro_subagente_mensagem_codex_indisponivel";
const STALE:&str = "erro_subagente_mensagem_vinculo_desatualizado";

#[derive(Default)]
pub(super) struct FamilyEpoch {
    current:AtomicU64,
    waiting:Mutex<Vec<Weak<futures_util::task::AtomicWaker>>>,
}

impl FamilyEpoch {
    fn invalidate(&self) {
        self.current.fetch_add(1,Ordering::AcqRel);
        for waiter in self.waiting.lock().unwrap_or_else(|error|error.into_inner()).drain(..).filter_map(|waiter|waiter.upgrade()) {
            waiter.wake();
        }
    }

    fn guard(self:&Arc<Self>) -> hangar_codex::client::RawWriteGuard {
        let expected=self.current.load(Ordering::Acquire);
        let waiter=Arc::new(futures_util::task::AtomicWaker::new());
        let mut waiting=self.waiting.lock().unwrap_or_else(|error|error.into_inner());
        waiting.retain(|waiter|waiter.strong_count()>0);
        waiting.push(Arc::downgrade(&waiter));
        let epoch=self.clone();
        Arc::new(move |waker| {
            waiter.register(waker);
            if epoch.current.load(Ordering::Acquire)==expected {Ok(())} else {Err(STALE.into())}
        })
    }
}

#[derive(Clone,Default,Deserialize,Serialize)]
pub(super) struct Agent {
    parent:String,
    path:Option<String>,
    // Um recado confirma o caminho sem invalidar o estado de uma leitura em curso.
    #[serde(skip)]
    path_revision:u64,
    state:Option<String>,
    end_time:Option<i64>,
    turn_id:Option<String>,
    direct_input:Option<bool>,
    hydrated:bool,
    revision:u64,
    #[serde(default)]
    parent_event:Option<(String,String)>,
}

/// Filhas gravadas na vista: a vida nova do motor parte delas, e a página da retomada atualiza por cima
/// (a mais antiga que a página só existe aqui). O detalhe de cada uma é relido nesta vida.
pub(super) fn restored_agents(saved:&Value) -> (std::collections::BTreeMap<String,Agent>,u64) {
    let mut agents:std::collections::BTreeMap<String,Agent> = serde_json::from_value(saved.clone()).unwrap_or_default();
    for agent in agents.values_mut() {
        agent.hydrated = false;
        // Versões anteriores gravavam o próprio recado como início, mesmo sem um turno da filha.
        let Some((_,kind)) = &mut agent.parent_event else {continue;};
        if matches!(kind.as_str(),"sendMessage" | "interacted") {
            kind.clear();
            if agent.state.as_deref()==Some("running") && agent.turn_id.is_none() {
                agent.state=None;
            }
        }
    }
    let revision = agents.values().map(|agent|agent.revision).max().unwrap_or(0);
    (agents,revision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::super::protocol::{ClockSample,EngineInput,RuntimeCommand};

    fn clock() -> ClockSample { ClockSample {monotonic_s:1.0,epoch_s:1000.0} }
    fn engine() -> Engine {
        Engine::new(json!({"name":"pai","thread_id":"root","cwd":"/work","headless":false,
            "connected":true,"subscribed":true,"initialized":true}),1,clock())
    }
    fn notify(engine:&mut Engine,method:&str,params:Value) -> Vec<Effect> {
        engine.apply(EngineInput::Line(json!({"method":method,"params":params})),clock()).unwrap()
    }
    fn child(engine:&mut Engine,direct:bool) {
        notify(engine,"thread/started",json!({"thread":{"id":"child","parentThreadId":"root",
            "canAcceptDirectInput":direct,"status":{"type":"active"}}}));
    }
    fn command(engine:&mut Engine,kind:OperationKind) -> Vec<Effect> {
        engine.command(RuntimeCommand {operation_id:"message".into(),kind,
            payload:json!({"parent_thread_id":"root","agent_id":"child","text":"continue"})},clock()).unwrap()
    }
    fn frame(effects:&[Effect]) -> &Value {
        effects.iter().find_map(|effect|match effect {Effect::Write {frame,..}=>Some(frame),_=>None}).unwrap()
    }
    fn answer(engine:&mut Engine,effects:&[Effect],result:Value) -> Vec<Effect> {
        engine.apply(EngineInput::Line(json!({"id":frame(effects)["id"],"result":result})),clock()).unwrap()
    }

    #[test]
    fn spawn_acknowledgement_keeps_child_running_and_child_turn_does_not_replace_parent() {
        let mut engine=engine();
        notify(&mut engine,"item/completed",json!({"threadId":"root","item":{"type":"collabAgentToolCall",
            "tool":"spawnAgent","status":"completed","senderThreadId":"root","receiverThreadIds":["child"],
            "agentsStates":{"child":{"status":"running"}}}}));
        assert_eq!(engine.subagent_views()["child"]["state"],"running");
        notify(&mut engine,"turn/started",json!({"threadId":"child","turn":{"id":"child-turn","status":"inProgress"}}));
        let effects=notify(&mut engine,"item/agentMessage/delta",json!({"threadId":"child","turnId":"child-turn","delta":"texto da filha"}));
        assert!(!effects.iter().any(|effect|matches!(effect,Effect::Publish {channel,..} if channel=="preview")));
        assert_eq!(engine.control_view()["thread_id"],"root");
        assert_eq!(engine.control_view()["turn_id"],Value::Null);
        notify(&mut engine,"turn/completed",json!({"threadId":"child","turn":{"id":"child-turn","status":"completed"}}));
        assert_eq!(engine.subagent_views()["child"]["state"],"completed");
        assert_eq!(engine.shown_state().codex_subagents.unwrap()["child"].state.as_deref(), Some("finished"));
    }

    fn activity(id: &str, kind: &str) -> Value {
        json!({"type":"subAgentActivity","id":id,"kind":kind,"agentThreadId":"child","agentPath":"/root/review"})
    }

    fn message(status: Option<&str>) -> Value {
        let states=status.map_or_else(||json!({}),|state|json!({"child":{"status":state}}));
        json!({"type":"collabAgentToolCall","id":"note","tool":"sendMessage","status":"completed",
            "senderThreadId":"root","receiverThreadIds":["child"],"agentsStates":states})
    }

    fn followup(id: &str) -> Value {
        json!({"id":id,"type":"collabAgentToolCall","tool":"followupTask","status":"completed",
            "senderThreadId":"root","receiverThreadIds":["child"],"agentsStates":{"child":{"status":"running"}}})
    }

    #[test]
    fn a_late_message_keeps_the_child_finished_until_a_new_turn_starts() {
        for item in [activity("note","interacted"),message(None),message(Some("running")),message(Some("pendingInit"))] {
            let mut engine=engine();
            notify(&mut engine,"item/completed",json!({"threadId":"root","item":activity("run","started")}));
            notify(&mut engine,"item/completed",json!({"threadId":"root","item":activity("end","completed")}));
            let ended=engine.published_subagents()["child"].ended_at;
            assert!(ended.is_some());
            notify(&mut engine,"item/completed",json!({"threadId":"root","item":item}));
            assert_eq!(engine.control_view()["subagent_states"]["child"]["state"],"completed");
            let published=engine.published_subagents();
            assert_eq!(published["child"].state.as_deref(),Some("finished"));
            assert_eq!(published["child"].ended_at,ended);

            notify(&mut engine,"turn/started",json!({"threadId":"child","turn":{"id":"next","status":"inProgress"}}));
            assert_eq!(engine.subagent_views()["child"]["state"],"running");
            assert_eq!(engine.published_subagents()["child"].ended_at,None);
        }
    }

    #[test]
    fn replaying_an_interaction_cannot_start_a_turn_or_hide_a_completion() {
        let mut engine=engine();
        let note=activity("note","interacted");
        engine.hydrate_agents(&json!({"turns":[{"items":[note]}]}),0);
        assert_eq!(engine.published_subagents()["child"].state,None);
        assert_eq!(engine.published_subagents()["child"].agent_path.as_deref(),Some("/root/review"));

        engine.hydrate_agents(&snapshot("running"),0);
        let history=json!({"turns":[{"items":[activity("end","completed"),note,message(Some("running"))]}]});
        engine.hydrate_agents(&history,0);
        assert_eq!(engine.subagent_views()["child"]["state"],"completed");

        let mut stale=snapshot("running");
        stale["turns"][0]["items"].as_array_mut().unwrap().push(activity("another-note","interacted"));
        engine.hydrate_agents(&stale,0);
        assert_eq!(engine.subagent_views()["child"]["state"],"completed");
    }

    #[test]
    fn a_message_can_report_completion_but_cannot_end_an_identified_turn() {
        let mut engine=engine();
        child(&mut engine,true);
        notify(&mut engine,"item/completed",json!({"threadId":"root","item":message(Some("completed"))}));
        assert_eq!(engine.published_subagents()["child"].state.as_deref(),Some("finished"));

        notify(&mut engine,"turn/started",json!({"threadId":"child","turn":{"id":"next","status":"inProgress"}}));
        let mut late=message(Some("completed"));
        late["id"]=json!("late");
        notify(&mut engine,"item/completed",json!({"threadId":"root","item":late}));
        assert_eq!(engine.published_subagents()["child"].state.as_deref(),Some("running"));
        notify(&mut engine,"turn/completed",json!({"threadId":"child","turn":{"id":"next","status":"completed"}}));
        assert_eq!(engine.published_subagents()["child"].state.as_deref(),Some("finished"));
    }

    #[test]
    fn a_message_does_not_erase_a_live_child_on_restart() {
        let mut engine=engine();
        child(&mut engine,true);
        notify(&mut engine,"item/completed",json!({"threadId":"root","item":activity("note","interacted")}));
        let renewed=Engine::new(engine.control_view(),2,clock());
        assert_eq!(renewed.published_subagents()["child"].state.as_deref(),Some("running"));
    }

    #[test]
    fn restoring_an_old_message_requires_evidence_of_an_active_turn() {
        for kind in ["interacted","sendMessage"] {
            let mut engine=engine();
            child(&mut engine,true);
            let mut saved=engine.control_view();
            saved["subagents_saved"]["child"]["parent_event"]=json!(["note",kind]);
            let mut page=snapshot("running");
            page["turns"][0]["items"].as_array_mut().unwrap().push(activity("note","interacted"));
            let mut renewed=Engine::new(saved.clone(),2,clock());
            renewed.hydrate_agents(&page,renewed.subagent_revision);
            assert_eq!(renewed.control_view()["subagent_states"]["child"]["state"],Value::Null);
            assert_eq!(renewed.published_subagents()["child"].state,None);
            assert!(renewed.published_subagents()["child"].can_message);

            saved["subagents_saved"]["child"]["turn_id"]=json!("active-turn");
            let mut active=Engine::new(saved,2,clock());
            active.hydrate_agents(&page,active.subagent_revision);
            assert_eq!(active.published_subagents()["child"].state.as_deref(),Some("running"));
        }
    }

    #[test]
    fn only_a_followup_after_the_saved_message_can_reopen_a_finished_child() {
        let mut engine=engine();
        child(&mut engine,true);
        notify(&mut engine,"turn/completed",json!({"threadId":"child","turn":{"id":"done","status":"completed"}}));
        let mut saved=engine.control_view();
        saved["subagents_saved"]["child"]["parent_event"]=json!(["note","sendMessage"]);
        let mut renewed=Engine::new(saved,2,clock());
        let mut page=json!({"turns":[{"items":[followup("old"),message(None)]}]});
        renewed.hydrate_agents(&page,renewed.subagent_revision);
        assert_eq!(renewed.published_subagents()["child"].state.as_deref(),Some("finished"));
        page["turns"][0]["items"].as_array_mut().unwrap().push(followup("new"));
        renewed.hydrate_agents(&page,renewed.subagent_revision);
        assert_eq!(renewed.published_subagents()["child"].state.as_deref(),Some("running"));
    }

    #[test]
    fn published_agents_are_normalized_and_empty_is_an_explicit_snapshot() {
        let mut engine = engine();
        assert_eq!(engine.shown_state().codex_subagents.unwrap().len(), 0);
        child(&mut engine, false);
        let agent = engine.subagents.get_mut("child").unwrap();
        agent.path = Some("/root/review".into());
        agent.state = Some("stopped".into());
        agent.end_time = Some(1000500);
        let view = engine.published_subagents();
        assert_eq!(view["child"].state.as_deref(), Some("failed"));
        assert_eq!(view["child"].ended_at, Some(1000.5));
        assert_eq!(view["child"].agent_path.as_deref(), Some("/root/review"));
        engine.alive = false;
        assert_eq!(engine.published_subagents()["child"].state, None);
    }

    #[test]
    fn the_list_count_sees_only_current_children_with_the_raw_state() {
        let mut engine = engine();
        child(&mut engine, false);
        notify(&mut engine, "thread/started", json!({"thread":{"id":"grandchild","parentThreadId":"child","status":{"type":"active"}}}));
        for id in ["child", "grandchild"] { engine.subagents.get_mut(id).unwrap().state = Some("running".into()); }
        engine.alive = false;
        assert_eq!(engine.control_view()["subagent_states"], json!({"child": {"state": "running"}}), "neta fora, estado mesmo sem envio");
        notify(&mut engine, "thread/started", json!({"thread":{"id":"new-root","source":"cli","cwd":"/work","path":"/work/new.jsonl"}}));
        assert_eq!(engine.control_view()["subagent_states"], json!({}), "a troca de conversa poda o mapa");
    }

    #[test]
    fn child_tool_events_advance_the_published_activity_revision() {
        let mut engine = engine();
        child(&mut engine, false);
        let before = engine.published_subagents()["child"].activity_revision;
        let effects = notify(&mut engine, "item/started", json!({"threadId":"child","item":{"type":"commandExecution","id":"exec","processId":"42","command":"pwd"}}));
        assert!(effects.iter().any(|effect|matches!(effect, Effect::StateChanged)));
        let started = engine.published_subagents()["child"].activity_revision;
        assert!(started > before);
        let effects = notify(&mut engine, "item/completed", json!({"threadId":"child","item":{"type":"commandExecution","id":"exec","processId":"42","command":"pwd"}}));
        assert!(effects.iter().any(|effect|matches!(effect, Effect::StateChanged)));
        assert!(engine.published_subagents()["child"].activity_revision > started);
        assert_eq!(engine.published_subagents()["child"].state.as_deref(), Some("running"));
        assert_eq!(engine.control_view()["turn_id"], Value::Null);
    }

    #[test]
    fn unrelated_thread_and_previous_parent_cannot_supply_agent_state() {
        let mut engine=engine();
        notify(&mut engine,"thread/started",json!({"thread":{"id":"stranger","parentThreadId":"other","status":{"type":"active"}}}));
        assert!(engine.subagent_views().as_object().unwrap().is_empty());
        child(&mut engine,true);
        notify(&mut engine,"thread/started",json!({"thread":{"id":"new-root","source":"cli","cwd":"/work","path":"/work/new.jsonl"}}));
        assert_eq!(engine.control_view()["thread_id"],"new-root");
        assert!(engine.subagent_views().as_object().unwrap().is_empty());
    }

    #[test]
    fn direct_message_rechecks_child_and_waits_for_rpc_acceptance() {
        let mut engine=engine();child(&mut engine,true);
        let read=command(&mut engine,OperationKind::SubagentMessage);
        assert_eq!(frame(&read)["method"],"thread/read");
        let write=answer(&mut engine,&read,json!({"thread":{"id":"child","parentThreadId":"root",
            "canAcceptDirectInput":true,"status":{"type":"active"},"turns":[{"id":"child-turn","status":"inProgress"}]}}));
        assert_eq!(frame(&write)["method"],"turn/steer");
        assert_eq!(frame(&write)["params"]["threadId"],"child");
        assert_eq!(frame(&write)["params"]["expectedTurnId"],"child-turn");
        assert!(!write.iter().any(|effect|matches!(effect,Effect::Reply {payload,..} if payload["delivered"]==true)));
        let done=answer(&mut engine,&write,json!({"turnId":"child-turn"}));
        assert!(done.iter().any(|effect|matches!(effect,Effect::Reply {operation_id,disposition:Disposition::Accepted,payload} if operation_id=="message" && payload["delivered"]==true)));
        assert_eq!(engine.control_view()["turn_id"],Value::Null);
        assert_eq!(engine.control_view()["in_progress"],false);
    }

    #[test]
    fn native_direct_input_refusal_is_exposed_without_writing() {
        let mut engine=engine();child(&mut engine,false);
        assert_eq!(engine.subagent_views()["child"]["can_message"],false);
        let error=engine.command(RuntimeCommand {operation_id:"message".into(),kind:OperationKind::SubagentMessage,
            payload:json!({"parent_thread_id":"root","agent_id":"child","text":"continue"})},clock()).unwrap_err();
        assert_eq!(error.code,UNAVAILABLE);
    }

    #[test]
    fn restored_child_rpcs_cannot_change_the_parent() {
        for (method,result) in [
            ("thread/read",json!({"thread":{"id":"child","status":{"type":"active"},"turns":[{"id":"child-turn","status":"inProgress"}]}})),
            ("thread/resume",json!({"thread":{"id":"child","status":{"type":"active"},"path":"/work/child.jsonl"}})),
            ("turn/start",json!({"turn":{"id":"child-turn","status":"inProgress"}})),
        ] {
            let mut engine=engine();
            let frame=json!({"id":"restored","method":method,"params":{"threadId":"child","includeTurns":true}});
            engine.restore_rpc("recovered".into(),&frame,0,0);
            assert!(!engine.write_is_current("recovered"));
            let effects=engine.apply(EngineInput::Line(json!({"id":"restored","result":result})),clock()).unwrap();
            assert!(effects.is_empty());
            assert_eq!(engine.control_view()["thread_id"],"root");
            assert_eq!(engine.control_view()["turn_id"],Value::Null);
            assert_eq!(engine.control_view()["in_progress"],false);
        }
    }

    #[test]
    fn clear_invalidates_queued_child_write_and_its_transport_guard() {
        let mut engine=engine();child(&mut engine,true);
        let read=command(&mut engine,OperationKind::SubagentMessage);
        let write=answer(&mut engine,&read,json!({"thread":{"id":"child","parentThreadId":"root",
            "canAcceptDirectInput":true,"status":{"type":"active"},"turns":[{"id":"child-turn","status":"inProgress"}]}}));
        let guard=engine.subagent_write_guard("message").unwrap();
        let waker=futures_util::task::noop_waker();
        assert!(engine.write_is_current("message"));
        assert!(guard(&waker).is_ok());
        notify(&mut engine,"thread/started",json!({"thread":{"id":"new-root","source":"cli","cwd":"/work","path":"/work/new.jsonl"}}));
        assert!(!engine.write_is_current("message"));
        assert_eq!(guard(&waker),Err(STALE.into()));
        let effects=answer(&mut engine,&write,json!({"turnId":"child-turn"}));
        assert!(!effects.iter().any(|effect|matches!(effect,Effect::Reply {payload,..} if payload["delivered"]==true)));
        assert_eq!(engine.control_view()["thread_id"],"new-root");
    }

    #[test]
    fn steer_without_matching_turn_confirmation_never_claims_delivery() {
        for result in [json!({}),json!({"turnId":"other-turn"})] {
            let mut engine=engine();child(&mut engine,true);
            let read=command(&mut engine,OperationKind::SubagentMessage);
            let write=answer(&mut engine,&read,json!({"thread":{"id":"child","parentThreadId":"root",
                "canAcceptDirectInput":true,"status":{"type":"active"},"turns":[{"id":"child-turn","status":"inProgress"}]}}));
            let done=answer(&mut engine,&write,result);
            assert!(!done.iter().any(|effect|matches!(effect,Effect::Reply {payload,..} if payload["delivered"]==true)));
            assert!(done.iter().any(|effect|matches!(effect,Effect::Reply {operation_id,disposition:Disposition::Rejected,..} if operation_id=="message")));
        }
    }

    fn snapshot(status:&str) -> Value {
        json!({"turns":[{"items":[{"id":"spawn-item","type":"collabAgentToolCall","tool":"spawnAgent","status":"completed",
            "senderThreadId":"root","receiverThreadIds":["child"],"agentsStates":{"child":{"status":status}}}]}]})
    }

    #[test]
    fn rehydrating_a_spawn_keeps_the_child_completion_and_direct_input_capability() {
        let mut engine=engine();
        child(&mut engine,true);
        notify(&mut engine,"turn/completed",json!({"threadId":"child","turn":{"id":"child-turn","status":"completed"}}));
        let ended=engine.subagents["child"].end_time;
        assert!(ended.is_some());
        let requested_revision=engine.subagent_revision;
        for _ in 0..2 {
            engine.hydrate_agents(&snapshot("running"),requested_revision);
            let agent=&engine.subagents["child"];
            assert_eq!(agent.state.as_deref(),Some("completed"));
            assert_eq!(agent.end_time,ended);
            assert_eq!(agent.direct_input,Some(true));
            assert_eq!(engine.subagent_views()["child"]["can_message"],true);
        }
        engine.transport_lost("queda de ensaio",&std::collections::BTreeSet::new());
        engine.hydrate_agents(&snapshot("running"),engine.subagent_revision);
        assert_eq!(engine.subagents["child"].state.as_deref(),Some("completed"));
        assert_eq!(engine.subagents["child"].end_time,ended);
        assert_eq!(engine.subagents["child"].direct_input,Some(true));
    }

    #[test]
    fn a_child_older_than_the_page_survives_a_new_engine() {
        let mut engine=engine();
        notify(&mut engine,"item/completed",json!({"threadId":"root","item":{"type":"collabAgentToolCall","id":"spawn-item",
            "tool":"spawnAgent","status":"completed","senderThreadId":"root","receiverThreadIds":["child"],
            "agentsStates":{"child":{"status":"running"}}}}));
        child(&mut engine,true);
        // Vida nova do motor (subida de novo, servidor reiniciado) com a página sem o lançamento da filha.
        let mut renewed=Engine::new(engine.control_view(),2,clock());
        renewed.hydrate_agents(&json!({"id":"root","turns":[{"items":[]}]}),renewed.subagent_revision);
        assert_eq!(renewed.subagent_views()["child"]["state"],"running");
        assert_eq!(renewed.subagent_views()["child"]["can_message"],true);
        assert_eq!(renewed.published_subagents()["child"].state.as_deref(),Some("running"));
        let read=command(&mut renewed,OperationKind::SubagentMessage);
        assert_eq!(frame(&read)["method"],"thread/read","a mensagem direta segue para a filha restaurada");
    }

    #[test]
    fn a_new_parent_followup_in_resumed_history_can_restart_a_completed_child() {
        for first in [snapshot("running"),json!({"turns":[{"items":[activity("previous","interacted")]}]})] {
            let mut engine=engine();
            engine.hydrate_agents(&first,0);
            child(&mut engine,true);
            notify(&mut engine,"turn/completed",json!({"threadId":"child","turn":{"id":"child-turn","status":"completed"}}));
            let mut history=first;
            history["turns"][0]["items"].as_array_mut().unwrap().extend([
                followup("followup-item"),activity("interacted","interacted"),message(Some("running")),
            ]);
            engine.hydrate_agents(&history,engine.subagent_revision);
            assert_eq!(engine.subagents["child"].state.as_deref(),Some("running"));
            assert_eq!(engine.subagents["child"].end_time,None);
            assert_eq!(engine.subagents["child"].direct_input,Some(true));
        }
    }

    #[test]
    fn root_history_keeps_known_descendants_and_rejects_another_root() {
        let mut engine=engine();
        engine.hydrate_agents(&snapshot("running"),0);
        child(&mut engine,true);
        notify(&mut engine,"thread/started",json!({"thread":{"id":"grandchild","parentThreadId":"child",
            "canAcceptDirectInput":true,"status":{"type":"active"}}}));
        notify(&mut engine,"turn/completed",json!({"threadId":"grandchild","turn":{"id":"nested-turn","status":"completed"}}));
        engine.hydrate_agents(&snapshot("running"),engine.subagent_revision);
        assert_eq!(engine.subagents["grandchild"].state.as_deref(),Some("completed"));
        assert_eq!(engine.subagents["grandchild"].direct_input,Some(true));
        let mut other=snapshot("failed");other["id"]=json!("other-root");
        engine.hydrate_agents(&other,engine.subagent_revision);
        assert_eq!(engine.subagents["child"].state.as_deref(),Some("running"));
    }

    #[test]
    fn resumed_history_completion_replaces_running_state_from_before_disconnect() {
        let mut engine=engine();child(&mut engine,true);
        assert_eq!(engine.subagents["child"].state.as_deref(),Some("running"));
        engine.transport_lost("queda de ensaio",&std::collections::BTreeSet::new());
        let requested_revision=engine.subagent_revision;
        notify(&mut engine,"thread/status/changed",json!({"threadId":"child","status":{"type":"idle"}}));
        engine.hydrate_agents(&snapshot("completed"),requested_revision);
        assert_eq!(engine.subagents["child"].state.as_deref(),Some("completed"));
    }

    #[test]
    fn native_completion_received_during_resume_wins_over_its_older_snapshot() {
        let mut engine=engine();child(&mut engine,true);
        engine.transport_lost("queda de ensaio",&std::collections::BTreeSet::new());
        let requested_revision=engine.subagent_revision;
        notify(&mut engine,"turn/completed",json!({"threadId":"child","turn":{"id":"child-turn","status":"completed"}}));
        engine.hydrate_agents(&snapshot("running"),requested_revision);
        assert_eq!(engine.subagents["child"].state.as_deref(),Some("completed"));
    }

    #[test]
    fn a_path_received_after_the_read_started_wins_over_its_snapshot() {
        for (kind,expected) in [("started","running"),("interacted","finished")] {
            let mut engine=engine();child(&mut engine,true);
            let requested_revision=engine.subagent_revision;
            let mut live=activity("new",kind);
            live["agentPath"]=json!("/root/new");
            notify(&mut engine,"item/completed",json!({"threadId":"root","item":live}));
            engine.hydrate_agents(&json!({"turns":[{"items":[activity("old","completed")]}]}),requested_revision);
            let published=engine.published_subagents();
            assert_eq!(published["child"].agent_path.as_deref(),Some("/root/new"));
            assert_eq!(published["child"].state.as_deref(),Some(expected));
        }
    }

    #[test]
    fn expired_or_foreign_child_read_cannot_trigger_a_message() {
        let mut engine=engine();
        let read=command(&mut engine,OperationKind::SubagentMessage);
        let effects=answer(&mut engine,&read,json!({"thread":{"id":"child","parentThreadId":"other",
            "canAcceptDirectInput":true,"status":{"type":"idle"}}}));
        assert!(!effects.iter().any(|effect|matches!(effect,Effect::Write {..})));
        assert!(effects.iter().any(|effect|matches!(effect,Effect::Reply {disposition:Disposition::Rejected,payload,..} if payload["code"]==STALE)));
        let read=command(&mut engine,OperationKind::SubagentMessage);
        engine.apply(EngineInput::Tick,ClockSample {monotonic_s:32.0,epoch_s:1031.0}).unwrap();
        let effects=answer(&mut engine,&read,json!({"thread":{"id":"child","parentThreadId":"root",
            "canAcceptDirectInput":true,"status":{"type":"idle"}}}));
        assert!(!effects.iter().any(|effect|matches!(effect,Effect::Write {..})));
    }
}

// Um recado pode chegar depois da resposta final sem abrir outro turno.
fn resumes_agent(tool: &str) -> bool {
    matches!(tool, "sendInput" | "followupTask" | "resumeAgent")
}

impl Agent {
    // Só o id serve de referência para reconhecer um followup quando ainda não vimos o lançamento.
    fn remember_interaction(&mut self,id:&str) {
        if self.parent_event.is_none() && !id.is_empty() {
            self.parent_event=Some((id.into(),String::new()));
        }
    }

    fn normalized_state(status:&str) -> Option<&'static str> {
        Some(match status {
            "pendingInit" | "running" | "active" => "running",
            "completed" => "completed",
            "errored" | "failed" | "systemError" => "failed",
            "shutdown" | "interrupted" | "stopped" => "stopped",
            _ => return None,
        })
    }

    fn status(&mut self,status:&str,now:i64,revision:Option<u64>) {
        let Some(state)=Self::normalized_state(status) else {return;};
        if let Some(revision)=revision {self.revision=revision;}
        if state == "running" { self.end_time = None; }
        else if self.state.as_deref() != Some(state) || self.end_time.is_none() { self.end_time = Some(now); }
        self.state = Some(state.into());
    }

    fn view(&self,available:bool) -> Value {
        let can_message = available && self.direct_input == Some(true);
        json!({"state":if available { self.state.as_deref() } else { None },"end_time":self.end_time,
            "can_message":can_message,"message_blocked":(!can_message).then_some(UNAVAILABLE)})
    }
}

impl Engine {
    /// Há turno aberto, da conversa ou de subagente: o app-server não solta a thread dele antes do fim.
    pub(in crate::runtime) fn turn_running(&self) -> bool {
        self.in_progress || self.subagents.values().any(|agent|agent.state.as_deref() == Some("running"))
    }

    pub fn subagent_write_guard(&self,id:&str) -> Option<hangar_codex::client::RawWriteGuard> {
        let rpc=self.wires.get(id)?.request_id.as_ref().and_then(|id|self.rpc.get(id))?;
        rpc.continuation.as_ref().filter(|next|next["kind"].as_str().is_some_and(|kind|kind.starts_with("subagent_")))?;
        Some(self.subagent_epoch.guard())
    }

    pub(super) fn cancel_subagent_calls(&mut self,effects:&mut Vec<Effect>) {
        self.subagent_epoch.invalidate();
        let ids:Vec<_>=self.rpc.iter().filter(|(_,rpc)|rpc.continuation.as_ref()
            .is_some_and(|next|next["kind"].as_str().is_some_and(|kind|kind.starts_with("subagent_"))))
            .map(|(id,_)|id.clone()).collect();
        for id in ids {
            let rpc=self.rpc.remove(&id).unwrap();
            if let Some(wire)=self.wires.get_mut(&rpc.operation_id) {wire.final_result=true;}
            let next=rpc.continuation.unwrap();
            let disposition=if next["kind"]=="subagent_message_write" {Disposition::Unknown} else {Disposition::Rejected};
            effects.push(Effect::Reply {operation_id:next["parent"].as_str().unwrap_or(&rpc.operation_id).into(),disposition,
                payload:json!({"code":STALE,"error":"a conversa principal mudou durante a operação do subagente"})});
        }
    }

    fn agent_now(&self) -> i64 { (self.clock.epoch_s * 1000.0) as i64 }

    fn family(&self,id:&str) -> bool { id == self.thread_id || self.subagents.contains_key(id) }

    fn register_agent(&mut self,id:&str,parent:&str,path:Option<&str>) -> bool {
        if id.is_empty() || id == self.thread_id || !self.family(parent) { return false; }
        let agent = self.subagents.entry(id.into()).or_default();
        if !agent.parent.is_empty() && agent.parent != parent { return false; }
        agent.parent = parent.into();
        if let Some(path) = path { agent.path = Some(path.into()); }
        true
    }

    pub(super) fn subagent_views(&self) -> Value {
        let available = self.alive && self.sendable();
        json!(self.subagents.iter().map(|(id,agent)|(id,agent.view(available))).collect::<std::collections::BTreeMap<_,_>>())
    }

    /// Filhas da conversa principal atual: o mapa também guarda as netas, que entram para seguir a família.
    fn current_children(&self) -> impl Iterator<Item = (&String, &Agent)> {
        self.subagents.iter().filter(|(_, agent)| agent.parent == self.thread_id)
    }

    /// `{id: {"state"}}` das filhas atuais com o estado cru, mesmo com a TUI sem aceitar envio: a contagem da lista
    /// (`list::subagents_count::actor_states`) zeraria a cada religação com o corte de `published_subagents`.
    pub(super) fn subagent_states(&self) -> Value {
        json!(self.current_children().map(|(id, agent)| (id, json!({"state": agent.state}))).collect::<std::collections::BTreeMap<_, _>>())
    }

    pub(super) fn published_subagents(&self) -> std::collections::BTreeMap<String, hangar_api::state::CodexSubagent> {
        let available = self.alive && self.sendable();
        self.current_children().map(|(id, agent)| {
            let state = available.then_some(agent.state.as_deref()).flatten().and_then(|state| match state {
                "running" => Some("running"),
                "completed" | "finished" => Some("finished"),
                "failed" | "errored" | "stopped" => Some("failed"),
                _ => None,
            }).map(str::to_owned);
            let can_message = available && agent.direct_input == Some(true);
            (id.clone(), hangar_api::state::CodexSubagent { agent_path: agent.path.clone(), activity_revision: agent.revision, state,
                ended_at: agent.end_time.map(|ms| ms as f64 / 1000.), can_message,
                message_blocked: (!can_message).then(|| UNAVAILABLE.to_owned()) })
        }).collect()
    }

    fn observe_agent_item(&mut self,thread:&str,item:&wire::ThreadItem,revision:Option<u64>) {
        if !self.family(thread) { return; }
        let now = self.agent_now();
        match item {
            wire::ThreadItem::CollabAgentToolCall { id:item_id,tool,status,sender_thread_id,receiver_thread_ids,agents_states }
                if sender_thread_id == thread => {
                for id in receiver_thread_ids {
                    if tool == "spawnAgent" { self.register_agent(id,thread,None); }
                    if let Some(agent) = self.subagents.get_mut(id) {
                        if status == "completed" {
                            match tool.as_str() {
                                name if name == "spawnAgent" || resumes_agent(name) => agent.status("running",now,revision),
                                "closeAgent" | "interruptAgent" => agent.status("stopped",now,revision),
                                "sendMessage" => {agent.remember_interaction(item_id);continue;}
                                _ => continue,
                            }
                            agent.parent_event=Some((item_id.clone(),tool.clone()));
                        }
                    }
                }
                for (id,state) in agents_states {
                    if let Some(agent) = self.subagents.get_mut(id) {
                        // O último estado conhecido que acompanha o recado pode ser anterior à conclusão.
                        if tool=="sendMessage" {
                            if agent.turn_id.is_none() && Agent::normalized_state(&state.status).is_some_and(|state|state!="running") {
                                agent.status(&state.status,now,revision);
                            }
                            continue;
                        }
                        agent.status(&state.status,now,revision);
                        agent.parent_event=Some((item_id.clone(),tool.clone()));
                    }
                }
            }
            wire::ThreadItem::SubAgentActivity { id,kind,agent_thread_id,agent_path } => {
                if self.register_agent(agent_thread_id,thread,Some(agent_path)) {
                    let agent = self.subagents.get_mut(agent_thread_id).unwrap();
                    if let Some(revision)=revision {agent.path_revision=revision;}
                    match kind.as_str() {
                        "started" => agent.status("running",now,revision),
                        "interrupted" => agent.status("stopped",now,revision),
                        "completed" => agent.status("completed",now,revision),
                        "interacted" => {agent.remember_interaction(id);return;}
                        _ => return,
                    }
                    agent.parent_event=Some((id.clone(),kind.clone()));
                }
            }
            _ => {},
        }
    }

    pub(super) fn hydrate_agents(&mut self,thread:&Value,requested_revision:u64) {
        if thread["id"].as_str().is_some_and(|id|id!=self.thread_id) {return;}
        let observed=self.subagents.clone();
        let root = self.thread_id.clone();
        let mut positions=std::collections::HashMap::new();
        let items=thread["turns"].as_array().into_iter().flatten()
            .flat_map(|turn|turn["items"].as_array().into_iter().flatten());
        for (index,item) in items.enumerate() {
            if let Ok(event) = serde_json::from_value::<wire::ThreadItem>(item.clone()) {
                if matches!(event,wire::ThreadItem::CollabAgentToolCall {..} | wire::ThreadItem::SubAgentActivity {..}) {
                    if let Some(id)=item["id"].as_str() {positions.insert(id,index);}
                }
                self.observe_agent_item(&root,&event,None);
            }
        }
        for (id,agent) in &mut self.subagents {
            let Some(previous)=observed.get(id) else {agent.end_time=None;continue;};
            // O lançamento ou a retomada pode vir antes do recado que a versão anterior salvou.
            let events=previous.parent_event.as_ref().zip(agent.parent_event.as_ref());
            let older=events.is_some_and(|((old,_),(item,_))|positions.get(item.as_str())
                .zip(positions.get(old.as_str())).is_some_and(|(current,saved)|current<saved));
            let reopened=events.is_some_and(|((old,_),(item,kind))|!item.is_empty() && item!=old && resumes_agent(kind));
            let became_active=previous.state.as_deref()!=Some("running") && agent.state.as_deref()==Some("running");
            if previous.revision>requested_revision || (became_active && (older || (previous.state.is_some() && !reopened))) {
                let path=agent.path.clone();
                let parent_event=agent.parent_event.clone();
                *agent=previous.clone();
                agent.path=if previous.revision>requested_revision {previous.path.clone().or(path)} else {path.or_else(||previous.path.clone())};
                agent.parent_event=previous.parent_event.clone().or(parent_event);
            } else if agent.state==previous.state {
                agent.end_time=previous.end_time;
            } else {
                agent.end_time=None;agent.turn_id=None;agent.hydrated=false;
            }
            if previous.path_revision>requested_revision {agent.path.clone_from(&previous.path);}
        }
    }

    /// O estado das filhas nunca altera turno, prévia ou pergunta da conversa principal.
    pub(super) fn observe_subagent(&mut self,method:&str,params:&Value) {
        if !matches!(method,"thread/started" | "item/started" | "item/completed" | "turn/started" | "turn/completed" | "thread/status/changed") {return;}
        self.subagent_revision=self.subagent_revision.saturating_add(1);
        let revision=self.subagent_revision;
        let now = self.agent_now();
        if method == "thread/started" {
            let thread = &params["thread"];
            if let (Some(id),Some(parent)) = (thread["id"].as_str(),thread["parentThreadId"].as_str()) {
                if self.register_agent(id,parent,None) {
                    let agent = self.subagents.get_mut(id).unwrap();
                    agent.direct_input = thread["canAcceptDirectInput"].as_bool();
                    if let Some(status) = thread["status"]["type"].as_str() { agent.status(status,now,Some(revision)); }
                }
            }
        }
        let Some(thread) = params["threadId"].as_str().filter(|thread|self.family(thread)) else { return };
        if matches!(method,"item/started" | "item/completed") {
            if let Ok(item) = serde_json::from_value::<wire::ThreadItem>(params["item"].clone()) {
                self.observe_agent_item(thread,&item,Some(revision));
            }
        }
        let Some(agent) = self.subagents.get_mut(thread) else { return };
        if matches!(method, "item/started" | "item/completed") { agent.revision = revision; }
        match method {
            "turn/started" => {
                agent.turn_id = params["turn"]["id"].as_str().filter(|id|!id.is_empty()).map(Into::into);
                agent.status("running",now,Some(revision));
            }
            "turn/completed" => {
                let id = params["turn"]["id"].as_str();
                if agent.turn_id.as_deref().is_some_and(|current|id != Some(current)) { return; }
                if let Some(status) = params["turn"]["status"].as_str() { agent.status(status,now,Some(revision)); }
                agent.turn_id = None;
            }
            "thread/status/changed" => {
                if let Some(status) = params["status"]["type"].as_str() { agent.status(status,now,Some(revision)); }
            }
            _ => {},
        }
    }

    pub(super) fn subagent_command(&mut self,id:String,kind:OperationKind,payload:&Value,effects:&mut Vec<Effect>) -> Result<(),RuntimeError> {
        let parent = payload["parent_thread_id"].as_str().filter(|parent|*parent == self.thread_id)
            .ok_or_else(||RuntimeError::new(STALE,"a conversa principal mudou"))?;
        let child = payload["agent_id"].as_str().filter(|child|!child.is_empty() && *child != parent)
            .ok_or_else(||error("subagente sem identificação"))?;
        if !self.sendable() { return Err(RuntimeError::new(UNAVAILABLE,"o Codex não está conectado")); }
        let message = kind == OperationKind::SubagentMessage;
        if message && !payload["text"].as_str().is_some_and(|text|!text.trim().is_empty()) { return Err(error("mensagem sem texto")); }
        if let Some(agent) = self.subagents.get(child) {
            if !message && agent.hydrated {
                effects.push(Effect::Reply {operation_id:id,disposition:Disposition::Accepted,payload:agent.view(true)});
                return Ok(());
            }
            if message && agent.direct_input == Some(false) {
                return Err(RuntimeError::new(UNAVAILABLE,"o Codex não permite mensagem direta a este subagente"));
            }
        }
        let next = json!({"kind":if message { "subagent_message_read" } else { "subagent_status" },
            "parent":id,"root":parent,"agent":child,"text":payload["text"]});
        self.send(format!("{id}:read"),ClientRequest::ThreadRead(wire::ThreadReadParams {thread_id:child.into(),include_turns:message}),Some(next),effects);
        Ok(())
    }

    pub(super) fn subagent_reply(&mut self,rpc:&Rpc,line:&Value,effects:&mut Vec<Effect>) {
        let next = rpc.continuation.as_ref().unwrap();
        let parent = next["parent"].as_str().unwrap_or("");
        let child = next["agent"].as_str().unwrap_or("");
        let reject = |code:&str,message:&str,effects:&mut Vec<Effect>| {
            effects.push(Effect::Reply {operation_id:parent.into(),disposition:Disposition::Rejected,payload:json!({"code":code,"error":message})});
        };
        if rpc.operation_id != parent {
            effects.push(Effect::Reply {operation_id:rpc.operation_id.clone(),disposition:if line["error"].is_null() {Disposition::Accepted} else {Disposition::Rejected},payload:json!({})});
        }
        // Uma resposta de leitura tardia não pode disparar uma escrita depois do prazo ou do /clear.
        if rpc.timed_out {
            effects.push(Effect::Reply {operation_id:parent.into(),disposition:Disposition::Unknown,
                payload:json!({"code":UNAVAILABLE,"error":"o pedido do subagente expirou sem confirmação"})});return;
        }
        if next["root"] != self.thread_id || !self.alive {
            if next["kind"] == "subagent_message_write" {
                effects.push(Effect::Reply {operation_id:parent.into(),disposition:Disposition::Unknown,
                    payload:json!({"code":STALE,"error":"a conversa mudou antes de confirmar a mensagem"})});
            } else {reject(STALE,"a conversa mudou antes da confirmação",effects);}
            return;
        }
        if !line["error"].is_null() {
            reject(UNAVAILABLE,line["error"]["message"].as_str().unwrap_or("o Codex recusou a operação do subagente"),effects);return;
        }
        let result = &line["result"];
        if next["kind"] == "subagent_message_write" {
            if rpc.method == "turn/start" && !result["turn"]["id"].as_str().is_some_and(|id|!id.is_empty()) {
                reject(UNAVAILABLE,"o Codex não confirmou o turno do subagente",effects);return;
            }
            if rpc.method=="turn/steer" && (!rpc.params["expectedTurnId"].as_str().is_some_and(|id|!id.is_empty())
                || result["turnId"]!=rpc.params["expectedTurnId"]) {
                reject(UNAVAILABLE,"o Codex não confirmou a orientação no turno do subagente",effects);return;
            }
            let now = self.agent_now();
            if let Some(agent) = self.subagents.get_mut(child) {
                if rpc.method == "turn/start" { agent.turn_id = result["turn"]["id"].as_str().map(Into::into); }
                agent.status("running",now,None);
            }
            effects.push(Effect::Reply {operation_id:parent.into(),disposition:Disposition::Accepted,payload:json!({"delivered":true})});
            return;
        }
        let Ok(thread) = serde_json::from_value::<wire::Thread>(result["thread"].clone()) else {
            reject(UNAVAILABLE,"o Codex devolveu uma conversa inválida",effects);return;
        };
        let Some(owner) = thread.parent_thread_id.as_deref().filter(|owner|self.family(owner)) else {
            reject(STALE,"o subagente não pertence a esta conversa",effects);return;
        };
        if thread.id != child || !self.register_agent(child,owner,None) {
            reject(STALE,"a identificação do subagente mudou",effects);return;
        }
        let now = self.agent_now();
        let agent = self.subagents.get_mut(child).unwrap();
        let ended=agent.end_time;
        agent.hydrated = true; agent.direct_input = thread.can_accept_direct_input;
        agent.turn_id = thread.turns.iter().rev().find(|turn|turn.status == "inProgress").map(|turn|turn.id.clone());
        if thread.status == wire::ThreadStatus::Active { agent.status("running",now,None); }
        else if let Some(turn) = thread.turns.last() { agent.status(&turn.status,now,None); }
        if agent.state.as_deref()!=Some("running") { agent.end_time=ended; }
        if next["kind"] == "subagent_status" {
            effects.push(Effect::Reply {operation_id:parent.into(),disposition:Disposition::Accepted,payload:agent.view(true)});return;
        }
        if agent.direct_input != Some(true) {
            reject(UNAVAILABLE,"o Codex não permite mensagem direta a este subagente",effects);return;
        }
        if thread.status == wire::ThreadStatus::NotLoaded && next["kind"] != "subagent_message_resume" {
            let mut after = next.clone();after["kind"] = json!("subagent_message_resume");
            self.send(format!("{parent}:resume"),ClientRequest::ThreadResume(wire::ThreadResumeParams {thread_id:child.into(),..Default::default()}),
                Some(after),effects);
            return;
        }
        let input = vec![json!({"type":"text","text":next["text"]})];
        let request = match thread.status {
            wire::ThreadStatus::Active => {
                let Some(turn) = agent.turn_id.clone().filter(|id|!id.is_empty()) else {
                    reject(UNAVAILABLE,"o turno ativo do subagente não pôde ser identificado",effects);return;
                };
                ClientRequest::TurnSteer(wire::TurnSteerParams {thread_id:child.into(),expected_turn_id:turn,input})
            }
            wire::ThreadStatus::Idle => ClientRequest::TurnStart(wire::TurnStartParams {thread_id:child.into(),input,..Default::default()}),
            _ => {reject(UNAVAILABLE,"o subagente não está disponível para receber mensagem",effects);return;},
        };
        let mut after = next.clone();after["kind"] = json!("subagent_message_write");
        self.send(parent.into(),request,Some(after),effects);
    }
}
