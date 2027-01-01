//! A ligação do agente com o Assistente: o contexto pela pessoa do outro lado (D5), a voz do Codex que nunca cai na conta
//! padrão, os pedidos do app-server respondidos, a ligação ao dono só por pendência urgente e uma vez, o fim que grava a
//! transcrição e o recado, e o `started` que volta antes do trabalho. O zap é um dublê num socket temporário; o app-server,
//! um par de canais em memória.
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use hangar_api::assistant::{CallVoice, PendingKind, Settings};
use hangar_assistant::{JOURNAL_INDEX_MAX, JournalEntry, JournalStatus, Store, Track};
use hangar_zap::{CallDirection, CallEnd, CallLine, CallMode, CallStart, LiveVoice, OwnerCallResult, Speaker, TranscriptLine, VoiceEngine, ZapClient};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use super::context::{self, MESSAGE, Prepared};
use super::{AssistantVoice, Job, MESSAGE_FALLBACK, OnAir, QUOTE_CUT, Talk, Transcript, call_owner, codex, finish, gemini};
use crate::assistant::zap::OwnerNotice;
use crate::routes::AppState;

/// Teto de qualquer espera: só estoura se o código travar.
const CEILING: Duration = Duration::from_secs(10);
const OWNER: &str = "5511999990002@s.whatsapp.net";
const OTHER: &str = "5511999990012@s.whatsapp.net";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 20, 15, 0, 0).unwrap()
}

struct Scene {
    _home: tempfile::TempDir,
    st: Arc<AppState>,
}

fn scene() -> Scene {
    scene_with(|_| {})
}

/// O servidor de teste com a pasta do Hangar numa pasta temporária; `change` mexe no estado antes de ele ficar pronto.
fn scene_with(change: impl FnOnce(&mut AppState)) -> Scene {
    let home = tempfile::tempdir().unwrap();
    let mut st = Arc::try_unwrap(crate::telemetry_hooks::test_state(home.path(), false)).ok().unwrap();
    st.hangar_dir = home.path().join(".hangar");
    change(&mut st);
    Scene { _home: home, st: Arc::new(st) }
}

fn store(st: &AppState) -> Arc<Store> {
    st.assistant.store(&st.hangar_dir).unwrap()
}

fn call_from(with: &str, mode: CallMode) -> CallStart {
    CallStart { id: "C1".into(), with: with.into(), direction: CallDirection::Incoming, reason: None, mode }
}

fn track(key: &str, title: &str, urgent: bool) -> Track {
    Track {
        key: key.into(),
        kind: PendingKind::Waiting,
        source: "slack".into(),
        who: Some("Bruno".into()),
        title: title.into(),
        why: "DM há 5 h sem resposta".into(),
        quote: None,
        link: None,
        at: "2026-12-20T10:00:00Z".into(),
        session: None,
        reply_card: None,
        task_card: None,
        ask: None,
        stale: None,
        urgent,
        owed: None,
    }
}

fn said(who: Speaker, text: &str, em_ms: i64) -> TranscriptLine {
    TranscriptLine { who, text: text.into(), em_ms }
}

/// A entrada do diário com este assunto.
fn journal_with(store: &Store, topic: &str) -> Option<JournalEntry> {
    store.journal_index(JOURNAL_INDEX_MAX).unwrap().into_iter().map(|item| store.journal_entry(&item.id).unwrap())
        .find(|entry| entry.topic_key.as_deref() == Some(topic))
}

struct Notices(mpsc::UnboundedSender<String>);

impl OwnerNotice for Notices {
    fn notify(&self, text: String) {
        let _ = self.0.send(text);
    }
}

fn notices() -> (Arc<Notices>, mpsc::UnboundedReceiver<String>) {
    let (send, receive) = mpsc::unbounded_channel();
    (Arc::new(Notices(send)), receive)
}

#[derive(Default)]
struct Seen {
    calls: Mutex<Vec<(String, Value)>>,
    /// Quantos `/agente/ligar` seguidos respondem 503 `agente_desconectado`.
    unbridged: AtomicUsize,
}

/// O `zap serve` da conta de agente nas rotas da ligação: `/agente/ligar` atende, a transcrição grava e a agenda conhece
/// quem não é o dono.
struct FakeZap {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    seen: Arc<Seen>,
    server: tokio::task::JoinHandle<()>,
}

impl FakeZap {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("zap.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let seen = Arc::new(Seen::default());
        let router = axum::Router::new().fallback(zap_route).with_state(seen.clone());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self { _dir: dir, socket, seen, server }
    }

    fn client(&self) -> ZapClient {
        ZapClient::new(hangar_zap::Endpoint::Unix(self.socket.clone()))
    }

    fn bodies(&self, path: &str) -> Vec<Value> {
        self.seen.calls.lock().unwrap().iter().filter(|(seen, _)| seen == path).map(|(_, body)| body.clone()).collect()
    }
}

