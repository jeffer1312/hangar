//! O lado do Connect da tarefa que roda por webhook: endereço, segredo, busca dos avisos guardados e cadastro no GitHub.
//! A regra da fila e do que cada aviso faz é do `hangar-scheduled-tasks`.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use hangar_connect::inbox::{Failure, HookKeys, Inbox};
use hangar_connect_client::{InboxDropped, InboxPage};
use hangar_core::ids::{random_hex, sha256_hex};
use hangar_reviews::cli::{Cli, READ, WRITE, run as cli, run_with_input};
use hangar_scheduled_tasks::webhook::{FilterValue, Notice, Op, Source, Trigger};
use hangar_scheduled_tasks::{Arrival, DispatchHandle, Dropped, Endpoint, EndpointRow, Engine, Error, Schedule, Task, TaskInput, TaskPatch};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use tokio::sync::{Notify, OwnedMutexGuard};

use crate::login_guests::store::Guest;
use crate::mcp::shared_guard;
use crate::routes::AppState;

const FIRST_WAIT: Duration = Duration::from_secs(1);
const MAX_WAIT: Duration = Duration::from_secs(60);
/// Desligar o Connect não espera por um serviço fora do ar.
const LEAVE_WAIT: Duration = Duration::from_secs(5);

/// A busca dos avisos, vista pelas rotas.
#[derive(Default)]
pub(crate) struct Intake {
    /// Criar, trocar e acertar mexem nos mesmos endereços no serviço.
    addresses: Arc<tokio::sync::Mutex<()>>,
    /// Os endereços mudaram aqui, e o serviço precisa ser conferido.
    stale: AtomicBool,
    changed: Notify,
    /// Por que a busca não anda.
    stopped: Mutex<Option<&'static str>>,
}

impl Intake {
    pub(super) fn wake(&self) {
        self.stale.store(true, Ordering::SeqCst);
        self.changed.notify_one();
    }

    fn stop(&self, reason: Option<&'static str>) {
        let previous = std::mem::replace(&mut *self.stopped.lock().unwrap_or_else(PoisonError::into_inner), reason);
        if let Some(reason) = reason.filter(|_| previous != reason) {
            tracing::warn!(code = reason, "avisos de webhook sem busca; nova tentativa em seguida");
        }
    }
}

fn reason(failure: Failure) -> &'static str {
    match failure {
        Failure::Unsupported => "service_old",
        Failure::Pending => "machine_pending",
        Failure::Refused => "machine_refused",
        Failure::AddressTaken => "address_taken",
        Failure::Quota => "hook_quota",
        Failure::Busy => "service_busy",
        Failure::Unreachable => "service_unreachable",
        Failure::Failed => "service_failed",
    }
}

fn refused(reason: &'static str) -> Error {
    let message = match reason {
        "connect_unlinked" => "Ligue esta máquina ao Hangar Connect para receber avisos por webhook.",
        "connect_off" => "A ligação desta máquina com o Hangar Connect não se leu. Ligue-a de novo.",
        "service_old" => "O serviço do Hangar Connect ainda não guarda avisos de webhook.",
        "machine_pending" => "Libere esta máquina na conta do Hangar Connect para receber avisos.",
        "machine_refused" => "A conta do Hangar Connect não reconhece mais esta máquina. Ligue-a de novo.",
        "address_taken" => "O serviço recusou este endereço. Tente de novo para criar outro.",
        "hook_quota" => "Esta máquina chegou ao limite de endereços de webhook.",
        "service_busy" => "O serviço do Hangar Connect pediu para esperar. Tente de novo em instantes.",
        "service_unreachable" => "O serviço do Hangar Connect não respondeu. Nada foi gravado.",
        "keyring_locked" => "O chaveiro do sistema está trancado. Destranque-o e tente de novo.",
        "keyring_lost" => "A chave que abre os avisos sumiu do chaveiro. Troque o endereço e o segredo das tarefas com webhook.",
        "keyring_unsupported" => "Esta máquina não tem chaveiro do sistema para guardar a chave dos avisos.",
        "keyring_unavailable" => "O chaveiro do sistema não respondeu. Tente de novo em instantes.",
        _ => "O serviço do Hangar Connect falhou. Nada foi gravado.",
    };
    Error { status: if matches!(reason, "service_unreachable" | "service_busy" | "service_failed" | "keyring_unavailable") { 503 } else { 409 }, code: reason, message: message.into() }
}

