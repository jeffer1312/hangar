//! O marcador só evita consultas sem busca ativa. A autorização é sempre do servidor.
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::marker;

/// Pedido maior que isto fica sem busca: o servidor confere o texto inteiro, e um pedaço esconderia dele
/// o segredo ou o texto injetado que ficou de fora.
const PROMPT_BYTES: usize = 64 * 1024;

/// Recebe o ID nativo do turno em cada evento da conversa principal.
/// Só devolve contexto na pausa após uma ferramenta desse mesmo turno.
pub fn recall(
    dir: &Path,
    sid: &str,
    name: &str,
    turn: Option<&str>,
    prompt: Option<&str>,
    request: impl FnOnce(Value) -> Option<Value>,
) -> Option<String> {
    if !valid_id(sid) {
        return None;
    }
    let file = dir.join(format!("{sid}.json"));
    let turn = turn.filter(|id| valid_id(id));
    let read = || fs::read(&file);
    let active = match read() {
        // null registra o consumo sem guardar o pedido nem o contexto.
        Ok(bytes) => serde_json::from_slice::<Option<String>>(&bytes).ok()??,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && name == "UserPromptSubmit" => {
            let turn = turn?;
            let query = prompt?;
            if query.len() > PROMPT_BYTES || query.trim().is_empty() || query.contains('\0') {
                return None;
            }
            let reply = request(json!({"action":"recall_start", "turn_id":turn, "query":query}));
            // Sem recibo, o servidor ainda pode ter iniciado a busca. Stop precisa conseguir cancelá-la.
            if reply
                .as_ref()
                .is_none_or(|value| value["accepted"] != false)
            {
                fs::create_dir_all(dir).ok()?;
                marker::write(dir, sid, &serde_json::to_vec(turn).ok()?).ok()?;
            }
            return None;
        }
        _ => return None,
    };

    // Um cancelamento pode não gerar Stop. Mesmo um prompt sem texto encerra a busca anterior.
    let same = turn == Some(active.as_str());
    if (name == "Stop" && same) || (name == "UserPromptSubmit" && !same) {
        let _ = marker::write(dir, sid, b"null");
        request(json!({"action":"recall_stop", "turn_id":active}))?;
        return None;
    }
    if name != "PostToolUse" || !same {
        return None;
    }
    let reply = request(json!({"action":"recall_take", "turn_id":active}))?;
    let content = super::context_text(&reply);
    // Uma resposta vazia pode ser de outra ferramenta enquanto a primeira ainda recebe o contexto.
    if reply["pending"] == true
        || (content.is_none() && reply["finished_without_match"] != true)
        || serde_json::from_slice::<String>(&read().ok()?).ok()? != active
    {
        return None;
    }
    marker::write(dir, sid, b"null").ok()?;
    content
}

