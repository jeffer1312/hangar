//! Comandos do compositor executados na conversa vinculada ao ator Codex.

use serde_json::{Value, json};

use super::{ClientRequest, Effect, Engine, Rpc, RuntimeError, error, wire};
use crate::runtime::protocol::Disposition;

impl Engine {
    pub(super) fn slash_command(
        &mut self,
        id: String,
        text: &str,
        effects: &mut Vec<Effect>,
    ) -> Result<(), RuntimeError> {
        let (name, args) = text
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((text.trim(), ""));
        let args = args.trim();
        let usable = if self.headless {
            self.ready
        } else {
            self.connected
        };
        if !usable || self.thread_id.is_empty() {
            return Err(error("Aguarde o Codex abrir a conversa e tente novamente."));
        }
        let thread_id = self.thread_id.clone();
        let (request, next) = match (name, args) {
            ("/pwd" | "/cwd", "") => (self.thread_read(false), json!({"kind":"slash_pwd"})),
            ("/pwd" | "/cwd", _) => return Err(error("Use /pwd ou /cwd sem argumentos.")),
            ("/goal", "") => (
                ClientRequest::ThreadGoalGet(wire::ThreadGoalGetParams { thread_id }),
                json!({"kind":"slash_goal"}),
            ),
            ("/goal", args) => {
                // Serializa alterações feitas no compositor, inclusive a consulta que precede a criação.
                if self.rpc.values().any(|rpc| {
                    rpc.params["threadId"] == self.thread_id.as_str()
                        && !rpc.timed_out
                        && (matches!(rpc.method.as_str(), "thread/goal/set" | "thread/goal/clear")
                            || rpc
                                .continuation
                                .as_ref()
                                .is_some_and(|next| next["objective"].is_string()))
                }) {
                    return Err(error("Já há uma alteração de meta em andamento."));
                }
                let (action, value) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
                match (action.to_ascii_lowercase().as_str(), value.trim()) {
                    ("pause", "") => (
                        goal_set(thread_id, None, Some("paused")),
                        json!({"kind":"slash_goal"}),
                    ),
                    ("resume", "") => (
                        goal_set(thread_id, None, Some("active")),
                        json!({"kind":"slash_goal"}),
                    ),
                    ("clear", "") => (
                        ClientRequest::ThreadGoalClear(wire::ThreadGoalClearParams {
                            thread_id,
                            origin: "user".into(),
                        }),
                        json!({"kind":"slash_goal"}),
                    ),
                    ("edit", "") => {
                        return Err(error("Use /goal edit <meta> para editar a meta atual."));
                    }
                    ("edit", objective) => (
                        ClientRequest::ThreadGoalGet(wire::ThreadGoalGetParams { thread_id }),
                        json!({"kind":"slash_goal","objective":objective,"edit":true}),
                    ),
                    _ => (
                        ClientRequest::ThreadGoalGet(wire::ThreadGoalGetParams { thread_id }),
                        json!({"kind":"slash_goal","objective":args}),
                    ),
                }
            }
            _ => return Err(error("Comando do Codex desconhecido.")),
        };
        self.send(id, request, Some(next), effects);
        Ok(())
    }