pub(super) fn trigger(input: &TaskInput) -> Option<&Trigger> {
    match &input.schedule {
        Schedule::Webhook(trigger) => Some(trigger),
        _ => None,
    }
}

/// O endereço recebe da internet e gasta na conta do dono: só ele, e nenhuma sessão que outra pessoa vê.
pub(super) async fn owner_only(state: &AppState, guest: Option<&Guest>, session: Option<&str>) -> Result<(), Error> {
    if guest.is_some() {
        return Err(Error { status: 403, code: "scheduled_webhook_owner_only", message: "Só o dono usa tarefas com webhook.".into() });
    }
    if let Some(session) = session {
        shared_guard::ensure_unshared_http(state, session, shared_guard::WEBHOOKS)
            .await
            .map_err(|message| Error { status: 403, code: "scheduled_webhook_shared_session", message })?;
    }
    Ok(())
}

/// Se uma tarefa com webhook funcionaria nesta máquina agora, e por que não.
pub(super) async fn capability(state: &AppState, dispatch: Option<&DispatchHandle>) -> Value {
    let reason = match state.connect_supervisor.read_linked().await {
        Ok(None) => Some("connect_unlinked"),
        Err(_) => Some("connect_off"),
        Ok(Some(_)) if dispatch.is_some_and(|dispatch| !dispatch.automatic()) => Some("automation_off"),
        Ok(Some(_)) => *state.scheduled_tasks.intake.stopped.lock().unwrap_or_else(PoisonError::into_inner),
    };
    json!({"available": reason.is_none(), "reason": reason})
}

/// O que a tela mostra do endereço de uma tarefa; o token e o segredo nunca saem daqui.
pub(super) fn row_value(row: &EndpointRow) -> Value {
    let github = row.github.as_deref().and_then(|text| serde_json::from_str::<Value>(text).ok());
    json!({"problem": row.problem, "last_at": row.last_at, "repo": github.map(|github| github["repo"].clone())})
}

async fn connect(state: &AppState, allow_create: bool) -> Result<(Inbox, HookKeys), Error> {
    let linked = state.connect_supervisor.read_linked().await.map_err(|_| refused("connect_off"))?.ok_or_else(|| refused("connect_unlinked"))?;
    let inbox = Inbox::new(&linked).ok_or_else(|| refused("connect_off"))?;
    Ok((inbox, HookKeys::load(allow_create).await.map_err(refused)?))
}

fn random_token() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    SystemRandom::new().fill(&mut bytes).map_err(|_| Error::unavailable())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Endereço e segredo novos. Os dois só existem em claro na resposta deste pedido.
struct Fresh {
    token: String,
    secret: String,
    endpoint: Endpoint,
}

fn fresh(keys: &HookKeys) -> Result<Fresh, Error> {
    let (token, secret) = (random_token()?, random_token()?);
    let endpoint = Endpoint { token_hash: sha256_hex(token.as_bytes()), secret: keys.seal_secret(secret.as_bytes()).ok_or_else(Error::unavailable)? };
    Ok(Fresh { token, secret, endpoint })
}

fn credentials(url: Option<String>, secret: Option<String>) -> Value {
    json!({"url": url, "secret": secret})
}

async fn drop_address(inbox: &Inbox, id: &str) {
    if let Err(failure) = inbox.delete(id).await {
        tracing::warn!(code = reason(failure), "endereço de webhook sem tarefa ficou no serviço até o próximo acerto");
    }
}

/// O endereço nasce no serviço antes de a tarefa existir: falha nele não grava nada. A repetição do mesmo pedido
/// devolve a tarefa sem as credenciais, que só saem uma vez.
pub(super) async fn create(state: &AppState, engine: &Engine, input: TaskInput, request_id: Option<&str>) -> Result<(Task, Option<Value>), Error> {
    let intake = &state.scheduled_tasks.intake;
    let _addresses = intake.addresses.lock().await;
    let (inbox, keys) = connect(state, engine.endpoints().await?.is_empty()).await?;
    let signed = trigger(&input).is_some_and(|trigger| trigger.signature.is_some());
    let (id, new) = (random_hex(16), fresh(&keys)?);
    inbox.put(&id, &new.endpoint.token_hash, &keys).await.map_err(|failure| refused(reason(failure)))?;
    let created = engine.create_task(input, request_id, None, Some((id.clone(), new.endpoint))).await;
    let ours = created.as_ref().is_ok_and(|task| task.id == id);
    if !ours {
        drop_address(&inbox, &id).await;
    }
    intake.wake();
    created.map(|task| (task, ours.then(|| credentials(Some(inbox.url(&new.token)), signed.then_some(new.secret)))))
}