/// A mensagem nova já foi atendida de outro jeito: cancela a busca que um turno interrompido deixou aberta.
pub fn drop_previous(dir: &Path, sid: &str, request: impl FnOnce(Value) -> Option<Value>) {
    if !valid_id(sid) {
        return;
    }
    let marked = fs::read(dir.join(format!("{sid}.json"))).ok();
    if let Some(Some(active)) = marked.and_then(|bytes| serde_json::from_slice::<Option<String>>(&bytes).ok()) {
        let _ = marker::write(dir, sid, b"null");
        request(json!({"action":"recall_stop", "turn_id":active}));
    }
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reject(_: Value) -> Option<Value> {
        panic!("não deveria consultar o servidor")
    }

    fn handle(
        dir: &Path,
        sid: &str,
        name: &str,
        event: &Value,
        request: impl FnOnce(Value) -> Option<Value>,
    ) -> Option<String> {
        recall(
            dir,
            sid,
            name,
            event["prompt_id"].as_str(),
            event["prompt"].as_str(),
            request,
        )
    }

    fn start(context: &Path) -> Value {
        let event = json!({"prompt_id":"turn-1", "prompt":"Como tratar a troca de conta?"});
        assert!(
            handle(context, "sid", "UserPromptSubmit", &event, |body| {
                assert_eq!(
                    body,
                    json!({"action":"recall_start", "turn_id":"turn-1", "query":event["prompt"]})
                );
                Some(json!({"accepted":true}))
            })
            .is_none()
        );
        event
    }

    #[test]
    fn memory_hook_only_takes_a_ready_result_on_the_original_turn() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = temp.path();
        let event = start(ctx);
        assert!(handle(ctx, "sid", "UserPromptSubmit", &event, reject).is_none());
        let other = json!({"prompt_id":"turn-2"});
        assert!(handle(ctx, "sid", "PostToolUse", &other, reject).is_none());
        assert!(handle(ctx, "sid", "Stop", &other, reject).is_none());
        assert!(handle(ctx, "another", "PostToolUse", &event, reject).is_none());
        let take = |reply| {
            handle(ctx, "sid", "PostToolUse", &event, |body| {
                assert_eq!(body, json!({"action":"recall_take","turn_id":"turn-1"}));
                Some(reply)
            })
        };
        assert!(take(json!({"pending":true})).is_none());
        assert_eq!(
            take(json!({"context":"Histórico"})).as_deref(),
            Some("Histórico")
        );
        assert!(handle(ctx, "sid", "PostToolUse", &event, reject).is_none());
        assert!(handle(ctx, "sid", "UserPromptSubmit", &other, reject).is_none());
    }

    #[test]
    fn memory_hook_sends_long_and_multiline_prompts() {
        let temp = tempfile::tempdir().unwrap();
        let sent = |sid: &str, prompt: &str| {
            let mut query = String::new();
            let event = json!({"prompt_id":"turn-1", "prompt":prompt});
            handle(temp.path(), sid, "UserPromptSubmit", &event, |body| {
                query = body["query"].as_str().unwrap().to_owned();
                Some(json!({"accepted":true}))
            });
            query
        };
        let lines = format!("Troca de conta:\n{}", "- passo\n".repeat(500));
        assert_eq!(sent("lines", &lines), lines);
        assert_eq!(sent("limit", &"a".repeat(PROMPT_BYTES)).len(), PROMPT_BYTES);
        assert_eq!(sent("over", &"a".repeat(PROMPT_BYTES + 1)), "");
    }

    #[test]
    fn memory_hook_stops_even_if_the_next_prompt_is_unusable() {
        for name in ["Stop", "UserPromptSubmit"] {
            let temp = tempfile::tempdir().unwrap();
            let ctx = temp.path();
            let event = start(ctx);
            let next = json!({"prompt_id":"turn-2", "prompt":" "});
            let end = if name == "Stop" { &event } else { &next };
            let mut stopped = false;
            assert!(
                handle(ctx, "sid", name, end, |body| {
                    assert_eq!(body, json!({"action":"recall_stop","turn_id":"turn-1"}));
                    stopped = true;
                    Some(json!({"accepted":true}))
                })
                .is_none()
            );
            assert!(stopped);
            assert!(handle(ctx, "sid", "PostToolUse", &event, reject).is_none());
        }
    }

    #[test]
    fn memory_hook_take_parallel_empty_take_preserves_the_winning_delivery() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = temp.path();
        let event = start(ctx);
        let result = handle(ctx, "sid", "PostToolUse", &event, |_| {
            let other = handle(ctx, "sid", "PostToolUse", &event, |_| {
                Some(json!({"context":"", "pending":false}))
            });
            assert!(other.is_none());
            Some(json!({"context":"Histórico"}))
        });
        assert_eq!(result.as_deref(), Some("Histórico"));
        assert!(handle(ctx, "sid", "PostToolUse", &event, reject).is_none());
    }

    #[test]
    fn memory_hook_take_transport_failure_keeps_the_turn_until_stop() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = temp.path();
        let event = start(ctx);
        assert!(handle(ctx, "sid", "PostToolUse", &event, |_| None).is_none());
        let mut stopped = false;
        handle(ctx, "sid", "Stop", &event, |body| {
            assert_eq!(body, json!({"action":"recall_stop", "turn_id":"turn-1"}));
            stopped = true;
            Some(json!({"accepted":true}))
        });
        assert!(stopped);
        assert!(handle(ctx, "sid", "PostToolUse", &event, reject).is_none());
    }

    #[test]
    fn memory_hook_take_stops_checking_after_a_confirmed_miss() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = temp.path();
        let event = start(ctx);
        let result = handle(ctx, "sid", "PostToolUse", &event, |_| {
            Some(json!({"context":"", "finished_without_match":true}))
        });
        assert!(result.is_none());
        assert!(handle(ctx, "sid", "PostToolUse", &event, reject).is_none());
    }

    #[test]
    fn memory_hook_drops_a_response_when_stop_arrives_during_delivery() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = temp.path();
        let event = start(ctx);
        let result = handle(ctx, "sid", "PostToolUse", &event, |_| {
            handle(ctx, "sid", "Stop", &event, |_| {
                Some(json!({"accepted":true}))
            });
            Some(json!({"context":"Histórico vencido"}))
        });
        assert!(result.is_none());
    }

    #[test]
    fn memory_hook_ignores_unsafe_identity_or_absent_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = temp.path();
        for event in [
            json!({"prompt":"pedido"}),
            json!({"prompt_id":"turn-1"}),
            json!({"prompt_id":"turn-1","prompt":"  "}),
        ] {
            assert!(handle(ctx, "sid", "UserPromptSubmit", &event, reject).is_none());
        }
        let event = json!({"prompt_id":"turn-1","prompt":"pedido"});
        assert!(handle(ctx, "../sid", "UserPromptSubmit", &event, reject).is_none());
    }
    #[test]
    fn memory_hook_retains_the_cancel_handle_when_the_start_reply_is_lost() {
        let temp = tempfile::tempdir().unwrap();
        recall(
            temp.path(),
            "sid",
            "UserPromptSubmit",
            Some("id"),
            Some("conferir agendamento"),
            |_| None,
        );
        let mut stop = None;
        recall(temp.path(), "sid", "Stop", Some("id"), None, |call| {
            stop = Some(call);
            None
        });
        assert_eq!(stop, Some(json!({"action":"recall_stop","turn_id":"id"})));
    }
}
