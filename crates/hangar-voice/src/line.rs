//! A voz do Codex na ligação do número de agente: o servidor é o par WebRTC do realtime (não há aparelho) e troca PCM
//! s16 a 16 kHz com a ponte da ligação. Quem a embrulha no motor de voz da ligação escolhe o contexto e atende as
//! notificações e os pedidos do app-server.
use super::call::{Spawn, VoiceFailure, rpc_failure, sdp_answer};
use super::rpc::{Incoming, Rpc, handshake};
use hangar_api::assistant::{CallVoice, Settings};
use hangar_webrtc::{Offer, PcmPort, RtcError};
pub use hangar_webrtc::RtcEvent;
use serde_json::{Map, Value, json};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::thread::JoinHandle;
use tokio::sync::mpsc;

/// A taxa do áudio da ligação, nos dois sentidos.
pub const LINE_RATE: u32 = 16_000;

/// A conta Codex da ligação (o `id` do catálogo, que o app-server sobe como o da voz ao vivo): só com a voz do Codex.
pub fn codex_account(settings: &Settings) -> Option<&str> {
    match settings.call_voice { CallVoice::Codex => settings.call_voice_account.as_deref(), CallVoice::Gemini => None }
}

pub struct LineOptions {
    /// O `thread/start` da conversa (instruções, ferramentas, pasta).
    pub thread: Value,
    /// O `thread/realtime/start` menos a thread, a versão e o transporte, que são daqui (prompt, voz, itens iniciais).
    pub realtime: Map<String, Value>,
}

/// Uma ligação com a voz do Codex. Largar derruba o app-server e o par.
pub struct LineCall {
    pub rpc: Rpc,
    /// O que o app-server manda depois da resposta SDP.
    pub incoming: async_channel::Receiver<Incoming>,
    pub thread: String,
    /// `Connected` e, por fim, `Closed` ou `Failed`.
    pub events: async_channel::Receiver<RtcEvent>,
    stop: Arc<AtomicBool>,
    peer: Option<JoinHandle<()>>,
}

impl LineCall {
    /// Encerra o par e espera a thread dele terminar.
    pub async fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(peer) = self.peer.take() && !matches!(tokio::task::spawn_blocking(move || peer.join()).await, Ok(Ok(()))) {
            super::log("line rtc thread join failed (panic)");
        }
    }
}

impl Drop for LineCall { fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); } }

