//! O lado do Connect da tarefa que roda por webhook: endereço, segredo, busca dos avisos guardados e cadastro no GitHub.
//! A regra da fila e do que cada aviso faz é do `hangar-scheduled-tasks`.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use hangar_connect::inbox::{Failure, HookKeys, Inbox};
use hangar_connect::state::Linked;
use hangar_connect_client::{InboxDelivery, InboxDropped, InboxPage};
use hangar_core::credentials::token as random_token;
use hangar_core::ids::{random_hex, sha256_hex};
use hangar_reviews::github;
use hangar_scheduled_tasks::webhook::{FilterValue, Notice, Op, Source, Trigger};
use hangar_scheduled_tasks::{Arrival, DispatchHandle, Dropped, Endpoint, EndpointRow, Engine, Error, GithubHook, Schedule, Task, TaskInput, TaskPatch};
use serde_json::{Value, json};
use tokio::sync::{Notify, OwnedMutexGuard};

use crate::login_guests::store::Guest;
use crate::mcp::shared_guard;
use crate::routes::AppState;

const FIRST_WAIT: Duration = Duration::from_secs(1);
const MAX_WAIT: Duration = Duration::from_secs(60);
const EXPIRE_EVERY: Duration = Duration::from_secs(3600);
/// Desligar o Connect não espera por um serviço fora do ar.
const LEAVE_WAIT: Duration = Duration::from_secs(5);
/// O único destino: endereço e segredo não vão a um site escolhido por quem pede.
const PANEL_DELIVER: &str = "https://videos.hangar.dev.br/api/connection/deliver";
const PANEL_WAIT: Duration = Duration::from_secs(10);

/// A busca dos avisos, vista pelas rotas.
#[derive(Default)]
pub(crate) struct Intake {
    /// Criar, trocar e acertar mexem nos mesmos endereços no serviço.
    addresses: Arc<tokio::sync::Mutex<()>>,
    /// Uma entrega ao painel por tarefa: a segunda guardaria como endereço de antes o que a primeira ainda pode desfazer.
    panel: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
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

    async fn delivering(&self, id: &str) -> OwnedMutexGuard<()> {
        let lock = self.panel.lock().unwrap_or_else(PoisonError::into_inner).entry(id.to_owned()).or_default().clone();
        lock.lock_owned().await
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

/// Quem pediu pode desistir no meio: o serviço, o GitHub e a tabela terminam iguais mesmo assim.
pub(super) async fn to_the_end<T: Send + 'static>(work: impl Future<Output = Result<T, Error>> + Send + 'static) -> Result<T, Error> {
    tokio::spawn(work).await.unwrap_or_else(|_| Err(Error::unavailable()))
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
    json!({"problem": row.problem, "last_at": row.last_at})
}

async fn connect(state: &AppState, allow_create: bool) -> Result<(Inbox, HookKeys), Error> {
    let linked = state.connect_supervisor.read_linked().await.map_err(|_| refused("connect_off"))?.ok_or_else(|| refused("connect_unlinked"))?;
    let inbox = Inbox::new(&linked).ok_or_else(|| refused("connect_off"))?;
    Ok((inbox, HookKeys::load(allow_create).await.map_err(refused)?))
}

/// Endereço e segredo novos. Os dois só existem em claro na resposta deste pedido.
struct Fresh {
    token: String,
    secret: String,
    endpoint: Endpoint,
}

fn fresh(keys: &HookKeys) -> Result<Fresh, Error> {
    let (token, secret) = (random_token(), random_token());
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
    let signed = input.schedule.webhook().is_some_and(|trigger| trigger.signature.is_some());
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
    let before = stored.input.schedule.webhook().cloned();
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
    engine.get(id).await?.input.schedule.webhook().cloned().ok_or_else(Error::not_webhook)
}

/// Endereço e segredo novos; o endereço antigo para de receber na hora.
pub(super) async fn rotate(state: &AppState, engine: &Engine, id: &str) -> Result<(String, Option<String>), Error> {
    let _addresses = state.scheduled_tasks.intake.addresses.lock().await;
    rotate_held(state, engine, id).await
}

/// `rotate` de quem já segura a trava dos endereços.
async fn rotate_held(state: &AppState, engine: &Engine, id: &str) -> Result<(String, Option<String>), Error> {
    let trigger = webhook_task(engine, id).await?;
    let intake = &state.scheduled_tasks.intake;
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
    Ok(json!({"deliveries": engine.deliveries(id).await?}))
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
    let admin = github::administers(repo).await.map_err(|failure| github_failed(format!("O gh não leu {repo}: {}. Nada mudou.", failure.message)))?;
    if !admin {
        return Err(Error { status: 403, code: "scheduled_webhook_github_admin", message: format!("A conta do gh desta máquina não administra {repo}. Nada mudou.") });
    }
    let known = engine.endpoints().await?.into_iter().find(|row| row.task_id == id).and_then(|row| row.github)
        .filter(|github| github.repo.eq_ignore_ascii_case(repo))
        .map(|github| github.hook);
    let (url, secret) = rotate(state, engine, id).await?;
    let hook = github::save_webhook(repo, known, &github_events(&trigger), &url, secret.as_deref()).await.map_err(|failure| {
        let cause = secret.iter().fold(failure.message, |text, secret| text.replace(secret.as_str(), "***"));
        github_failed(format!("O GitHub não aceitou o cadastro em {repo}: {cause}. O endereço e o segredo desta tarefa já foram trocados; confira os webhooks do repositório e repita o cadastro."))
    })?;
    engine.set_endpoint_github(id, GithubHook { repo: repo.to_owned(), hook }).await?;
    Ok(json!({"repo": repo, "hook": hook}))
}

/// O código vai num cabeçalho: só caractere visível, e o teto é folga sobre o que o painel emite.
fn panel_code(code: &str) -> Result<(), Error> {
    if code.is_empty() || code.len() > 512 || !code.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::invalid("Informe em `code` o código que o painel mostrou."));
    }
    Ok(())
}

