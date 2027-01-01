use super::*;
use crate::call::Voice;
use crate::organizer::{ModeModels, SETTLE};

type Events = async_channel::Receiver<VoiceEvent>;

struct Home(tempfile::TempDir);

impl Home {
    fn options(&self) -> CallOptions {
        CallOptions { voice: None, context: "A sessão na tela agora é hangar.".into(), target: "hangar".into(), target_server: String::new(), organizer: ModeModels::default(),
            tools: catalog(&organizer::tools()), voice_dir: self.0.path().to_path_buf(), audio_grace: Duration::from_secs(600),
            command_limit: Duration::from_secs(60), hangar_mcp: None, result_silence: Duration::from_millis(600), style: Default::default(),
            guest_root: None, assistant: None, spoken_turn: Arc::default() }
    }
}

fn home() -> Home { Home(tempfile::tempdir().unwrap()) }

fn call<'a>(options: &'a CallOptions, events: &'a async_channel::Sender<VoiceEvent>) -> Call<'a> {
    Call { options, events, memory_file: super::super::memory::memory_path(&options.voice_dir), pending: HashMap::new(), next: 0,
        spoken: SpokenTurns::default(), gate: SendGate::default(), plan_gate: SendGate::default(), plan_call: None,
        planner: Planner::new(options.voice_dir.join("planos")), target: options.target.clone(), target_cwd: None,
        target_memory: memory_session(&options.target_server, &options.target), notes: Vec::new(), results: Vec::new(),
        host: host(Ok(())), audio: paused_audio(), tooled: false, held: VecDeque::new(),
        transcript: Transcript::open(&options.voice_dir, chrono::DateTime::UNIX_EPOCH.with_timezone(&chrono::Local)) }
}

/// O som no relógio parado do teste.
fn paused_audio() -> Arc<CallAudio> {
    let start = tokio::time::Instant::now();
    CallAudio::with_clock(Box::new(move || start.elapsed()))
}

/// O `agy` chama `tool`; a resposta chega pelo canal devolvido.
async fn ask(call: &mut Call<'_>, tool: &str, arguments: Value) -> oneshot::Receiver<Value> {
    let (reply, answered) = oneshot::channel();
    call.on_tool(ToolRequest { tool: tool.into(), arguments, reply }).await;
    answered
}

fn text(reply: &Value) -> String {
    reply["contentItems"].as_array().into_iter().flatten().filter_map(|item| item["text"].as_str()).collect::<Vec<_>>().join("\n")
}

/// O primeiro evento que `pick` reconhece entre os que já saíram.
fn event<T>(events: &Events, pick: impl Fn(VoiceEvent) -> Option<T>) -> Option<T> { std::iter::from_fn(|| events.try_recv().ok()).find_map(pick) }

#[tokio::test(start_paused = true)]
async fn an_action_without_his_speech_is_refused_and_a_reading_is_not() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    let refused = ask(&mut call, "close_session", json!({"name": "hangar"})).await.await.unwrap();
    assert_eq!(refused["success"], false);
    assert!(event(&events, |e| matches!(e, VoiceEvent::CloseSession { .. }).then_some(())).is_none());
    assert_eq!(ask(&mut call, "set_mode", json!({"mode": "planejar"})).await.await.unwrap()["success"], false);

    let mut read = ask(&mut call, "list_sessions", json!({})).await;
    let id = event(&events, |e| match e { VoiceEvent::ListSessions(id) => Some(id), _ => None }).expect("o controlador atende");
    assert!(read.try_recv().is_err(), "a voz espera o controlador");
    call.on_command(Command::Reply(id.0, tool_reply("hangar, parada", true)));
    assert_eq!(text(&read.await.unwrap()), "hangar, parada");
}