impl Drop for FakeZap {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn zap_route(axum::extract::State(seen): axum::extract::State<Arc<Seen>>, request: axum::extract::Request) -> axum::response::Response {
    use axum::http::StatusCode;
    let path = request.uri().path().to_owned();
    let bytes = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
    let body = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() };
    seen.calls.lock().unwrap().push((path.clone(), body));
    let (status, answer) = match path.as_str() {
        "/agente/ligar" if seen.unbridged.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() => {
            (StatusCode::SERVICE_UNAVAILABLE, json!({"erro": "agente_desconectado"}))
        }
        "/agente/ligar" => (StatusCode::OK, json!({"resultado": "atendida", "id": "C9"})),
        "/agente/chamadas/transcricao" => (StatusCode::OK, json!({"ok": true})),
        "/agente/enviar" => (StatusCode::OK, json!({"id": "3EB0HERMES01", "em": "2026-12-20T12:00:00-03:00"})),
        "/contatos" => (StatusCode::OK, json!({"contatos": [
            {"jid": "190000000000012@lid", "nome": "  ", "numero": "5511999990012"},
            {"jid": "190000000000012@lid", "nome": "Bruno Fictício", "numero": "5511999990012"},
        ]})),
        _ => (StatusCode::NOT_FOUND, json!({"erro": "rota desconhecida"})),
    };
    axum::response::Response::builder().status(status).header("content-type", "application/json")
        .body(axum::body::Body::from(answer.to_string())).unwrap()
}

/// O app-server que não sobe, contando quantas vezes alguém tentou.
fn failing_spawn() -> crate::voice::call::Spawn {
    Box::new(|| {
        Box::pin(async {
            Err::<(crate::voice::rpc::Rpc, async_channel::Receiver<crate::voice::rpc::Incoming>), _>(crate::voice::rpc::RpcError::Spawn)
        })
    })
}

/// D5: a ligação de quem não é o dono abre a voz só com o texto do recado, sem rodada; a do dono leva as instruções, as
/// notas, as pendências e a memória dele, numa rodada só de cartões que o fim da ligação fecha.
#[tokio::test]
async fn call_from_someone_else_opens_the_voice_with_the_message_text_and_nothing_of_the_owner() {
    let scene = scene();
    let st = &scene.st;
    let store = store(st);
    store.save_settings(Settings { instructions: "INSTRUCAO-DO-DONO".into(), watch_waiting: true, ..Settings::default() }, now()).unwrap();
    store.add_note("NOTA-DO-DONO", now()).unwrap();
    store.track_pending(track("slack:C1:1", "PENDENCIA-DO-DONO", false), now()).unwrap();
    hangar_memory::settings::set(&st.hangar_dir, true).unwrap();
    let memory = hangar_memory::layer::open(&st.hangar_dir.join("memory"), hangar_memory::layer::Layer::Personal).unwrap();
    memory.save(hangar_memory::store::Draft { title: "MEMORIA-DO-DONO".into(), body: "Prefere ligação curta.".into(),
        ..hangar_memory::store::Draft::default() }).unwrap();
    let settings = store.settings().unwrap();
    let secrets = ["INSTRUCAO-DO-DONO", "NOTA-DO-DONO", "PENDENCIA-DO-DONO", "MEMORIA-DO-DONO"];

    let owner = context::prepare(st, &call_from(OWNER, CallMode::Owner), &settings, now()).await;
    for secret in secrets {
        assert!(owner.instructions.contains(secret), "a ligação do dono leva {secret}: {}", owner.instructions);
    }
    let token = owner.round_token().expect("a ligação do dono abre uma rodada").to_owned();
    assert!(st.assistant.round_for_token(token.as_bytes()).is_some_and(|round| round.cards_only()), "a rodada da ligação só cria cartões");
    owner.close(st);
    assert!(st.assistant.round_for_token(token.as_bytes()).is_none(), "o fim da ligação fecha a rodada");

    let message = context::prepare(st, &call_from(OTHER, CallMode::Message), &settings, now()).await;
    for secret in secrets {
        assert!(!message.instructions.contains(secret), "o recado levou {secret}: {}", message.instructions);
    }
    assert_eq!(message.instructions, MESSAGE);
    for secret in secrets {
        assert!(!message.opening.contains(secret), "a abertura do recado levou {secret}: {}", message.opening);
    }
    assert!(message.round_token().is_none(), "o recado não abre rodada nem ferramenta");
}