    pub(super) fn slash_reply(&mut self, rpc: Rpc, line: &Value, effects: &mut Vec<Effect>) {
        if rpc.timed_out {
            return;
        }
        let next = rpc
            .continuation
            .as_ref()
            .expect("comando local com continuação");
        let result = &line["result"];
        let outcome = if rpc.params["threadId"] != self.thread_id.as_str() {
            Err("A conversa mudou durante o comando.")
        } else if !line["error"].is_null() {
            Err(line["error"]["message"]
                .as_str()
                .unwrap_or("O Codex recusou o comando."))
        } else {
            match (next["kind"].as_str(), rpc.method.as_str()) {
                (Some("slash_pwd"), "thread/read") => self
                    .decode_checked::<wire::ThreadReadResponse>(&rpc.method, result, effects)
                    .filter(|read| read.thread.id == self.thread_id)
                    .and_then(|read| read.thread.cwd.filter(|cwd| !cwd.is_empty()))
                    .map(|cwd| format!("Pasta atual do Codex\n\n{}", code_block(&cwd)))
                    .ok_or("O Codex não confirmou a pasta da conversa."),
                (_, "thread/goal/get") => {
                    let response = self.decode_checked::<wire::ThreadGoalGetResponse>(
                        &rpc.method,
                        result,
                        effects,
                    );
                    match (response, next["objective"].as_str()) {
                        (Some(response), _)
                            if response
                                .goal
                                .as_ref()
                                .is_some_and(|goal| goal.thread_id != self.thread_id) =>
                        {
                            Err("A meta recebida pertence a outra conversa.")
                        }
                        (Some(response), None) => {
                            Ok(response.goal.map_or_else(no_goal, |goal| goal_text(&goal)))
                        }
                        (Some(response), Some(objective)) => {
                            let edit = next["edit"] == true;
                            match (response.goal.is_some(), edit) {
                                (true, false) => Err(
                                    "Já existe uma meta. Use /goal edit <meta> para alterá-la ou /goal clear para removê-la.",
                                ),
                                (false, true) => {
                                    Err("A conversa não tem meta. Use /goal <meta> para criá-la.")
                                }
                                _ => {
                                    let request = goal_set(
                                        self.thread_id.clone(),
                                        Some(objective),
                                        (!edit).then_some("active"),
                                    );
                                    self.send(
                                        rpc.operation_id,
                                        request,
                                        Some(json!({"kind":"slash_goal"})),
                                        effects,
                                    );
                                    return;
                                }
                            }
                        }
                        (None, _) => {
                            Err("O Codex respondeu à consulta da meta em formato desconhecido.")
                        }
                    }
                }
                (_, "thread/goal/set") => self
                    .decode_checked::<wire::ThreadGoalSetResponse>(&rpc.method, result, effects)
                    .filter(|done| {
                        done.goal.thread_id == self.thread_id && !done.goal.objective.is_empty()
                    })
                    .map(|done| goal_text(&done.goal))
                    .ok_or("O Codex não confirmou a alteração da meta."),
                (_, "thread/goal/clear") => self
                    .decode_checked::<wire::ThreadGoalClearResponse>(&rpc.method, result, effects)
                    .filter(|_| result["cleared"].is_boolean())
                    .map(|done| {
                        if done.cleared {
                            "Meta removida.".into()
                        } else {
                            no_goal()
                        }
                    })
                    .ok_or("O Codex não confirmou a remoção da meta."),
                _ => unreachable!("método de comando local desconhecido"),
            }
        };
        let (disposition, payload) = match outcome {
            Ok(text) => {
                self.policy("local_output", json!({"text":text}), effects);
                (Disposition::Accepted, Value::Null)
            }
            Err(message) => (Disposition::Rejected, json!({"error":message})),
        };
        effects.push(Effect::Reply {
            operation_id: rpc.operation_id,
            disposition,
            payload,
        });
    }
}

fn goal_set(thread_id: String, objective: Option<&str>, status: Option<&str>) -> ClientRequest {
    ClientRequest::ThreadGoalSet(wire::ThreadGoalSetParams {
        thread_id,
        origin: "user".into(),
        objective: objective.map(str::to_owned),
        status: status.map(str::to_owned),
    })
}

fn no_goal() -> String {
    "Esta conversa do Codex está sem meta. Use `/goal <meta>` para definir uma.".into()
}

fn goal_text(goal: &wire::ThreadGoal) -> String {
    let status = match goal.status.as_str() {
        "active" => "ativa",
        "paused" => "pausada",
        "complete" => "concluída",
        "blocked" => "bloqueada",
        "budgetLimited" => "no limite de tokens",
        "usageLimited" => "no limite de uso",
        _ => "com estado desconhecido",
    };
    format!(
        "Meta do Codex · {status}\n\n{}",
        code_block(&goal.objective)
    )
}

fn code_block(text: &str) -> String {
    text.lines()
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
