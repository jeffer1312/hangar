//! Rotas do dono das janelas flutuantes do canal IPC externo: clique, dispensa, reabrir pela marca
//! do rodapé e, no aviso de ausência, o reiniciar e a sessão do agente. O estado é o `FloatBoard` da lista; nada vai
//! ao convidado.
use std::{net::SocketAddr, process::Stdio, sync::Arc};

use axum::{extract::{ConnectInfo, Request, State}, http::{Method, StatusCode}, response::Response};
use hangar_ext_channel::{FloatBoard, FloatError, RESTART_WINDOW};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{diag::DiagClient, routes::AppState, session_open::{SessionOpenRequest, server::{Decision, open_owned, reply}},
    session_write::detail};

const MAX_BODY: usize = 4 * 1024;
const OWNER_ONLY: (&str, &str) = ("ext_floats_owner_only", "só o dono age nas janelas dos plugins");

/// As rotas do `routes::router` daqui, para a tabela das rotas do Rust (`owned_routes::rust_route`): o `{op}` do
/// roteador casa qualquer segmento, e a operação desconhecida recebe 404 aqui mesmo, sem repasse.
pub fn matches(method: &Method, path: &str) -> bool {
    *method == Method::POST && path.strip_prefix("/api/ext-floats/").is_some_and(|op| !op.is_empty() && !op.contains('/'))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    plugin: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    action: Option<String>,
}

fn fail(status: StatusCode, code: &str, msg: &str) -> Response { detail(status, code, msg, Value::Null) }

fn refused(error: &FloatError) -> Response {
    let status = match error {
        FloatError::NotFound => StatusCode::NOT_FOUND,
        FloatError::Invalid(_) | FloatError::UnknownAction => StatusCode::UNPROCESSABLE_ENTITY,
        FloatError::NotDismissible | FloatError::ClientOffline | FloatError::NoRestart | FloatError::Restarting
        | FloatError::OpensSession => StatusCode::CONFLICT,
    };
    fail(status, error.code(), &error.to_string())
}