/// Edição de tarefa: a que passa a rodar por webhook ganha endereço, e a que liga a assinatura ganha segredo.
pub(super) async fn update(state: &AppState, engine: &Engine, id: &str, patch: TaskPatch, revision: u64) -> Result<(Task, Option<Value>), Error> {
    let stored = engine.get(id).await?;
    let before = trigger(&stored.input).cloned();
    let after = match &patch.schedule {
        None => before.clone(),
        Some(Schedule::Webhook(trigger)) => Some(trigger.clone()),
        Some(_) => None,
    };
    let intake = &state.scheduled_tasks.intake;
    let Some(after) = after else {
        let updated = engine.update(id, patch, revision).await?;
        if before.is_some() {
            intake.wake();
        }
        return Ok((updated, None));
    };
    if stored.guest.is_some() {
        return Err(Error { status: 403, code: "scheduled_webhook_owner_only", message: "A tarefa de um convidado não roda por webhook.".into() });
    }
    let signs = after.signature.is_some();
    if before.as_ref().is_some_and(|before| before.signature.is_some() || !signs) {
        return Ok((engine.update(id, patch, revision).await?, None));
    }
    let _addresses = intake.addresses.lock().await;
    let rows = engine.endpoints().await?;
    let (inbox, keys) = connect(state, rows.is_empty()).await?;
    let new = fresh(&keys)?;
    // Só a assinatura foi ligada: o endereço que o remetente já usa continua.
    if let Some(row) = rows.into_iter().find(|row| before.is_some() && row.task_id == id) {
        let endpoint = Endpoint { token_hash: row.endpoint.token_hash, ..new.endpoint };
        let updated = engine.update_task(id, patch, revision, Some(endpoint)).await?;
        return Ok((updated, Some(credentials(None, Some(new.secret)))));
    }
    inbox.put(id, &new.endpoint.token_hash, &keys).await.map_err(|failure| refused(reason(failure)))?;
    let updated = engine.update_task(id, patch, revision, Some(new.endpoint)).await;
    if updated.is_err() {
        drop_address(&inbox, id).await;
    }
    intake.wake();
    updated.map(|task| (task, Some(credentials(Some(inbox.url(&new.token)), signs.then_some(new.secret)))))
}

async fn webhook_task(engine: &Engine, id: &str) -> Result<Trigger, Error> {
    trigger(&engine.get(id).await?.input).cloned().ok_or_else(|| Error {
        status: 409,
        code: "scheduled_task_not_webhook",
        message: "Esta tarefa não roda por webhook.".into(),
    })
}

/// Endereço e segredo novos; o endereço antigo para de receber na hora.
pub(super) async fn rotate(state: &AppState, engine: &Engine, id: &str) -> Result<(String, Option<String>), Error> {
    let trigger = webhook_task(engine, id).await?;
    let intake = &state.scheduled_tasks.intake;
    let _addresses = intake.addresses.lock().await;
    // Semente que sumiu só renasce aqui, a pedido: as outras tarefas ficam marcadas para trocar também.
    let (inbox, keys) = connect(state, true).await?;
    let new = fresh(&keys)?;
    inbox.put(id, &new.endpoint.token_hash, &keys).await.map_err(|failure| refused(reason(failure)))?;
    let saved = engine.rotate_endpoint(id, new.endpoint).await;
    // Gravação que falhou deixa o serviço com o endereço novo: o acerto devolve o gravado.
    intake.wake();
    saved?;
    Ok((inbox.url(&new.token), trigger.signature.is_some().then_some(new.secret)))
}

pub(super) async fn rotated(state: &AppState, engine: &Engine, id: &str) -> Result<Value, Error> {
    let (url, secret) = rotate(state, engine, id).await?;
    Ok(json!({"credentials": credentials(Some(url), secret)}))
}

pub(super) async fn deliveries(engine: &Engine, id: &str) -> Result<Value, Error> {
    let rows = engine.deliveries(id).await?;
    let endpoint = engine.endpoints().await?.into_iter().find(|row| row.task_id == id);
    Ok(json!({"deliveries": rows, "webhook": endpoint.as_ref().map(row_value)}))
}