/// A resposta do painel; `None`: não chegou, ou não é a combinada.
async fn send_to_panel(code: String, body: Value) -> Option<u16> {
    let client = hangar_core::net::http_client().redirect(reqwest::redirect::Policy::none()).timeout(PANEL_WAIT).build().ok()?;
    let answer = client.post(PANEL_DELIVER).bearer_auth(code).header("content-type", "application/json").body(body.to_string()).send().await.ok()?;
    let status = answer.status().as_u16();
    if status == 200 && answer.json::<Value>().await.ok()?["ok"] != true {
        return None;
    }
    Some(status)
}

/// O que foi feito das credenciais de antes quando o painel não confirma as novas.
#[derive(Clone, Copy)]
enum Before {
    Back,
    /// Gravadas aqui; o acerto as leva ao serviço, que não respondeu agora.
    WhenConnectAnswers,
    Lost,
}

/// Entrega as credenciais e, sem a confirmação, devolve a tarefa às de antes (`restore`). O erro nunca leva código,
/// endereço nem segredo.
async fn hand_over<S: Future<Output = Option<u16>>>(
    code: String,
    credentials: Value,
    send: impl FnOnce(String, Value) -> S,
    restore: impl Future<Output = Before>,
) -> Result<Value, Error> {
    let answer = send(code, credentials).await;
    if answer == Some(200) {
        return Ok(json!({"ok": true}));
    }
    let kept = match restore.await {
        Before::Back => "O endereço e o segredo de antes voltaram a valer.",
        Before::WhenConnectAnswers => "O endereço e o segredo de antes voltam a valer quando o Hangar Connect responder.",
        Before::Lost => "O endereço de antes parou de valer.",
    };
    Err(match answer {
        Some(403) => Error {
            status: 409,
            code: "scheduled_webhook_panel_code",
            message: format!("O painel recusou o código: ele venceu ou já foi usado. {kept} Peça um código novo ao painel e repita."),
        },
        answer => {
            let cause = answer.map_or_else(|| "não confirmou o recebimento".to_owned(), |status| format!("respondeu {status}"));
            Error {
                status: 502,
                code: "scheduled_webhook_panel_failed",
                message: format!("O painel {cause}. {kept} Peça um código novo ao painel e repita."),
            }
        }
    })
}

async fn endpoint_of(engine: &Engine, id: &str) -> Result<Option<Endpoint>, Error> {
    Ok(engine.endpoints().await?.into_iter().find(|row| row.task_id == id).map(|row| row.endpoint))
}