#[tokio::test(start_paused = true)]
async fn the_spoken_action_goes_once_per_speech_and_may_be_retried_when_it_failed() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    let close = |e| match e { VoiceEvent::CloseSession { call, .. } => Some(call), _ => None };
    call.spoken.heard(now());
    let first = ask(&mut call, "close_session", json!({"name": "hangar"})).await;
    let id = event(&events, close).expect("fecha sem pedir o sim");
    let again = ask(&mut call, "close_session", json!({"name": "hangar"})).await.await.unwrap();
    assert_eq!(again["success"], false, "a mesma ação na mesma fala não sai duas vezes");
    call.on_command(Command::Reply(id.0, tool_reply("não achei", false)));
    assert_eq!(first.await.unwrap()["success"], false);
    drop(ask(&mut call, "close_session", json!({"name": "hangar"})).await);
    assert!(event(&events, close).is_some(), "a que falhou pode ser refeita");
    tokio::time::advance(SILENCE).await;
    assert!(call.spoken.heard(now()), "depois da pausa é outra fala");
    drop(ask(&mut call, "close_session", json!({"name": "hangar"})).await);
    assert!(event(&events, close).is_some());
}

#[tokio::test(start_paused = true)]
async fn the_mcp_write_is_open_only_while_his_speech_is_recent() {
    let (home, (tx, _events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    call.tick();
    assert!(!options.spoken_turn.load(Ordering::Acquire));
    call.spoken.heard(now());
    call.tick();
    assert!(options.spoken_turn.load(Ordering::Acquire));
    tokio::time::advance(SPOKEN_FOR).await;
    call.tick();
    assert!(!options.spoken_turn.load(Ordering::Acquire));
}

#[tokio::test(start_paused = true)]
async fn a_send_waits_for_silence_and_new_speech_cancels_it() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    let sent = |e| match e { VoiceEvent::Send { request, .. } => Some(request), _ => None };
    let request = json!({"request": "corrija o teste da fila", "session": "hangar"});
    call.spoken.heard(now());
    let cancelled = ask(&mut call, "send_to_session", request.clone()).await;
    call.tick();
    assert!(event(&events, sent).is_none(), "a janela para segurar");
    tokio::time::advance(SILENCE).await;
    assert!(call.spoken.heard(now()));
    call.user_spoke();
    let reply = cancelled.await.unwrap();
    assert_eq!(reply["success"], false);
    assert!(text(&reply).contains("hold_request"), "diz como segurar: {}", text(&reply));
    tokio::time::advance(SETTLE).await;
    call.tick();
    assert!(event(&events, sent).is_none(), "o cancelado não sai depois");

    drop(ask(&mut call, "send_to_session", request).await);
    tokio::time::advance(SETTLE).await;
    call.tick();
    assert_eq!(event(&events, sent).as_deref(), Some("corrija o teste da fila"));
}

#[tokio::test(start_paused = true)]
async fn a_send_waits_while_he_keeps_talking_past_the_noise_ceiling() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    let sent = |e| match e { VoiceEvent::Send { request, .. } => Some(request), _ => None };
    call.spoken.heard(now());
    drop(ask(&mut call, "send_to_session", json!({"request": "corrija o teste da fila", "session": "hangar"})).await);
    for _ in 0..20 {
        tokio::time::advance(SILENCE / 3).await;
        call.on_speech();
        call.tick();
    }
    assert!(event(&events, sent).is_none(), "ele ainda fala: o pedido velho não sai");
    tokio::time::advance(SETTLE.max(SILENCE)).await;
    call.tick();
    assert!(event(&events, sent).is_some(), "calado, o pedido sai");
}

#[tokio::test(start_paused = true)]
async fn a_send_behind_a_sound_that_never_ends_comes_back_unsent() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    let sent = |e| match e { VoiceEvent::Send { request, .. } => Some(request), _ => None };
    call.spoken.heard(now());
    let stuck = ask(&mut call, "send_to_session", json!({"request": "corrija o teste da fila", "session": "hangar"})).await;
    let step = SILENCE / 3;
    for _ in 0..=ENDLESS_TALK.div_duration_f32(step).ceil() as u32 {
        tokio::time::advance(step).await;
        call.on_speech();
        call.tick();
    }
    assert_eq!(stuck.await.unwrap()["success"], false);
    assert!(event(&events, sent).is_none(), "nada sai com som sem fim");
}