/// A voz do Google só lê a abertura: o jeito de falar vai nela, numa linha e antes do cumprimento, que fica no fim.
#[tokio::test]
async fn call_with_the_owner_opens_in_the_manner_he_chose_and_a_message_never_does() {
    let scene = scene();
    let st = &scene.st;
    let look = hangar_assistant_look::LookStore::new(&st.hangar_dir);
    look.save_personality("Fale como\num capitão.", &look.personality().unwrap().rev).unwrap();
    let own = hangar_assistant_look::Patch { rev: look.view().unwrap().rev, personality: Some(hangar_assistant_look::Personality::Own), ..Default::default() };
    look.patch(own, None).unwrap();
    let settings = store(st).settings().unwrap();

    let asked = CallStart { direction: CallDirection::Outgoing, reason: Some("O PR ficou verde".into()), ..call_from(OWNER, CallMode::Owner) };
    for (call, greeting) in [(call_from(OWNER, CallMode::Owner), "Em que posso ajudar?"), (asked, "O PR ficou verde")] {
        let owner = context::prepare(st, &call, &settings, now()).await;
        let manner = owner.opening.find("Fale como um capitão.").unwrap_or_else(|| panic!("{}", owner.opening));
        assert!(manner < owner.opening.find(greeting).unwrap(), "{}", owner.opening);
        assert!(owner.instructions.contains("um capitão."), "a voz do Codex lê as instruções: {}", owner.instructions);
        owner.close(st);
    }
    let message = context::prepare(st, &call_from(OTHER, CallMode::Message), &settings, now()).await;
    assert!(!message.opening.contains("capitão") && !message.instructions.contains("capitão"), "{}", message.opening);
}

/// O app-server que não sobe, contando quantas vezes alguém tentou, na máquina com a conta Codex `default`.
fn counted_voice(st: &mut AppState, opened: Arc<AtomicUsize>) {
    let factory: crate::voice::hub::SpawnFactory = Arc::new(move || {
        opened.fetch_add(1, Ordering::SeqCst);
        failing_spawn()
    });
    st.voice = Arc::new(crate::voice::hub::VoiceHub::with_parts(crate::voice::hub::TestParts {
        home: st.hangar_dir.clone(),
        claude_dir: st.hangar_dir.join("claude"),
        grace: Duration::from_secs(1),
        spawn: Some(factory),
        accounts: Some(vec!["default".to_owned()]),
    }));
}

/// D5: o recado vai sempre pela voz do Gemini, mesmo com a do Codex escolhida, porque o app-server do Codex leva as
/// instruções globais do dono. Sem o `agy`, a ligação desliga, quem ligou recebe a frase fixa por mensagem e o dono, o
/// aviso; nenhum app-server sobe.
#[tokio::test]
async fn call_message_goes_through_the_gemini_voice_even_with_codex_chosen() {
    let opened = Arc::new(AtomicUsize::new(0));
    let counter = opened.clone();
    let scene = scene_with(move |st| {
        // Sem `agy` no PATH desta cena: o Gemini para antes de abrir terminal.
        st.accounts.env.base.insert("PATH".to_owned(), String::new());
        counted_voice(st, counter);
    });
    let st = &scene.st;
    let settings = Settings { watch_waiting: true, call_voice: CallVoice::Codex, call_voice_account: Some("default".into()), ..Settings::default() };
    store(st).save_settings(settings, now()).unwrap();
    let zap = FakeZap::start().await;
    let (notice, mut notices) = notices();
    let job = Job { st: Arc::downgrade(st), client: zap.client(), notice };
    let (line, _heard, speech) = CallLine::standalone();
    let (_end, ended) = watch::channel(None);

    let run = job.run(call_from(OTHER, CallMode::Message), line, ended, Arc::default(), Arc::default());
    tokio::time::timeout(CEILING, run).await.expect("a ligação terminou");

    assert_eq!(opened.load(Ordering::SeqCst), 0, "o recado não sobe o app-server do Codex");
    assert!(speech.hang_up_requested(), "sem a voz, a ligação desliga");
    let told = notices.try_recv().expect("o dono soube que a voz não abriu");
    assert!(told.contains("agent_call_no_agy"), "a voz tentada foi a do Gemini: {told}");
    let sent = zap.bodies("/agente/enviar");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((sent[0]["para"].as_str(), sent[0]["texto"].as_str()), (Some(OTHER), Some(MESSAGE_FALLBACK)));
}

/// D5: o recado vira pendência mesmo com "Acompanha quem espera" desligado, e o que passa do teto da pendência entra
/// cortado, com a marca, em vez de sumir.
#[tokio::test]
async fn call_message_becomes_a_pending_even_unwatched_and_above_the_ceiling() {
    let scene = scene();
    let st = &scene.st;
    let store = store(st);
    store.save_settings(Settings { watch_waiting: false, ..Settings::default() }, now()).unwrap();
    let zap = FakeZap::start().await;
    let (notice, mut notices) = notices();
    let long = "o servidor da loja caiu ".repeat(2000);
    let talk = Talk { transcript: vec![said(Speaker::Person, &long, 0)], failure: None };

    finish(st, &zap.client(), &*notice, &call_from(OTHER, CallMode::Message), None, talk, now()).await;

    let pending = store.tracked_pendings(now()).unwrap().into_iter().find(|pending| pending.key == "zap-call:C1")
        .expect("o recado virou pendência com o acompanhamento desligado");
    let quote = pending.quote.expect("o recado vai na pendência");
    assert!(quote.len() <= hangar_assistant::PENDING_QUOTE_MAX, "{} bytes", quote.len());
    assert!(quote.starts_with("Pessoa: o servidor da loja caiu"), "{}", &quote[..80]);
    assert!(quote.ends_with(QUOTE_CUT), "o corte tem a marca");
    assert!(notices.try_recv().is_ok_and(|told| told.contains("o servidor da loja caiu")), "o dono soube do recado");
}