/// Entrega endereço e segredo novos direto ao painel de vídeos, que chama a tarefa logo em seguida: por isso eles já
/// valem antes da entrega. O serviço guarda um endereço por tarefa, então o de antes fica sem receber até a resposta.
pub(super) async fn connect_panel(state: &AppState, engine: &Engine, id: &str, code: &str) -> Result<Value, Error> {
    panel_code(code)?;
    let trigger = webhook_task(engine, id).await?;
    if trigger.source != Source::Other {
        return Err(Error::invalid("Só a tarefa que espera avisos de outro serviço se liga ao painel de vídeos."));
    }
    if trigger.signature.is_none() {
        return Err(Error::invalid("Ligue a assinatura desta tarefa antes: o painel assina os avisos que manda."));
    }
    let intake = &state.scheduled_tasks.intake;
    let _delivering = intake.delivering(id).await;
    // Solta antes da entrega: a busca dos avisos e as outras tarefas não esperam o painel.
    let addresses = intake.addresses.lock().await;
    let before = endpoint_of(engine, id).await?;
    let (url, secret) = rotate_held(state, engine, id).await?;
    let delivered = endpoint_of(engine, id).await.ok();
    drop(addresses);
    let restore = async {
        let _addresses = intake.addresses.lock().await;
        let Some(before) = before else { return Before::Lost };
        // Trocado de novo durante a entrega: vale a troca mais nova.
        if endpoint_of(engine, id).await.ok() != delivered {
            return Before::Lost;
        }
        let token_hash = before.token_hash.clone();
        if engine.rotate_endpoint(id, before).await.is_err() {
            return Before::Lost;
        }
        let answered = match connect(state, false).await {
            Ok((inbox, keys)) => inbox.put(id, &token_hash, &keys).await.map_err(reason),
            Err(error) => Err(error.code),
        };
        intake.wake();
        match answered {
            Ok(()) => Before::Back,
            Err(failure) => {
                tracing::warn!(code = failure, "o endereço anterior volta ao serviço no próximo acerto");
                Before::WhenConnectAnswers
            }
        }
    };
    hand_over(code.to_owned(), credentials(Some(url), secret), send_to_panel, restore).await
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
    /// `None`: não há endereço nesta máquina, e o chaveiro não foi tocado.
    keys: Option<HookKeys>,
    /// O que o serviço já disse que descartou: ele repete os totais em toda resposta.
    dropped: Vec<InboxDropped>,
}

/// Deixa o serviço igual à tabela de endereços, que vale mesmo para a tarefa que esta versão não lê. Tabela vazia só
/// apaga lá o endereço que sobrou, sem precisar da chave.
async fn settle(engine: &Engine, inbox: &Inbox) -> Result<Option<HookKeys>, &'static str> {
    let rows = engine.endpoints().await.map_err(|error| error.code)?;
    let keys = if rows.is_empty() { None } else { Some(HookKeys::load(false).await?) };
    let known = inbox.hooks().await.map_err(reason)?;
    if let Some(keys) = &keys {
        let public_key = keys.public_key();
        for row in &rows {
            let registered = known.iter().any(|hook| hook.id == row.task_id && hook.token_hash == row.endpoint.token_hash && hook.public_key == public_key);
            let put = if registered { Ok(()) } else { inbox.put(&row.task_id, &row.endpoint.token_hash, keys).await };
            let problem = match put {
                Ok(()) => keys.open_secret(&row.endpoint.secret).is_none().then_some("secret_unreadable"),
                Err(failure @ (Failure::AddressTaken | Failure::Quota)) => Some(reason(failure)),
                Err(failure) => return Err(reason(failure)),
            };
            if row.problem.as_deref() != problem {
                engine.set_endpoint_problem(&row.task_id, problem).await.map_err(|error| error.code)?;
            }
        }
    }
    for hook in known.iter().filter(|hook| rows.iter().all(|row| row.task_id != hook.id)) {
        inbox.delete(&hook.id).await.map_err(reason)?;
    }
    Ok(keys)
}

fn arrivals(deliveries: &[InboxDelivery], keys: &HookKeys, now: DateTime<Utc>) -> Vec<Arrival> {
    deliveries
        .iter()
        .map(|delivery| Arrival {
            task_id: delivery.hook_id.clone(),
            received_at: DateTime::from_timestamp_millis((delivery.received_at * 1000.0) as i64).unwrap_or(now),
            fingerprint: sha256_hex(delivery.sealed.as_bytes()),
            notice: keys.open(&delivery.hook_id, &delivery.sealed).map(|opened| Notice { query: opened.query, headers: opened.headers, body: opened.body }),
        })
        .collect()
}