#[tokio::test(start_paused = true)]
async fn session_results_and_screen_changes_reach_the_voice_through_the_next_tool() {
    let (home, (tx, _events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    call.on_command(Command::Retarget { name: "site".into(), server: String::new(), context: "A sessão na tela agora é site.".into(), cwd: None });
    call.on_command(Command::Result("hangar".into(), "Testes verdes.".into()));
    let plan = text(&ask(&mut call, "read_plan", json!({})).await.await.unwrap());
    assert!(plan.contains("A sessão na tela agora é site.") && plan.contains(RESULTS), "{plan}");
    let results = text(&ask(&mut call, RESULTS, json!({})).await.await.unwrap());
    assert!(results.contains("Testes verdes.") && results.contains("hangar"), "{results}");
    let empty = text(&ask(&mut call, RESULTS, json!({})).await.await.unwrap());
    assert!(!empty.contains("Testes verdes."), "entregue uma vez só");
}

/// A Memória do Hangar do teste: guarda a sessão que veio em cada pedido.
#[derive(Default)]
struct Sessions(Mutex<Vec<String>>);

impl crate::assistant::SharedMemory for Sessions {
    fn remember(&self, note: Remember) -> BoxFuture<'_, Option<Result<crate::assistant::Saved, String>>> {
        self.0.lock().unwrap().push(note.session);
        Box::pin(std::future::ready(Some(Ok(crate::assistant::Saved { id: "notes/a".into(), place: "projeto".into() }))))
    }
    fn forget(&self, _: String, session: String) -> BoxFuture<'_, Option<Result<(), String>>> {
        self.0.lock().unwrap().push(session);
        Box::pin(std::future::ready(Some(Ok(()))))
    }
    fn notes(&self) -> BoxFuture<'_, Vec<String>> { Box::pin(std::future::ready(Vec::new())) }
}

#[tokio::test(start_paused = true)]
async fn a_note_about_a_session_of_another_machine_carries_the_machine() {
    let (home, (tx, _events), memory) = (home(), async_channel::unbounded(), Arc::new(Sessions::default()));
    let kit = crate::assistant::AssistantKit { context: String::new(), prefs: Vec::new(), known: true, memory: memory.clone(), mcp: None };
    let options = CallOptions { target_server: "vm".into(), assistant: Some(kit), ..home.options() };
    let mut call = call(&options, &tx);
    call.spoken.heard(now());
    drop(ask(&mut call, "forget", json!({"id": "notes/a"})).await);
    call.on_command(Command::Retarget { name: "site".into(), server: "casa".into(), context: String::new(), cwd: None });
    drop(ask(&mut call, "forget", json!({"id": "notes/b"})).await);
    assert_eq!(*memory.0.lock().unwrap(), ["vm::hangar", "casa::site"]);
}

#[tokio::test(start_paused = true)]
async fn the_screen_shows_an_action_only_while_the_tool_runs() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    let _waiting = ask(&mut call, "list_machines", json!({})).await;
    let (mut shown, mut id) = (None, None);
    while let Ok(e) = events.try_recv() {
        match e {
            VoiceEvent::Action(action) => shown = action,
            VoiceEvent::Assist { call, .. } => id = Some(call),
            VoiceEvent::TurnDone => panic!("a ferramenta ainda roda"),
            _ => {}
        }
    }
    assert_eq!(shown, Some(OrganizerAction::Tool("list_machines".into())));
    call.on_command(Command::Reply(id.expect("vai ao controlador").0, tool_reply("esta", true)));
    assert!(event(&events, |e| matches!(e, VoiceEvent::TurnDone).then_some(())).is_some(), "respondida, a ação sai da tela");
}

#[tokio::test(start_paused = true)]
async fn a_tool_outside_the_catalog_is_refused() {
    let (home, (tx, _events)) = (home(), async_channel::unbounded());
    let options = CallOptions { tools: catalog(&organizer::tools_for(&[])), ..home.options() };
    let mut call = call(&options, &tx);
    call.spoken.heard(now());
    for tool in ["read_screen", "quiet", "rm"] {
        assert_eq!(ask(&mut call, tool, json!({"on": true})).await.await.unwrap()["success"], false, "{tool}");
    }
}