/// A voz do Codex sem a conta escolhida, ou com uma que a máquina não tem, desliga com o motivo e não sobe app-server
/// nenhum, nem na conta padrão.
#[tokio::test]
async fn call_with_the_codex_voice_never_falls_back_to_the_default_account() {
    let opened = Arc::new(AtomicUsize::new(0));
    let counter = opened.clone();
    let scene = scene_with(move |st| {
        let factory: crate::voice::hub::SpawnFactory = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            failing_spawn()
        });
        st.voice = Arc::new(crate::voice::hub::VoiceHub::with_parts(crate::voice::hub::TestParts {
            home: st.hangar_dir.clone(),
            claude_dir: st.hangar_dir.join("claude"),
            grace: Duration::from_secs(1),
            spawn: Some(factory),
            accounts: Some(vec!["default".to_owned()]),
        }));
    });
    let talk = |account: Option<&str>| {
        let settings = Settings { call_voice: CallVoice::Codex, call_voice_account: account.map(str::to_owned), ..Settings::default() };
        let st = scene.st.clone();
        async move {
            let (line, _heard, speech) = CallLine::standalone();
            let (_end, mut ended) = watch::channel(None);
            let talk = codex::talk(&st, &call_from(OTHER, CallMode::Message), &settings, &Prepared::message(), line, &mut ended).await;
            (talk, speech.hang_up_requested())
        }
    };
    for account in [None, Some("sumida")] {
        let (talk, hung_up) = talk(account).await;
        assert!(talk.failure.is_some(), "{account:?}: a ligação sem a conta não fica sem aviso");
        assert!(hung_up, "{account:?}: a ligação sem a conta desliga");
    }
    assert_eq!(opened.load(Ordering::SeqCst), 0, "nenhum app-server subiu, nem na conta padrão");
    // A conta que a máquina tem sobe o app-server: a recusa acima é pela conta.
    let (talk, _) = talk(Some("default")).await;
    assert!(talk.failure.is_some(), "o app-server falso não sobe");
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

/// O pedido do app-server tem resposta na hora (ninguém aprova nada numa ligação) e a fala final de cada lado entra na
/// transcrição; a parcial não.
#[tokio::test]
async fn call_codex_answers_every_request_and_keeps_both_sides_of_the_transcript() {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    let (ours, theirs) = tokio::io::duplex(1 << 16);
    let (read, mut write) = tokio::io::split(theirs);
    let (reader, writer) = tokio::io::split(ours);
    let (rpc, incoming) = crate::voice::rpc::Rpc::over_lines(reader, writer);
    let server = tokio::spawn(async move {
        for message in [
            json!({"id": 7, "method": "item/commandExecution/requestApproval", "params": {"command": "rm -rf /"}}),
            json!({"method": "thread/realtime/transcript/done", "params": {"role": "user", "text": "Me liga amanhã cedo"}}),
            json!({"method": "thread/realtime/transcript/delta", "params": {"role": "assistant", "delta": "Com"}}),
            json!({"method": "thread/realtime/transcript/done", "params": {"role": "assistant", "text": "Combinado, anotei."}}),
        ] {
            write.write_all(format!("{message}\n").as_bytes()).await.unwrap();
        }
        let mut lines = BufReader::new(read).lines();
        serde_json::from_str::<Value>(&lines.next_line().await.unwrap().unwrap()).unwrap()
    });
    let mut transcript = Transcript::new();
    for _ in 0..4 {
        let item = tokio::time::timeout(CEILING, incoming.recv()).await.expect("o app-server mandou").unwrap();
        codex::answer(&rpc, item, &mut transcript).await;
    }
    let reply = tokio::time::timeout(CEILING, server).await.expect("a resposta chegou ao app-server").unwrap();
    assert_eq!((&reply["id"], &reply["result"]["decision"]), (&json!(7), &json!("decline")), "{reply}");
    let lines: Vec<(Speaker, &str)> = transcript.lines.iter().map(|line| (line.who, line.text.as_str())).collect();
    assert_eq!(lines, [(Speaker::Person, "Me liga amanhã cedo"), (Speaker::Agent, "Combinado, anotei.")]);
}