/// Abre a conversa falada da ligação: `heard` é o que chega do WhatsApp e `speak` recebe a fala, os dois em PCM a
/// [`LINE_RATE`]. Volta com a mídia ainda conectando.
pub async fn start(spawn: Spawn, options: LineOptions, heard: mpsc::Receiver<Vec<i16>>, speak: impl FnMut(&[i16]) + Send + 'static)
    -> Result<LineCall, VoiceFailure> {
    start_with(spawn, options, heard, speak, hangar_webrtc::offer).await
}

async fn start_with(spawn: Spawn, options: LineOptions, heard: mpsc::Receiver<Vec<i16>>, speak: impl FnMut(&[i16]) + Send + 'static,
    make_offer: fn() -> Result<Offer, RtcError>) -> Result<LineCall, VoiceFailure> {
    let (rpc, incoming) = spawn().await.map_err(rpc_failure)?;
    let config = handshake(&rpc).await.map_err(rpc_failure)?;
    let started = rpc.request("thread/start", extensions_off(options.thread, &config)).await.map_err(rpc_failure)?;
    let thread = started["thread"]["id"].as_str().unwrap_or_default().to_owned();
    let offer = tokio::task::spawn_blocking(make_offer).await.map_err(|_| VoiceFailure::Network)?.map_err(|_| VoiceFailure::Network)?;
    let mut realtime = options.realtime;
    realtime.extend([("threadId".to_owned(), json!(thread)), ("version".to_owned(), json!("v3")), ("outputModality".to_owned(), json!("audio")),
        ("transport".to_owned(), json!({"type": "webrtc", "sdp": &offer.sdp}))]);
    rpc.request("thread/realtime/start", Value::Object(realtime)).await.map_err(rpc_failure)?;
    let answer = sdp_answer(&incoming, &thread, &mut None).await?;
    super::log(format!("line sdp answer received bytes={}", answer.len()));
    let (rtc_tx, rtc_rx) = async_channel::unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let peer = hangar_webrtc::run(offer, answer, move || Ok(PcmPort::new(LINE_RATE, heard, speak)), rtc_tx, stop.clone(),
        |text| super::log(text));
    // Os níveis são para a tela do aparelho: na ligação ninguém os lê, e o canal ilimitado só cresceria.
    let (events_tx, events) = async_channel::unbounded();
    tokio::spawn(async move {
        while let Ok(event) = rtc_rx.recv().await {
            if !matches!(event, RtcEvent::Levels(..)) && events_tx.send(event).await.is_err() { return; }
        }
    });
    Ok(LineCall { rpc, incoming, thread, events, stop, peer: Some(peer) })
}

/// O `thread/start` com os MCP e os plugins da conta desligados pelo nome (`mcp_servers: {}` não desliga nenhum): a ligação
/// fala com quem a voz do Codex atende, e as ferramentas do dono não vão a ela. O que quem chama pôs no `thread/start` (o
/// MCP da ligação) fica como veio.
fn extensions_off(mut thread: Value, config: &Value) -> Value {
    for key in ["mcp_servers", "plugins"] {
        let Some(names) = config[key].as_object().filter(|names| !names.is_empty()) else { continue };
        if !thread["config"].is_object() {
            thread["config"] = json!({});
        }
        for name in names.keys() {
            if thread["config"][key].get(name).is_none() {
                thread["config"][key][name] = json!({"enabled": false});
            }
        }
    }
    thread
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// App-server falso: devolve o que recebeu e, depois do `thread/realtime/start`, manda `after`.
    fn app_server(after: Value) -> (Spawn, mpsc::UnboundedReceiver<Value>) {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let (seen_tx, seen) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let (read, mut write) = tokio::io::split(theirs);
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).unwrap();
                let _ = seen_tx.send(msg.clone());
                let result = match msg["method"].as_str() {
                    Some("config/read") => json!({"config": {}}),
                    Some("thread/start") => json!({"thread": {"id": "t-line"}}),
                    _ => json!({}),
                };
                if msg.get("id").is_some() { write.write_all(format!("{}\n", json!({"id": msg["id"], "result": result})).as_bytes()).await.unwrap(); }
                if msg["method"] == "thread/realtime/start" { write.write_all(format!("{after}\n").as_bytes()).await.unwrap(); }
            }
        });
        let (r, w) = tokio::io::split(ours);
        (Box::new(move || Box::pin(async move { Ok(Rpc::over_lines(r, w)) })), seen)
    }

    fn loopback_offer() -> Result<Offer, RtcError> { hangar_webrtc::offer_on(std::net::IpAddr::from([127, 0, 0, 1])) }

    #[tokio::test]
    async fn the_line_opens_the_realtime_with_its_own_offer_and_hands_the_answer_to_its_peer() {
        // Resposta que não é SDP: o par a recusa, o que prova que ela chegou a ele.
        let (spawn, mut seen) = app_server(json!({"method": "thread/realtime/sdp", "params": {"threadId": "t-line", "sdp": "v=0 sem mídia"}}));
        let options = LineOptions { thread: json!({"ephemeral": true}), realtime: json!({"voice": "sol"}).as_object().unwrap().clone() };
        let (_heard_tx, heard) = mpsc::channel(8);
        let call = start_with(spawn, options, heard, |_: &[i16]| {}, loopback_offer).await.expect("a ligação abre");
        assert_eq!(call.thread, "t-line");
        let mut methods = Vec::new();
        let realtime = loop {
            let msg = seen.recv().await.expect("o app-server recebeu o pedido");
            methods.push(msg["method"].as_str().unwrap_or_default().to_owned());
            if msg["method"] == "thread/start" { assert_eq!(msg["params"], json!({"ephemeral": true}), "o thread/start é o de quem chama"); }
            if msg["method"] == "thread/realtime/start" { break msg["params"].clone(); }
        };
        assert!(methods.starts_with(&["initialize".to_owned()]) && methods.contains(&"thread/start".to_owned()), "{methods:?}");
        assert_eq!((realtime["threadId"].as_str(), realtime["version"].as_str(), realtime["outputModality"].as_str()), (Some("t-line"), Some("v3"), Some("audio")));
        assert_eq!(realtime["voice"], "sol", "os campos de quem chama seguem");
        assert_eq!(realtime["transport"]["type"], "webrtc");
        let sdp = realtime["transport"]["sdp"].as_str().unwrap_or_default();
        assert!(sdp.starts_with("v=0") && sdp.contains("m=audio") && sdp.contains("127.0.0.1"), "a oferta é a do par do servidor: {sdp}");
        let event = tokio::time::timeout(Duration::from_secs(10), call.events.recv()).await.expect("o par respondeu a tempo");
        assert!(matches!(event, Ok(RtcEvent::Failed(RtcError::Answer))), "a resposta do app-server foi ao par");
        call.stop().await;
    }

    #[test]
    fn the_line_thread_turns_off_every_mcp_and_plugin_of_the_account() {
        let config = json!({"mcp_servers": {"hangar": {"command": "hangar-mcp"}, "github": {"url": "https://x"}}, "plugins": {"gmail": {}}});
        let thread = extensions_off(json!({"ephemeral": true, "config": {"features.shell_tool": false}}), &config);
        assert_eq!(thread["config"]["mcp_servers"]["hangar"], json!({"enabled": false}));
        assert_eq!(thread["config"]["mcp_servers"]["github"], json!({"enabled": false}));
        assert_eq!(thread["config"]["plugins"]["gmail"], json!({"enabled": false}));
        assert_eq!(thread["config"]["features.shell_tool"], false, "o resto do config de quem chama fica");
        assert_eq!(extensions_off(json!({"ephemeral": true}), &json!({})), json!({"ephemeral": true}), "sem extensão na conta, nada muda");
    }

    /// O MCP da ligação que quem chama pôs fica, mesmo com o mesmo nome na conta; o `hangar` da conta cai como os outros.
    #[test]
    fn the_line_thread_keeps_the_call_mcp_and_still_turns_off_the_hangar_one() {
        let config = json!({"mcp_servers": {"hangar": {"url": "http://127.0.0.1:8765/mcp/"}, "ligacao": {"url": "https://x"}}});
        let ours = json!({"enabled": true, "command": "/opt/hangar-server", "args": ["mcp-stdio", "--call", "/c/mcp-call.json"]});
        let thread = extensions_off(json!({"config": {"mcp_servers": {"ligacao": ours.clone()}}}), &config);
        assert_eq!(thread["config"]["mcp_servers"]["ligacao"], ours);
        assert_eq!(thread["config"]["mcp_servers"]["hangar"], json!({"enabled": false}), "o MCP hangar inteiro não vai à ligação");
    }

    #[test]
    fn the_line_account_counts_only_with_the_codex_voice() {
        let with = |call_voice| Settings { call_voice, call_voice_account: Some("trabalho".to_owned()), ..Settings::default() };
        assert_eq!(codex_account(&with(CallVoice::Codex)), Some("trabalho"));
        assert_eq!(codex_account(&with(CallVoice::Gemini)), None, "na voz do Gemini a conta guardada não abre o Codex");
    }
}