#[test]
fn only_the_agent_reads_the_tools_and_the_memory() {
    let home = home();
    let kit = crate::assistant::AssistantKit { context: "FATOS DELE".into(), prefs: Vec::new(), known: true, memory: Arc::new(Sessions::default()), mcp: None };
    let options = CallOptions { assistant: Some(kit), ..home.options() };
    let served = [json!({"name": "integration_call", "description": "Chama uma integração.", "inputSchema": {"type": "object",
        "properties": {"integration": {"type": "string"}, "arguments": {"type": "object"}}, "required": ["integration"]}})];
    let Brief { opening, agent: text, .. } = brief(&options, &served);
    for tool in options.tools.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        assert!(text.contains(&format!("- {name}(")) && !opening.contains(name), "{name}");
    }
    assert!(text.contains("FATOS DELE") && !opening.contains("FATOS DELE") && !opening.contains("call_mcp_tool"));
    assert!(!text.contains("- quiet("));
    let line = |name: &str| text.lines().find(|l| l.starts_with(&format!("- {name}("))).unwrap_or_default().to_owned();
    assert!(line("send_to_session").contains("request: string") && line("send_to_session").contains("session?: string"), "{}", line("send_to_session"));
    assert!(line("set_mode").contains("mode: direto|planejar"), "{}", line("set_mode"));
    assert!(line("integration_call").contains("arguments?: object"), "{}", line("integration_call"));
    assert!(text.contains(&options.context) && opening.contains(&options.context) && opening.trim_end().ends_with(START));
}

/// O texto que o serviço do ditado do teste devolve.
const HEARD: &str = "Fechando a sessão teste.";

fn said(event: VoiceEvent) -> Option<(String, bool)> { match event { VoiceEvent::Said { text, late, .. } => Some((text, late)), _ => None } }

/// Ele fala e a voz responde por um segundo.
fn exchange(call: &mut Call<'_>) {
    assert!(call.spoken.heard(now()));
    call.new_speech();
    call.audio.speak(&[1; RATE as usize]);
}

#[tokio::test(start_paused = true)]
async fn an_answer_without_a_tool_is_transcribed_only_after_the_tool_had_its_time() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    exchange(&mut call);
    tokio::time::advance(claims::SETTLE - Duration::from_millis(1)).await;
    call.tick();
    assert!(call.audio.answer_age().is_some(), "a ferramenta ainda pode vir");
    tokio::time::advance(Duration::from_millis(1)).await;
    call.tick();
    assert!(call.audio.answer_age().is_none(), "o áudio não fica guardado");
    let told = loop { if let Some(told) = said(events.recv().await.unwrap()) { break told; } };
    assert_eq!(told, (HEARD.to_owned(), false));
}

#[tokio::test(start_paused = true)]
async fn an_answer_he_talked_after_keeps_its_time_and_a_tool_drops_it() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    exchange(&mut call);
    tokio::time::advance(Duration::from_secs(5)).await;
    exchange(&mut call);
    tokio::time::advance(claims::SETTLE - Duration::from_secs(5)).await;
    call.tick();
    assert!(call.held.is_empty() && call.audio.answer_age().is_some(), "a primeira venceu, a segunda ainda não");
    while said(events.recv().await.unwrap()).is_none() {}

    drop(ask(&mut call, "list_machines", json!({})).await);
    assert!(call.audio.answer_age().is_none() && call.held.is_empty(), "com ferramenta, a conversa do agy traz a fala");
    call.audio.speak(&[1; RATE as usize]);
    call.pending.clear();
    tokio::time::advance(claims::SETTLE).await;
    call.tick();
    assert!(call.audio.answer_age().is_some(), "a fala depois da ferramenta não vai ao serviço");
}

#[tokio::test(start_paused = true)]
async fn two_answers_he_talked_over_are_both_checked() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    for _ in 0..3 {
        exchange(&mut call);
        tokio::time::advance(Duration::from_secs(4)).await;
    }
    assert_eq!(call.held.len(), 2, "a fala nova não apaga a resposta que ainda espera a ferramenta");
    tokio::time::advance(claims::SETTLE).await;
    for left in [1, 0] { call.tick(); assert_eq!(call.held.len(), left); }
    for _ in 0..2 { while said(events.recv().await.unwrap()).is_none() {} }
}