/// Os eventos que as condições esperam; sem condição de evento, todos.
fn github_events(trigger: &Trigger) -> Vec<String> {
    trigger
        .filters
        .iter()
        .filter(|filter| filter.path.eq_ignore_ascii_case("headers.x-github-event"))
        .find_map(|filter| match (filter.op, &filter.value) {
            (Op::Eq, Some(FilterValue::One(event))) => Some(vec![event.clone()]),
            (Op::In, Some(FilterValue::Many(events))) => Some(events.clone()),
            _ => None,
        })
        .unwrap_or_else(|| vec!["*".into()])
}

fn github_failed(message: String) -> Error {
    Error { status: 502, code: "scheduled_webhook_github_failed", message }
}

/// Cadastra o webhook no repositório com o `gh` desta máquina. O segredo vai pela entrada padrão e não volta na resposta.
pub(super) async fn connect_github(state: &AppState, engine: &Engine, id: &str, repo: &str) -> Result<Value, Error> {
    if !hangar_reviews::valid_repo(repo) || repo.matches('/').count() != 1 {
        return Err(Error::invalid("Informe o repositório como dono/nome."));
    }
    let trigger = webhook_task(engine, id).await?;
    if trigger.source != Source::Github {
        return Err(Error::invalid("Só a tarefa que espera avisos do GitHub se cadastra nele."));
    }
    // Antes da troca: sem permissão, o endereço em uso continua valendo.
    let admin = cli(Cli::Gh, vec!["api".into(), format!("repos/{repo}"), "--jq".into(), ".permissions.admin".into()], READ)
        .await
        .map_err(|failure| github_failed(format!("O gh não leu {repo}: {}. Nada mudou.", failure.message)))?;
    if admin.trim() != "true" {
        return Err(Error { status: 403, code: "scheduled_webhook_github_admin", message: format!("A conta do gh desta máquina não administra {repo}. Nada mudou.") });
    }
    let known = engine.endpoints().await?.into_iter().find(|row| row.task_id == id).and_then(|row| row.github)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(|github| github["repo"].as_str().is_some_and(|known| known.eq_ignore_ascii_case(repo)))
        .and_then(|github| github["hook"].as_u64());
    let (url, secret) = rotate(state, engine, id).await?;
    let mut config = json!({"url": url, "content_type": "json", "insecure_ssl": "0"});
    if let Some(secret) = &secret {
        config["secret"] = json!(secret);
    }
    let body = json!({"active": true, "events": github_events(&trigger), "config": config}).to_string().into_bytes();
    let send = |method: &str, path: String| {
        let args = ["api", "--method", method, &path, "--input", "-", "--jq", ".id"].map(str::to_owned).to_vec();
        run_with_input(Cli::Gh, args, body.clone(), WRITE)
    };
    let saved = match known {
        // Apagado à mão no GitHub: nasce outro.
        Some(hook) => match send("PATCH", format!("repos/{repo}/hooks/{hook}")).await {
            Err(failure) if failure.message.contains("HTTP 404") => send("POST", format!("repos/{repo}/hooks")).await,
            answer => answer,
        },
        None => send("POST", format!("repos/{repo}/hooks")).await,
    };
    let answer = saved.map_err(|failure| {
        let cause = secret.iter().fold(failure.message, |text, secret| text.replace(secret.as_str(), "***"));
        github_failed(format!("O GitHub não aceitou o cadastro em {repo}: {cause}. O endereço e o segredo desta tarefa já foram trocados; repita o cadastro."))
    })?;
    let hook: u64 = answer.trim().parse().map_err(|_| github_failed(format!("O GitHub respondeu fora da forma ao cadastro em {repo}. Confira os webhooks do repositório.")))?;
    let github = json!({"repo": repo, "hook": hook});
    engine.set_endpoint_github(id, github.to_string()).await?;
    Ok(github)
}