/// A ligação com o dono no Codex tem um MCP só, a ponte da ligação com o token dela (a identidade limitada, nunca o MCP
/// `hangar` inteiro), que cai com o `release_line`; o recado não ganha MCP nem token.
#[tokio::test]
async fn call_codex_gets_only_the_call_mcp_with_the_owner_and_none_in_a_message() {
    use hangar_mcp_stdio::call::{Credential, Mode};
    let scene = scene();
    let st = &scene.st;
    let workspace = st.hangar_dir.join("agent-call/codex");

    let call = call_from(OWNER, CallMode::Owner);
    let owner = context::prepare(st, &call, &Settings::default(), now()).await;
    let mcp = codex::identity(st, &call, &owner).await.expect("a identidade abre").expect("a ligação com o dono tem o MCP da ligação");
    assert_eq!(mcp.args[..2], ["mcp-stdio", "--call"], "{mcp:?}");
    let credential = PathBuf::from(&mcp.args[2]);
    let token = Credential::read(&credential).expect("o token da ligação está no arquivo dela").token;
    let grant = st.agent_call.grant_for(token.as_bytes()).expect("o /mcp/call/ aceita o token da ligação");
    assert_eq!((grant.mode, grant.round.as_deref(), grant.short_answers), (Mode::Owner, owner.round_token(), false));

    let thread = codex::thread_start(&owner.instructions, &workspace, Some(&mcp));
    let servers = thread["config"]["mcp_servers"].as_object().expect("a thread do dono leva um MCP");
    assert_eq!(servers.keys().collect::<Vec<_>>(), ["ligacao"], "{thread}");
    let entry = &servers["ligacao"];
    assert_eq!(entry["command"], &*mcp.program.to_string_lossy());
    assert_eq!(entry["args"], json!(mcp.args));
    assert!(entry.get("url").is_none(), "a ponte da ligação, não o /mcp/ do dono: {entry}");
    assert_eq!(entry["default_tools_approval_mode"], "approve", "com approvalPolicy never, sem isto toda ferramenta é negada");

    st.agent_call.release_line(st).await;
    owner.close(st);
    assert!(st.agent_call.grant_for(token.as_bytes()).is_none(), "o fim da ligação fecha o token");
    assert!(!credential.exists(), "o arquivo do token sai com a ligação");

    let message = call_from(OTHER, CallMode::Message);
    assert_eq!(codex::identity(st, &message, &Prepared::message()).await, Ok(None), "o recado não tem ferramenta");
    assert!(!credential.exists(), "o recado não gera token");
    assert!(codex::thread_start(MESSAGE, &workspace, None)["config"].get("mcp_servers").is_none());
}