#[tokio::test(start_paused = true)]
async fn the_lines_of_the_agy_reach_the_backstage_and_only_the_voice_is_checked() {
    let (home, (tx, events)) = (home(), async_channel::unbounded());
    let options = home.options();
    let mut call = call(&options, &tx);
    for (who, text) in [(Talker::Person, "fecha a teste"), (Talker::Voice, "Fechando"), (Talker::Agent, "Fechei a teste.")] {
        call.on_line(TalkLine { who, text: text.into(), at: 1_000 });
    }
    let (mut shown, mut checked) = (Vec::new(), Vec::new());
    while let Ok(event) = events.try_recv() {
        match event {
            VoiceEvent::Backstage(line, 1_000) => shown.push(line),
            VoiceEvent::Said { text, at: 1_000, late } => checked.push((text, late)),
            _ => {}
        }
    }
    assert_eq!(shown, [Backstage::You("fecha a teste".into()), Backstage::Voice("Fechando".into()), Backstage::Answer("Fechei a teste.".into())]);
    let saved = std::fs::read_to_string(&call.transcript.path).unwrap();
    for line in ["**Você:** fecha a teste", "**Voz:** Fechando", "**Organizador:** Fechei a teste."] { assert!(saved.contains(line), "{saved}"); }
    assert_eq!(checked, [("Fechando".to_owned(), true), ("Fechei a teste.".to_owned(), false)]);
}

/// O `agy` do teste: abre com `opened` e encerra a conversa quando `over` é avisado.
struct FakeHost { opened: Result<(), String>, over: tokio::sync::Notify, closed: tokio::sync::watch::Sender<bool> }

impl Host for FakeHost {
    fn open(&self, _: Brief, _: Arc<CallAudio>) -> BoxFuture<'_, Result<(), String>> { Box::pin(std::future::ready(self.opened.clone())) }
    fn over(&self) -> BoxFuture<'_, ()> { Box::pin(self.over.notified()) }
    fn follow(&self, _: async_channel::Sender<TalkLine>) -> BoxFuture<'_, ()> { Box::pin(std::future::ready(())) }
    fn transcribe(&self, _: Vec<i16>) -> BoxFuture<'_, Option<String>> { Box::pin(std::future::ready(Some(HEARD.to_owned()))) }
    fn close(&self) -> BoxFuture<'_, ()> { Box::pin(async { self.closed.send_replace(true); }) }
}

/// A falha que encerrou a chamada, se houve, e se o `agy` já estava fechado quando a tela soube do fim.
async fn ended(host: Arc<FakeHost>, stop: bool) -> (Option<VoiceFailure>, bool) {
    let home = home();
    let (tx, events) = async_channel::unbounded();
    let (_tools_tx, tools) = async_channel::unbounded();
    let options = GoogleOptions { call: home.options(), host: host.clone(), tools, served: Vec::new(), device: Arc::default() };
    let voice = Voice::start_google(options, tx);
    if stop { voice.stop(); }
    let mut failure = None;
    loop {
        match events.recv().await.expect("a chamada avisa o fim") {
            VoiceEvent::Failed(why) => failure = Some(why),
            VoiceEvent::Phase(Phase::Closed) => return (failure, *host.closed.borrow()),
            _ => {}
        }
    }
}

fn host(opened: Result<(), String>) -> Arc<FakeHost> {
    Arc::new(FakeHost { opened, over: tokio::sync::Notify::new(), closed: tokio::sync::watch::channel(false).0 })
}

#[tokio::test(start_paused = true)]
async fn every_way_the_call_ends_closes_the_agy_first() {
    let (failure, closed) = ended(host(Err("sem login".into())), false).await;
    assert!(matches!(failure, Some(VoiceFailure::GoogleOpen(why)) if why == "sem login") && closed);
    let over = host(Ok(()));
    over.over.notify_one();
    let (failure, closed) = ended(over, false).await;
    assert!(matches!(failure, Some(VoiceFailure::GoogleClosed)) && closed);
    let (failure, closed) = ended(host(Ok(())), true).await;
    assert!(failure.is_none() && closed, "parar também fecha");
    let (failure, closed) = ended(host(Ok(())), false).await;
    assert!(matches!(failure, Some(VoiceFailure::Timeout)) && closed, "aparelho que nunca oferece");
}

#[test]
fn the_answer_uses_the_loopback_only_when_there_is_nothing_else() {
    let sdp = "a=candidate:1 1 udp 2130706431 127.0.0.1 5000 typ host\r\n";
    let ips = answer_ips(sdp, Some(IpAddr::from([127, 0, 0, 1])));
    assert!(ips.len() == 1 || ips.iter().all(|ip| !ip.is_loopback()), "{ips:?}");
    assert!(!ips.is_empty());
}