/// Desligar o Connect: os endereços param de receber. A trava devolvida impede o acerto de recriá-los no meio.
pub(crate) async fn leave(state: &AppState) -> OwnedMutexGuard<()> {
    let intake = &state.scheduled_tasks.intake;
    let held = intake.addresses.clone().lock_owned().await;
    let forget = async {
        let Some(engine) = state.scheduled_tasks.engine.get() else { return };
        let (Ok(rows), Ok(Some(linked))) = (engine.endpoints().await, state.connect_supervisor.read_linked().await) else { return };
        let Some(inbox) = Inbox::new(&linked) else { return };
        futures_util::future::join_all(rows.iter().map(|row| drop_address(&inbox, &row.task_id))).await;
    };
    if tokio::time::timeout(LEAVE_WAIT, forget).await.is_err() {
        tracing::warn!(code = "service_unreachable", "o Connect foi desligado sem apagar os endereços de webhook no serviço");
    }
    intake.stale.store(true, Ordering::SeqCst);
    held
}

/// Com quem e com que chaves os endereços foram conferidos.
struct Settled {
    machine_key: String,
    keys: HookKeys,
}

/// Deixa o serviço igual à tabela de endereços, que vale mesmo para a tarefa que esta versão não lê.
async fn settle(engine: &Engine, inbox: &Inbox, keys: &HookKeys) -> Result<(), &'static str> {
    let rows = engine.endpoints().await.map_err(|error| error.code)?;
    let known = inbox.hooks().await.map_err(reason)?;
    let public_key = keys.public_key();
    for row in &rows {
        let registered = known.iter().any(|hook| hook.id == row.task_id && hook.token_hash == row.endpoint.token_hash && hook.public_key == public_key);
        let put = if registered { Ok(()) } else { inbox.put(&row.task_id, &row.endpoint.token_hash, keys).await };
        let problem = match put {
            Ok(()) => keys.open_secret(&row.endpoint.secret).is_none().then_some("secret_unreadable"),
            Err(failure @ (Failure::AddressTaken | Failure::Quota)) => Some(reason(failure)),
            Err(failure) => return Err(reason(failure)),
        };
        engine.set_endpoint_problem(&row.task_id, problem).await.map_err(|error| error.code)?;
    }
    for hook in known.iter().filter(|hook| rows.iter().all(|row| row.task_id != hook.id)) {
        inbox.delete(&hook.id).await.map_err(reason)?;
    }
    Ok(())
}

fn arrivals(page: &InboxPage, keys: &HookKeys, now: DateTime<Utc>) -> Vec<Arrival> {
    page.deliveries
        .iter()
        .map(|delivery| Arrival {
            task_id: delivery.hook_id.clone(),
            received_at: DateTime::from_timestamp_millis((delivery.received_at * 1000.0) as i64).unwrap_or(now),
            fingerprint: sha256_hex(delivery.sealed.as_bytes()),
            notice: keys.open(&delivery.hook_id, &delivery.sealed).map(|opened| Notice { query: opened.query, headers: opened.headers, body: opened.body }),
        })
        .collect()
}

fn dropped(row: InboxDropped) -> (String, Dropped) {
    let totals = [("expired", row.expired), ("inbox_full", row.inbox_full), ("rate_limited", row.rate_limited), ("too_large", row.too_large)];
    (row.hook_id, totals.map(|(reason, total)| (reason.to_owned(), total)).into())
}

