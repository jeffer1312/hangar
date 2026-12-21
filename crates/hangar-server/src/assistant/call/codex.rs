//! A voz do Codex na ligação: o realtime do `codex app-server` na conta Codex que o dono escolheu, com o servidor como
//! par WebRTC (`hangar_voice::line`). Sem ferramentas: a conversa é a voz com o contexto da ligação nas instruções, e os
//! pedidos que o app-server manda têm resposta na hora, porque ninguém aprova nada numa ligação.
use std::path::Path;
use std::sync::Arc;

use hangar_api::assistant::Settings;
use hangar_voice::line::{self, LineCall, LineOptions, RtcEvent};
use hangar_voice::rpc::{Incoming, Rpc};
use hangar_zap::{CallLine, Speaker};
use serde_json::{Map, Value, json};

use super::context::Prepared;
use super::{EndSignal, Ended, Talk, Transcript, ended};
use crate::routes::AppState;

/// A pasta vazia onde a thread da ligação roda, dentro de `~/.hangar`.
const WORKSPACE: &str = "agent-call/codex";

/// A ligação inteira no realtime, até o zap encerrar ou a voz cair. Sem a conta Codex escolhida, ou com a que a máquina
/// não tem, a ligação desliga e o motivo vai ao dono: nunca cai na conta padrão.
pub(super) async fn talk(st: &Arc<AppState>, settings: &Settings, prepared: &Prepared, call_line: CallLine, end: &mut EndSignal) -> Talk {
    let CallLine { heard, speech } = call_line;
    let Some(account) = line::codex_account(settings) else {
        speech.hang_up();
        return Talk::failed("a voz do Codex está escolhida sem uma conta Codex na configuração do Assistente".to_owned());
    };
    let spawn = match st.voice.spawn_for(st, account).await {
        Ok(spawn) => spawn,
        Err(code) => {
            speech.hang_up();
            return Talk::failed(format!("a conta Codex {account} da ligação não abriu ({code})"));
        }
    };
    let workspace = st.hangar_dir.join(WORKSPACE);
    if let Err(error) = std::fs::create_dir_all(&workspace) {
        speech.hang_up();
        return Talk::failed(format!("a pasta da ligação do Codex não abriu ({error})"));
    }
    let options = LineOptions { thread: thread_start(&prepared.instructions, &workspace), realtime: realtime_start(&prepared.instructions) };
    let voice = speech.clone();
    let call = match line::start(spawn, options, heard, move |pcm: &[i16]| voice.speak(pcm)).await {
        Ok(call) => call,
        Err(failure) => {
            speech.hang_up();
            return Talk::failed(format!("o realtime do Codex não abriu ({failure:?})"));
        }
    };
    let mut transcript = Transcript::new();
    let outcome = converse(&call, &mut transcript, end).await;
    call.stop().await;
    if outcome == Ended::ByVoice {
        speech.hang_up();
    }
    Talk { transcript: transcript.lines, failure: None }
}

/// O `thread/start` da ligação: efêmera, sem shell, sem arquivos, sem web e sem as extensões da conta (o `line::start`
/// desliga os MCP e os plugins dela pelo nome).
fn thread_start(instructions: &str, workspace: &Path) -> Value {
    json!({"ephemeral": true, "cwd": workspace.to_string_lossy(), "sandbox": "read-only", "approvalPolicy": "never",
        "baseInstructions": instructions, "dynamicTools": [],
        "config": {"features.shell_tool": false, "features.unified_exec": false, "features.apps": false, "agents.enabled": false,
            "features.hooks": false, "features.multi_agent": false, "features.js_repl": false, "features.memories": false,
            "features.apply_patch_freeform": false, "features.view_image": false, "skills.include_instructions": false,
            "web_search": "disabled", "project_doc_max_bytes": 0}})
}

/// O `thread/realtime/start` menos o que o `line::start` põe: a voz fala pelo texto da ligação.
fn realtime_start(instructions: &str) -> Map<String, Value> {
    let mut realtime = Map::new();
    realtime.insert("prompt".to_owned(), json!(instructions));
    realtime.insert("includeStartupContext".to_owned(), json!(false));
    realtime
}

/// Esvazia o que o app-server e o par mandam até a ligação acabar.
async fn converse(call: &LineCall, transcript: &mut Transcript, end: &mut EndSignal) -> Ended {
    loop {
        tokio::select! {
            () = ended(end) => return Ended::ByZap,
            item = call.incoming.recv() => match item {
                Ok(Incoming::Exited) | Err(_) => {
                    tracing::warn!("app-server da ligação do agente saiu; ligação desligada");
                    return Ended::ByVoice;
                }
                Ok(item) => answer(&call.rpc, item, transcript).await,
            },
            event = call.events.recv() => match event {
                Ok(RtcEvent::Connected) => tracing::info!("voz do Codex ligada na ligação do agente"),
                Ok(RtcEvent::Levels(..)) => {}
                Ok(RtcEvent::Closed) | Err(_) => return Ended::ByVoice,
                Ok(RtcEvent::Failed(error)) => {
                    tracing::warn!(?error, "o par WebRTC da ligação do agente caiu; ligação desligada");
                    return Ended::ByVoice;
                }
            },
        }
    }
}

/// O pedido do app-server recusado na hora e a fala final de cada lado na transcrição.
pub(super) async fn answer(rpc: &Rpc, item: Incoming, transcript: &mut Transcript) {
    match item {
        Incoming::Request { id, method, .. } => {
            let reply = match method.as_str() {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => json!({"decision": "decline"}),
                "execCommandApproval" | "applyPatchApproval" => json!({"decision": "denied"}),
                "mcpServer/elicitation/request" => json!({"action": "decline", "content": null, "_meta": null}),
                "item/tool/requestUserInput" => json!({"answers": {}}),
                "item/tool/call" => json!({"success": false, "contentItems": [{"type": "inputText", "text": "Nesta ligação não há ferramentas."}]}),
                _ => json!({}),
            };
            if let Err(error) = rpc.respond(id, reply).await {
                tracing::debug!(?error, %method, "resposta ao app-server da ligação não saiu");
            }
        }
        Incoming::Notification { method, params } if method == "thread/realtime/transcript/done" => {
            let who = match params["role"].as_str() {
                Some("user") => Speaker::Person,
                Some("assistant") => Speaker::Agent,
                _ => return,
            };
            transcript.push(who, params["text"].as_str().unwrap_or_default());
        }
        Incoming::Notification { .. } | Incoming::Exited => {}
    }
}