/// A transcrição do Gemini sai da conversa falada que o `agy` gravou na conversa digitada na pasta da ligação desde o
/// começo dela: as falas finais dos dois lados, com o tempo desde o começo da fala. A conversa de antes na mesma pasta
/// não entra.
#[test]
fn call_gemini_transcript_comes_from_the_voice_chat_the_agy_saved() {
    const BEFORE: &str = "11111111-1111-1111-1111-111111111111";
    const THIS: &str = "081e5526-c7c1-4b4d-b4c4-12ba4f417510";
    let home = tempfile::tempdir().unwrap();
    let workspace = home.path().join(".hangar/agent-call/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let data = home.path().join(".gemini/antigravity-cli");
    std::fs::create_dir_all(data.join("voice_chats")).unwrap();
    let typed = |ms: u64, id: &str| format!("{}\n", json!({"display": "/voice live", "timestamp": ms, "workspace": workspace.to_string_lossy(),
        "conversationId": id, "type": "slash_command"}));
    std::fs::write(data.join("history.jsonl"), [typed(1_000, BEFORE), typed(5_000, THIS)].concat()).unwrap();
    let before = json!({"chats": [{"startedAt": "2026-12-20T10:00:00Z", "stoppedAt": "2026-12-20T10:01:00Z",
        "lines": [{"role": "ROLE_USER", "text": "LIGACAO-ANTERIOR", "time": "2026-12-20T10:00:05Z"}]}]});
    std::fs::write(data.join(format!("voice_chats/{BEFORE}.json")), before.to_string()).unwrap();
    std::fs::write(data.join(format!("voice_chats/{THIS}.json")),
        include_str!("../../../../hangar-transcript/tests/fixtures/agy-voice/voice_chat.json")).unwrap();

    let lines = gemini::transcript_of(home.path(), &workspace, 4_000);
    assert_eq!(lines, [
        said(Speaker::Person, "Oi, aqui é o Bruno.", 16_276),
        said(Speaker::Agent, "Olá, Bruno! Qual é o recado?", 16_316),
        said(Speaker::Person, "O servidor da loja caiu, pede para ele me ligar.", 29_164),
        said(Speaker::Agent, "Anotado: o servidor da loja caiu e você pede retorno. O recado chega a ele.", 34_760),
    ]);
    assert!(gemini::transcript_of(home.path(), &workspace, 6_000).is_empty(), "sem conversa desta ligação, nenhuma fala");
}

/// O arquivo da conversa falada que ainda não existe é conversa vazia, que o `agy` ainda pode gravar; o que existe e não
/// se lê volta como erro com o caminho, e a espera da gravação acaba nele em vez de ir até o prazo.
#[test]
fn call_gemini_unreadable_voice_chat_is_an_error_with_its_path() {
    const THIS: &str = "081e5526-c7c1-4b4d-b4c4-12ba4f417510";
    let home = tempfile::tempdir().unwrap();
    let workspace = home.path().join(".hangar/agent-call/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let data = home.path().join(".gemini/antigravity-cli");
    std::fs::create_dir_all(data.join("voice_chats")).unwrap();
    let typed = json!({"display": "/voice live", "timestamp": 5_000, "workspace": workspace.to_string_lossy(),
        "conversationId": THIS, "type": "slash_command"});
    std::fs::write(data.join("history.jsonl"), format!("{typed}\n")).unwrap();

    assert_eq!(gemini::voice_chat_at(home.path(), &workspace, 4_000).unwrap(), Some(hangar_transcript::agy_voice::VoiceChat::default()));
    let file = data.join(format!("voice_chats/{THIS}.json"));
    std::fs::create_dir_all(&file).unwrap();
    let (path, _) = gemini::voice_chat_at(home.path(), &workspace, 4_000).unwrap_err();
    assert_eq!(path, file);
    assert!(gemini::transcript_of(home.path(), &workspace, 4_000).is_empty());
    assert_eq!(gemini::voice_chat_at(home.path(), &workspace, 6_000).unwrap(), None, "sem conversa desta ligação");
}

/// A ligação ao dono só sai por pendência urgente, com a opção ligada, e uma vez por pendência.
#[tokio::test]
async fn call_owner_rings_once_and_only_for_an_urgent_pending_with_the_option_on() {
    let scene = scene();
    let st = &scene.st;
    let store = store(st);
    store.save_settings(Settings { watch_waiting: true, call_owner_urgent: false, ..Settings::default() }, now()).unwrap();
    let (urgent, _) = store.track_pending(track("slack:C1:1", "Servidor fora do ar", true), now()).unwrap();
    let (calm, _) = store.track_pending(track("slack:C1:2", "Revisar o PR", false), now()).unwrap();
    let zap = FakeZap::start().await;
    let client = zap.client();

    let off = call_owner(st, &client, &urgent.id, "o servidor caiu").await;
    assert!(off.as_ref().is_err_and(|error| error.starts_with("zap_call_owner_off")), "{off:?}");
    store.save_settings(Settings { call_owner_urgent: true, ..store.settings().unwrap() }, now()).unwrap();
    let not_urgent = call_owner(st, &client, &calm.id, "revisar").await;
    assert!(not_urgent.as_ref().is_err_and(|error| error.starts_with("zap_call_owner_not_urgent")), "{not_urgent:?}");
    assert!(zap.bodies("/agente/ligar").is_empty(), "nem a opção desligada nem a pendência comum ligam");

    let call = call_owner(st, &client, &urgent.id, "o servidor caiu").await.expect("a pendência urgente liga");
    assert_eq!(call.result, OwnerCallResult::Answered);
    let again = call_owner(st, &client, &urgent.id, "o servidor caiu de novo").await;
    assert!(again.as_ref().is_err_and(|error| error.starts_with("zap_call_owner_already_called")), "{again:?}");
    assert_eq!(zap.bodies("/agente/ligar"), [json!({"motivo": "o servidor caiu"})], "a mesma pendência ligou duas vezes");
}

/// A ligação que o zap nem tocou (sem a ponte de áudio) devolve a vaga: a próxima tentativa liga.
#[tokio::test]
async fn call_owner_that_did_not_ring_can_ring_later() {
    let scene = scene();
    let st = &scene.st;
    let store = store(st);
    store.save_settings(Settings { watch_waiting: true, call_owner_urgent: true, ..Settings::default() }, now()).unwrap();
    let (urgent, _) = store.track_pending(track("slack:C1:1", "Servidor fora do ar", true), now()).unwrap();
    let zap = FakeZap::start().await;
    zap.seen.unbridged.store(1, Ordering::SeqCst);

    let first = call_owner(st, &zap.client(), &urgent.id, "o servidor caiu").await;
    assert!(first.as_ref().is_err_and(|error| error.starts_with("zap_call_owner_not_rung")), "{first:?}");
    call_owner(st, &zap.client(), &urgent.id, "o servidor caiu").await.expect("a vaga voltou e a ligação saiu");
    assert_eq!(zap.bodies("/agente/ligar").len(), 2);
}

/// O fim da ligação de outra pessoa: a transcrição vai ao zap e ao diário, e o recado vira pendência e aviso ao dono.
#[tokio::test]
async fn call_end_saves_the_transcript_and_the_message_becomes_a_pending_and_a_notice() {
    let scene = scene();
    let st = &scene.st;
    let store = store(st);
    store.save_settings(Settings { watch_waiting: true, ..Settings::default() }, now()).unwrap();
    let zap = FakeZap::start().await;
    let (notice, mut notices) = notices();
    let talk = Talk {
        transcript: vec![said(Speaker::Person, "Aqui é o Bruno: o servidor da loja caiu", 0), said(Speaker::Agent, "Anotado, Bruno.", 1500)],
        failure: None,
    };

    finish(st, &zap.client(), &*notice, &call_from(OTHER, CallMode::Message), None, talk, now()).await;

    let expected = json!({"id": "C1", "itens": [
        {"quem": "pessoa", "texto": "Aqui é o Bruno: o servidor da loja caiu", "em_ms": 0},
        {"quem": "agente", "texto": "Anotado, Bruno.", "em_ms": 1500},
    ]});
    assert_eq!(zap.bodies("/agente/chamadas/transcricao"), [expected], "a transcrição não chegou ao zap");
    let entry = journal_with(&store, "zap-call:C1").expect("a ligação entrou no diário");
    assert!(entry.findings.as_deref().is_some_and(|text| text.contains("o servidor da loja caiu")), "{entry:?}");
    let pending = store.tracked_pendings(now()).unwrap().into_iter().find(|pending| pending.key == "zap-call:C1")
        .expect("o recado virou pendência");
    assert!(pending.quote.as_deref().is_some_and(|quote| quote.contains("o servidor da loja caiu")), "{pending:?}");
    assert_eq!(pending.who.as_deref(), Some("5511999990012"));
    let told = notices.try_recv().expect("o dono soube do recado");
    assert!(told.contains("o servidor da loja caiu"), "{told}");
}

/// O fim da ligação com o dono vai ao diário sem virar pendência, e a voz que não abriu é contada a ele.
#[tokio::test]
async fn call_end_with_the_owner_keeps_the_diary_without_a_pending_and_tells_the_failure() {
    let scene = scene();
    let st = &scene.st;
    let store = store(st);
    store.save_settings(Settings { watch_waiting: true, ..Settings::default() }, now()).unwrap();
    let zap = FakeZap::start().await;
    let (notice, mut notices) = notices();

    finish(st, &zap.client(), &*notice, &call_from(OWNER, CallMode::Owner), None, Talk::failed("o agy não está instalado".into()), now()).await;

    assert!(zap.bodies("/agente/chamadas/transcricao").is_empty(), "sem fala não há transcrição");
    assert!(store.tracked_pendings(now()).unwrap().iter().all(|pending| pending.key != "zap-call:C1"), "a ligação do dono virou recado");
    let entry = journal_with(&store, "zap-call:C1").expect("a ligação entrou no diário");
    assert_eq!(entry.status, JournalStatus::Failed);
    let told = notices.try_recv().expect("o dono soube que a voz não abriu");
    assert!(told.contains("o agy não está instalado"), "{told}");
}

/// O `started` e o `ended` voltam sem esperar o trabalho da ligação, que roda à parte; a ligação que acabou antes da vez
/// dela fecha sem abrir a voz.
#[tokio::test]
async fn call_started_and_ended_return_before_the_call_work() {
    let scene = scene();
    let st = &scene.st;
    store(st).save_settings(Settings { watch_waiting: true, ..Settings::default() }, now()).unwrap();
    let zap = FakeZap::start().await;
    let (notice, mut notices) = notices();
    let voice = Arc::new(AssistantVoice::new(st, zap.client(), notice));
    // A vez presa pelo teste: o trabalho da ligação não começa até ela soltar.
    let held = voice.turn.clone().lock_owned().await;
    let (line, _heard, _speech) = CallLine::standalone();
    let (returned_tx, returned) = std::sync::mpsc::channel();
    let (runtime, caller) = (tokio::runtime::Handle::current(), voice.clone());
    let thread = std::thread::spawn(move || {
        let _entered = runtime.enter();
        caller.started(call_from(OTHER, CallMode::Message), line);
        caller.ended("C1", CallEnd::HungUp);
        let _ = returned_tx.send(());
    });
    let back = tokio::task::spawn_blocking(move || returned.recv_timeout(CEILING)).await.unwrap();
    assert!(back.is_ok(), "started e ended esperaram o trabalho da ligação");
    thread.join().unwrap();
    drop(held);
    let told = tokio::time::timeout(CEILING, notices.recv()).await.expect("a ligação não terminou").expect("aviso ao dono");
    assert!(told.contains("5511999990012"), "{told}");
    assert!(crate::zap_update::manager(st).live_call().is_none(), "a ligação que acabou antes da vez não fica na tela");
}

/// A ligação no ar aparece na tela do número de agente com a voz que atende, o modo e o nome da agenda do zap (o `@lid`
/// com o número vale), e soltar o anúncio a tira.
#[tokio::test]
async fn call_on_air_shows_on_the_agent_screen_with_the_contact_name() {
    let scene = scene();
    let st = &scene.st;
    let zap = FakeZap::start().await;
    let screen = crate::zap_update::manager(st);

    let on_air = OnAir::announce(st, &zap.client(), &call_from(OTHER, CallMode::Message), CallVoice::Gemini, now());
    let live = screen.live_call().expect("a ligação no ar aparece");
    assert_eq!((live.contact.as_str(), live.started_at, live.voice, live.mode), (OTHER, now(), LiveVoice::Gemini, CallMode::Message));
    let named = async {
        while screen.live_call().is_some_and(|call| call.name.is_empty()) {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(CEILING, named).await.expect("o nome da agenda chegou");
    assert_eq!(screen.live_call().map(|call| call.name).as_deref(), Some("Bruno Fictício"));
    drop(on_air);
    assert!(screen.live_call().is_none(), "soltar o anúncio tira a ligação da tela");
}

/// Até uma ligação aparecer na tela do número de agente.
async fn on_screen(screen: &hangar_zap::ZapManager) {
    while screen.live_call().is_none() {
        tokio::task::yield_now().await;
    }
}

/// A ligação que espera a vez (a anterior ainda salva a transcrição) já aparece na tela, e o desligar a acha. Depois de a
/// voz parar e pedir o desligar, que ainda toca a fala que sobrou, a tira fica até o `ended` da ponte; sem ele, o motor
/// solto (a ponte parou) a tira.
#[tokio::test]
async fn call_on_air_shows_while_it_waits_its_turn_and_stays_until_the_bridge_ends_it() {
    // Sem `agy` no PATH: a voz do recado para logo e pede o desligar.
    let scene = scene_with(|st| {
        st.accounts.env.base.insert("PATH".to_owned(), String::new());
    });
    let st = &scene.st;
    store(st).save_settings(Settings { watch_waiting: true, ..Settings::default() }, now()).unwrap();
    let zap = FakeZap::start().await;
    let screen = crate::zap_update::manager(st);
    let (notice, mut notices) = notices();
    let voice = AssistantVoice::new(st, zap.client(), notice);

    let held = voice.turn.clone().lock_owned().await;
    let (line, _heard, speech) = CallLine::standalone();
    voice.started(call_from(OTHER, CallMode::Message), line);
    tokio::time::timeout(CEILING, on_screen(&screen)).await.expect("a ligação que espera a vez aparece na tela");
    drop(held);
    let told = tokio::time::timeout(CEILING, notices.recv()).await.expect("a voz parou").expect("aviso ao dono");
    assert!(told.contains("agent_call_no_agy"), "{told}");
    assert!(speech.hang_up_requested(), "a voz que parou pede o desligar");
    assert!(screen.live_call().is_some(), "a tira fica enquanto o desligar toca a fala que sobrou");
    voice.ended("C1", CallEnd::ByEngine);
    assert!(screen.live_call().is_none(), "o ended da ponte a tira");

    let (line, _heard, _speech) = CallLine::standalone();
    voice.started(CallStart { id: "C2".into(), ..call_from(OTHER, CallMode::Message) }, line);
    tokio::time::timeout(CEILING, on_screen(&screen)).await.expect("a ligação seguinte aparece na tela");
    tokio::time::timeout(CEILING, notices.recv()).await.expect("a voz parou").expect("aviso ao dono");
    drop(voice);
    assert!(screen.live_call().is_none(), "o motor solto sem o ended tira a ligação da tela");
}

/// O `/voice live` digitado enquanto o `agy` sobe se perde: ele é repetido até o microfone e o alto-falante ligarem.
#[tokio::test(start_paused = true)]
async fn voice_command_is_typed_again_until_the_microphone_and_the_speaker_are_on() {
    let (agy, mut links) = watch::channel(hangar_agy_mic::Links::default());
    let typed = AtomicUsize::new(0);
    let on = gemini::turn_on(&mut links, || async {
        if typed.fetch_add(1, Ordering::SeqCst) == 2 {
            agy.send_replace(hangar_agy_mic::Links { microphone: true, speaker: true });
        }
        Ok(())
    }).await;
    assert_eq!((on, typed.load(Ordering::SeqCst)), (Ok(true), 3));
}

/// Com o microfone já ligado, a voz está abrindo: o comando não é digitado de novo enquanto falta o alto-falante.
#[tokio::test(start_paused = true)]
async fn voice_command_is_not_typed_over_a_voice_that_is_opening() {
    let (agy, mut links) = watch::channel(hangar_agy_mic::Links::default());
    let typed = AtomicUsize::new(0);
    let on = gemini::turn_on(&mut links, || async {
        typed.fetch_add(1, Ordering::SeqCst);
        agy.send_replace(hangar_agy_mic::Links { microphone: true, speaker: false });
        Ok(())
    }).await;
    assert_eq!((on, typed.load(Ordering::SeqCst)), (Ok(false), 1));
}

/// Sem o `agy` ligar a voz, a espera acaba no prazo; com o terminal dele fora, na hora e com o motivo.
#[tokio::test(start_paused = true)]
async fn voice_that_never_turns_on_ends_the_wait() {
    let (_agy, mut links) = watch::channel(hangar_agy_mic::Links::default());
    assert_eq!(gemini::turn_on(&mut links, || async { Ok(()) }).await, Ok(false));
    let gone = gemini::turn_on(&mut links, || async { Err("o tmux saiu".to_owned()) }).await;
    assert_eq!(gone, Err("o tmux saiu".to_owned()));
}