fn dropped(row: &InboxDropped) -> (String, Dropped) {
    let totals = [("expired", row.expired), ("inbox_full", row.inbox_full), ("rate_limited", row.rate_limited), ("too_large", row.too_large)];
    (row.hook_id.clone(), totals.map(|(reason, total)| (reason.to_owned(), total)).into())
}

async fn linked(state: &AppState) -> Result<Option<Linked>, &'static str> {
    state.connect_supervisor.read_linked().await.map_err(|_| "connect_off")
}

/// Uma volta da busca. `Ok(false)`: nada a buscar nesta máquina.
async fn round(state: &AppState, engine: &Engine, dispatch: &DispatchHandle, settled: &mut Option<Settled>) -> Result<bool, &'static str> {
    let intake = &state.scheduled_tasks.intake;
    if !dispatch.automatic() {
        return Ok(false);
    }
    let Some(linked) = linked(state).await? else { return Ok(false) };
    let inbox = Inbox::new(&linked).ok_or("connect_off")?;
    // A primeira volta confere mesmo sem tarefa: o endereço da última pode ter ficado no serviço.
    if !settled.as_ref().is_some_and(|settled| settled.machine_key == linked.machine_key) || intake.stale.load(Ordering::SeqCst) {
        let _addresses = intake.addresses.lock().await;
        // Quem desliga o Connect segura a trava: os endereços apagados por ele não voltam.
        if self::linked(state).await?.is_none_or(|now| now.machine_key != linked.machine_key) {
            return Ok(true);
        }
        // Antes da leitura da tabela: mudança durante o acerto pede outro.
        intake.stale.store(false, Ordering::SeqCst);
        let keys = settle(engine, &inbox).await?;
        *settled = Some(Settled { machine_key: linked.machine_key.clone(), keys, dropped: Vec::new() });
    }
    let Some(settled) = settled else { return Ok(false) };
    let Some(keys) = settled.keys.clone() else { return Ok(false) };
    intake.stop(None);
    let asked_at = tokio::time::Instant::now();
    let page = tokio::select! {
        page = inbox.next() => page.map_err(reason)?,
        // Endereço novo ou apagado: o que estiver guardado volta na próxima busca.
        () = intake.changed.notified() => return Ok(true),
    };
    let InboxPage { deliveries, dropped: totals, .. } = page;
    let ids: Vec<i64> = deliveries.iter().map(|delivery| delivery.id).collect();
    if !ids.is_empty() {
        let (now, unseal) = (engine.now(), keys.clone());
        engine.accept(move || arrivals(&deliveries, &keys, now), move |sealed| unseal.open_secret(sealed)).await.map_err(|error| error.code)?;
    }
    if settled.dropped != totals {
        engine.note_dropped(totals.iter().map(dropped).collect()).await.map_err(|error| error.code)?;
        settled.dropped = totals;
    }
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
    // A subida já limpou.
    let mut expired_at = tokio::time::Instant::now();
    loop {
        if expired_at.elapsed() >= EXPIRE_EVERY {
            expired_at = tokio::time::Instant::now();
            if let Err(error) = engine.expire_notices().await {
                tracing::warn!(code = error.code, "o conteúdo vencido dos avisos de webhook ficou gravado; nova tentativa em uma hora");
            }
        }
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

    /// O painel que já funcionava não fica desligado, e nada do que foi entregue sai no erro.
    #[tokio::test]
    async fn a_delivery_the_panel_does_not_confirm_brings_the_old_address_back() {
        for (answer, status, code) in [
            (Some(200), 200, ""),
            (Some(403), 409, "scheduled_webhook_panel_code"),
            (Some(500), 502, "scheduled_webhook_panel_failed"),
            (None, 502, "scheduled_webhook_panel_failed"),
        ] {
            let (sent, restored) = (std::cell::RefCell::new(None), std::cell::Cell::new(false));
            let send = |code: String, body: Value| {
                assert!(!restored.get(), "o endereço novo vale durante a entrega");
                *sent.borrow_mut() = Some((code, body));
                std::future::ready(answer)
            };
            let restore = async {
                restored.set(true);
                Before::Back
            };
            let done = hand_over("codigo-1".into(), credentials(Some("https://novo".into()), Some("s3gr3d0".into())), send, restore).await;
            assert_eq!(sent.take(), Some(("codigo-1".to_owned(), json!({"url": "https://novo", "secret": "s3gr3d0"}))));
            assert_eq!(restored.get(), answer != Some(200), "{answer:?}");
            match done {
                Ok(done) => assert_eq!((status, done), (200, json!({"ok": true}))),
                Err(error) => {
                    assert_eq!((error.status, error.code), (status, code));
                    assert!(["codigo-1", "https://novo", "s3gr3d0"].iter().all(|private| !error.message.contains(private)), "{}", error.message);
                }
            }
        }
    }

    /// O endereço que ainda não voltou no serviço não é dito como de volta.
    #[tokio::test]
    async fn the_error_says_when_the_old_address_works_again() {
        let mut said = std::collections::HashSet::new();
        for before in [Before::Back, Before::WhenConnectAnswers, Before::Lost] {
            let failed = hand_over("codigo-1".into(), json!({}), |_, _| std::future::ready(None), std::future::ready(before)).await.unwrap_err();
            assert_eq!(failed.message.contains("Hangar Connect"), matches!(before, Before::WhenConnectAnswers), "{}", failed.message);
            said.insert(failed.message);
        }
        assert_eq!(said.len(), 3);
    }

    /// As duas entregas da mesma tarefa são recusadas: volta o endereço que já funcionava, e não o da primeira.
    #[tokio::test]
    async fn two_refused_deliveries_of_a_task_bring_back_the_first_address() {
        let intake = Intake::default();
        let address = std::cell::RefCell::new("E0");
        let (refuse_first, first_answer) = tokio::sync::oneshot::channel::<()>();
        let deliver = async |new: &'static str, answer: Option<tokio::sync::oneshot::Receiver<()>>| {
            let _delivering = intake.delivering("t1").await;
            let before = address.replace(new);
            let send = |_, _| async move {
                if let Some(answer) = answer { answer.await.unwrap(); }
                Some(403)
            };
            let restore = async {
                address.replace(before);
                Before::Back
            };
            hand_over("codigo-1".into(), json!({}), send, restore).await.unwrap_err()
        };
        let mut first = Box::pin(deliver("EA", Some(first_answer)));
        let mut second = Box::pin(deliver("EB", None));
        assert!(futures_util::poll!(&mut first).is_pending());
        assert!(futures_util::poll!(&mut second).is_pending());
        assert_eq!(*address.borrow(), "EA", "a segunda espera a primeira acabar");
        drop(intake.delivering("t2").await);
        refuse_first.send(()).unwrap();
        first.await;
        second.await;
        assert_eq!(*address.borrow(), "E0");
    }

    #[test]
    fn only_a_code_that_fits_a_header_is_sent() {
        assert!(panel_code("a1B2-c3_d4").is_ok());
        for bad in ["", "a b", "a\r\nx: y", "é", "x".repeat(513).as_str()] {
            assert!(panel_code(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_address_leaves_only_its_hash_and_a_sealed_secret_on_disk() {
        let keys = HookKeys::from_seed(&[3; 32]).unwrap();
        let new = fresh(&keys).unwrap();
        assert_eq!(new.endpoint.token_hash, sha256_hex(new.token.as_bytes()));
        assert_eq!(keys.open_secret(&new.endpoint.secret).as_deref(), Some(new.secret.as_bytes()));
        let row = EndpointRow { task_id: "t1".into(), endpoint: new.endpoint, github: None, problem: None, last_at: None };
        assert_eq!(row_value(&row), json!({"problem": null, "last_at": null}));
    }

    #[test]
    fn a_delivery_that_does_not_open_still_arrives_to_be_recorded() {
        let keys = HookKeys::from_seed(&[3; 32]).unwrap();
        let page: InboxPage = serde_json::from_value(json!({"deliveries": [{"id": 1, "hook_id": "t1", "received_at": 1798282800.5, "sealed": "AAAA"}]})).unwrap();
        let arrived = arrivals(&page.deliveries, &keys, DateTime::UNIX_EPOCH).remove(0);
        assert_eq!((arrived.received_at.timestamp_millis(), arrived.notice), (1_798_282_800_500, None));
    }
}