/// `POST /api/ext-floats/{action,dismiss,reopen,restart,help}`: só o dono pelo token, nunca o convidado nem o repasse.
pub async fn route(State(st): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let headers = req.headers().clone();
    let op = req.uri().path().rsplit('/').next().unwrap_or_default().to_owned();
    let mut resp = 'r: {
        if crate::telemetry_routes::guest(&req) {
            break 'r fail(StatusCode::FORBIDDEN, OWNER_ONLY.0, OWNER_ONLY.1);
        }
        if let Err(refused) = st.edge().owner_only(peer, &req, OWNER_ONLY).await { break 'r refused; }
        let parsed = axum::body::to_bytes(req.into_body(), MAX_BODY).await.ok().and_then(|raw| serde_json::from_slice::<Target>(&raw).ok());
        let Some(target) = parsed else { break 'r fail(StatusCode::UNPROCESSABLE_ENTITY, "erro_corpo_invalido", "corpo inválido") };
        if op == "help" { break 'r help(&st, target.plugin).await; }
        break 'r run(&st.list.floats, &st.diag, &op, target);
    };
    crate::routes::cors(&headers, resp.headers_mut());
    resp
}

fn run(board: &FloatBoard, diag: &DiagClient, op: &str, target: Target) -> Response {
    let ok = || crate::session_write::json_response(StatusCode::OK, json!({"ok": true}));
    let id = target.id.as_deref().unwrap_or_default();
    let done = match op {
        "action" => board.action(&target.plugin, id, target.action.as_deref().unwrap_or_default()),
        "dismiss" => board.dismiss(&target.plugin, id),
        "reopen" => board.reopen(&target.plugin, id),
        "restart" => board.begin_restart(&target.plugin).map(|(argv, attempt)| restart(board.clone(), diag.clone(), target.plugin, argv, attempt)),
        _ => return fail(StatusCode::NOT_FOUND, "not_found", "rota inexistente"),
    };
    match done { Ok(()) => ok(), Err(error) => refused(&error) }
}

/// "Corrigir com o agente" do aviso de ausência: o cliente caído não recebe `float.action`, então o Hangar abre a
/// sessão do agente na pasta pessoal, com o pedido de diagnóstico, e o aviso passa a dizer qual é.
async fn help(st: &Arc<AppState>, plugin: String) -> Response {
    let request = match st.list.floats.help(&plugin) { Ok(request) => request, Err(error) => return refused(&error) };
    // A abertura acrescenta `-2`, `-3`… quando o nome está em uso.
    let open = SessionOpenRequest {
        name_base: Some(hangar_session_open_policy::scheduled_base(&format!("{}-ajuda", request.label))),
        cwd: crate::visual::home(st).display().to_string(),
        initial_prompt: Some(request.prompt), ..SessionOpenRequest::default()
    };
    // Tarefa própria: o cliente que desiste no meio não deixa a sessão aberta sem o aviso saber dela.
    let st = st.clone();
    let opened = tokio::spawn(async move {
        let decision = open_owned(&st, open).await;
        if let Decision::Opened(opened) = &decision && let Some(name) = opened.body.get("name").and_then(Value::as_str) {
            st.list.floats.helped(&plugin, name);
        }
        decision
    }).await;
    match opened {
        Ok(Decision::Opened(opened)) => crate::session_write::json_response(StatusCode::OK, json!({"ok": true, "session": opened.body.get("name")})),
        Ok(Decision::Refused(error)) => reply(&error),
        Ok(Decision::NotOurs) | Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "erro_criacao_sessao", "a sessão do agente não abriu"),
    }
}

/// Roda o comando declarado pelo cliente no `register`, sem shell e sem as chaves privadas do servidor.
/// O comando deve terminar logo (pedir ao supervisor do cliente); saída com erro devolve o botão.
fn restart(board: FloatBoard, diag: DiagClient, plugin: String, argv: Vec<String>, attempt: u64) {
    let Some((program, args)) = argv.split_first() else { return };
    let mut command = tokio::process::Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(false);
    for key in hangar_core::terminal_process::PRIVATE_ENV_KEYS { command.env_remove(key); }
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let failed = move |code: &'static str, board: &FloatBoard, diag: &DiagClient, plugin: &str| {
        tracing::warn!(code = "ext_float_restart_failed", reason = code, plugin, "reinício do plugin externo falhou");
        diag.report("rust.ext_channel", "", code, "reinício do plugin externo falhou");
        board.restart_failed(plugin, attempt, code);
    };
    match command.spawn() {
        Err(_) => failed("restart_spawn_failed", &board, &diag, &plugin),
        Ok(mut child) => {
            tokio::spawn(async move {
                match tokio::time::timeout(RESTART_WINDOW, child.wait()).await {
                    Ok(Ok(status)) if status.success() => {}
                    Ok(_) => failed("restart_command_failed", &board, &diag, &plugin),
                    // Preso com o cliente ainda fora: sai antes da próxima tentativa. Com o cliente de volta, o comando
                    // pode ser o próprio cliente, e fica (o tokio colhe a saída dele).
                    Err(_) if !board.is_connected(&plugin) => {
                        // O comando roda no grupo próprio: o que ele abriu sai junto, à força se ignorar o SIGTERM.
                        if let Some(pid) = child.id() {
                            let _ = crate::runtime::process::signal_group(pid);
                            #[cfg(unix)]
                            {
                                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                                if board.is_connected(&plugin) { return; }
                                crate::runtime::process::kill_group(pid);
                            }
                        }
                        let _ = child.kill().await;
                    }
                    Err(_) => {}
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_ext_channel::{ABSENCE_GRACE, AbsenceNotice};

    async fn body(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    // O comando de teste é o `/bin/sh`.
    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn restart_runs_the_declared_command_and_a_failing_one_gives_the_button_back() {
        let board = FloatBoard::default();
        let diag = DiagClient::new();
        let target = |plugin: &str| Target { plugin: plugin.into(), id: None, action: None };
        board.connected("ppc", Some(AbsenceNotice {
            title: "PPC parado".into(),
            detail: None,
            label: None,
            restart: vec!["/bin/sh".into(), "-c".into(), "exit 3".into()],
            restart_label: None,
        }));
        board.disconnected("ppc");
        tokio::time::sleep(ABSENCE_GRACE + std::time::Duration::from_secs(1)).await;
        // O comando é um processo de verdade: com o relógio parado, o prazo do reinício venceria antes da saída dele.
        tokio::time::resume();

        let (status, _) = body(run(&board, &diag, "restart", target("ppc"))).await;
        assert_eq!(status, StatusCode::OK);
        let (status, value) = body(run(&board, &diag, "restart", target("ppc"))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(value["detail"]["code"].as_str().or(value["code"].as_str()), Some("float_restarting"), "{value}");

        let mut view = board.subscribe();
        let failed = view.wait_for(|json| serde_json::from_str::<Value>(json).unwrap()["absent"][0]["restart_error"] == "restart_command_failed");
        tokio::time::timeout(std::time::Duration::from_secs(30), failed).await.expect("o reinício não falhou").unwrap();
        let (status, _) = body(run(&board, &diag, "restart", target("nada"))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn the_operations_are_rust_routes() {
        for op in ["action", "dismiss", "reopen", "restart", "help"] {
            assert!(matches(&Method::POST, &format!("/api/ext-floats/{op}")));
        }
        assert!(!matches(&Method::GET, "/api/ext-floats/action"));
        assert!(!matches(&Method::POST, "/api/ext-floats/a/b"));
    }
}