/// Uma volta da busca. `Ok(false)`: nada a buscar nesta máquina.
async fn round(state: &AppState, engine: &Engine, dispatch: &DispatchHandle, settled: &mut Option<Settled>) -> Result<bool, &'static str> {
    let intake = &state.scheduled_tasks.intake;
    let empty = engine.endpoints().await.map_err(|error| error.code)?.is_empty();
    // Sem tarefa com webhook só resta apagar no serviço o endereço da última.
    let leftover = settled.is_some() && intake.stale.load(Ordering::SeqCst);
    if !dispatch.automatic() || (empty && !leftover) {
        return Ok(false);
    }
    let Some(linked) = state.connect_supervisor.read_linked().await.map_err(|_| "connect_off")? else { return Ok(false) };
    let inbox = Inbox::new(&linked).ok_or("connect_off")?;
    let current = settled.as_ref().filter(|settled| settled.machine_key == linked.machine_key && !intake.stale.load(Ordering::SeqCst));
    let keys = match current {
        Some(settled) => settled.keys.clone(),
        None => {
            let _addresses = intake.addresses.lock().await;
            let keys = HookKeys::load(false).await?;
            // Antes da leitura da tabela: mudança durante o acerto pede outro.
            intake.stale.store(false, Ordering::SeqCst);
            if let Err(reason) = settle(engine, &inbox, &keys).await {
                intake.stale.store(true, Ordering::SeqCst);
                return Err(reason);
            }
            *settled = Some(Settled { machine_key: linked.machine_key.clone(), keys: keys.clone() });
            keys
        }
    };
    if empty {
        return Ok(false);
    }
    intake.stop(None);
    let asked_at = tokio::time::Instant::now();
    let page = tokio::select! {
        page = inbox.next() => page.map_err(reason)?,
        // Endereço novo ou apagado: o que estiver guardado volta na próxima busca.
        () = intake.changed.notified() => return Ok(true),
    };
    let unseal = { let keys = keys.clone(); move |sealed: &[u8]| keys.open_secret(sealed) };
    if !page.deliveries.is_empty() {
        engine.accept(arrivals(&page, &keys, engine.now()), unseal).await.map_err(|error| error.code)?;
    }
    let ids: Vec<i64> = page.deliveries.iter().map(|delivery| delivery.id).collect();
    engine.note_dropped(page.dropped.into_iter().map(dropped).collect()).await.map_err(|error| error.code)?;
    if !ids.is_empty() {
        inbox.ack(&ids).await.map_err(reason)?;
    } else if asked_at.elapsed() < FIRST_WAIT {
        // Serviço que não segura a espera não vira laço apertado.
        tokio::time::sleep(FIRST_WAIT).await;
    }
    Ok(true)
}

/// Busca os avisos guardados enquanto o servidor vive.
pub(super) async fn run(state: Arc<AppState>, engine: Arc<Engine>, dispatch: DispatchHandle) {
    let intake = &state.scheduled_tasks.intake;
    let (mut settled, mut wait) = (None, FIRST_WAIT);
    loop {
        let pause = match round(&state, &engine, &dispatch, &mut settled).await {
            Ok(true) => {
                wait = FIRST_WAIT;
                continue;
            }
            Ok(false) => {
                intake.stop(None);
                MAX_WAIT
            }
            Err(reason) => {
                intake.stop(Some(reason));
                // O serviço pode ter voltado sem os endereços (restauro, máquina liberada de novo).
                intake.stale.store(true, Ordering::SeqCst);
                {
                    let now = wait;
                    wait = (wait * 2).min(MAX_WAIT);
                    now
                }
            }
        };
        tokio::select! {
            () = tokio::time::sleep(pause) => {}
            () = intake.changed.notified() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ci() -> Trigger {
        serde_json::from_value(json!({"source": "github", "signature": null, "filters": [
            {"path": "body.workflow_run.head_branch", "op": "eq", "value": "main"},
            {"path": "headers.X-GitHub-Event", "op": "eq", "value": "workflow_run"},
        ]})).unwrap()
    }

    #[test]
    fn the_github_hook_asks_only_for_the_events_the_task_waits_for() {
        assert_eq!(github_events(&ci()), ["workflow_run"]);
        let any = Trigger { filters: vec![], ..ci() };
        assert_eq!(github_events(&any), ["*"]);
    }

    #[test]
    fn an_address_leaves_only_its_hash_and_a_sealed_secret_on_disk() {
        let keys = HookKeys::from_seed(&[3; 32]).unwrap();
        let new = fresh(&keys).unwrap();
        assert_eq!(new.endpoint.token_hash, sha256_hex(new.token.as_bytes()));
        assert_eq!(keys.open_secret(&new.endpoint.secret).as_deref(), Some(new.secret.as_bytes()));
        let row = EndpointRow { task_id: "t1".into(), endpoint: new.endpoint, github: Some(json!({"repo": "dono/repo", "hook": 9}).to_string()), problem: None, last_at: None };
        assert_eq!(row_value(&row), json!({"problem": null, "last_at": null, "repo": "dono/repo"}));
    }

    #[test]
    fn a_delivery_that_does_not_open_still_arrives_to_be_recorded() {
        let keys = HookKeys::from_seed(&[3; 32]).unwrap();
        let page: InboxPage = serde_json::from_value(json!({"deliveries": [{"id": 1, "hook_id": "t1", "received_at": 1798282800.5, "sealed": "AAAA"}]})).unwrap();
        let arrived = arrivals(&page, &keys, DateTime::UNIX_EPOCH).remove(0);
        assert_eq!((arrived.received_at.timestamp_millis(), arrived.notice), (1_798_282_800_500, None));
    }
}
