use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use crate::model::unbind_clear;
use crate::{Arrival, Attempt, DeliveryRow, Dropped, Endpoint, EndpointRow, Error, GithubHook, Outcome, Schedule, Status, Store, Target, Task, TaskInput, TaskPatch, Unreadable, Visibility};

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Host: Send + Sync {
    /// `guest`: o convidado dono da tarefa, cujo alcance o destino tem de respeitar; `None` = o dono.
    fn prepare_target<'a>(&'a self, target: Target, guest: Option<&'a str>) -> HostFuture<'a, Result<Target, Error>>;
    fn dispatch(&self, attempt: Attempt) -> HostFuture<'_, Outcome>;
    /// Se a sessão `name` ainda está aberta (viva ou adormecida).
    fn is_open(&self, name: &str) -> HostFuture<'_, Result<bool, Error>>;
}

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}
pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

pub struct Engine {
    pub store: Arc<Store>,
    pub timezone: Tz,
    host: Arc<dyn Host>,
    clock: Arc<dyn Clock>,
    /// Acorda o despachante quando a lista muda: ele dorme até a próxima ocorrência.
    pub(crate) changed: tokio::sync::Notify,
    /// A última lista lida, para quem não pode esperar o SQLite (a lista de sessões a cada rodada).
    /// A lista e o número da leitura que a trouxe: leitura que termina depois de outra mais nova não a repõe.
    published: std::sync::RwLock<(u64, Arc<Vec<Task>>)>,
    reads: std::sync::atomic::AtomicU64,
}

impl Engine {
    pub fn new(store: Arc<Store>, timezone: Tz, host: Arc<dyn Host>, clock: Arc<dyn Clock>) -> Self {
        Self { store, timezone, host, clock, changed: tokio::sync::Notify::new(), published: Default::default(), reads: Default::default() }
    }
    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }
    /// O SQLite trava a thread enquanto espera o disco ou a trava do arquivo: fora das threads do servidor.
    async fn blocking<R: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> Result<R, Error> + Send + 'static,
    ) -> Result<R, Error> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || work(&store)).await.map_err(|error| {
            tracing::error!(code = "scheduled_store_task_failed", error = &error as &dyn std::error::Error, "chamada ao armazenamento das tarefas parou");
            Error::unavailable()
        })?
    }
    async fn mutated<R>(&self, result: Result<R, Error>) -> Result<R, Error> {
        if result.is_ok() {
            self.publish_change().await;
        }
        result
    }
    async fn publish_change(&self) {
        self.changed.notify_one();
        // Leitura que falha deixa a lista anterior: a próxima mudança relê.
        if let Err(error) = self.list().await {
            tracing::warn!(code = error.code, "lista de tarefas agendadas não relida após mudança");
        }
    }
    pub async fn list(&self) -> Result<Vec<Task>, Error> {
        Ok(self.list_all().await?.0)
    }
    /// As tarefas e, à parte, as linhas que esta versão não consegue ler.
    pub async fn list_all(&self) -> Result<(Vec<Task>, Vec<Unreadable>), Error> {
        let ticket = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let (tasks, unreadable) = self.blocking(Store::list_all).await?;
        let mut published = self.published.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        if ticket > published.0 {
            *published = (ticket, Arc::new(tasks.clone()));
        }
        Ok((tasks, unreadable))
    }
    /// A última lista lida, sem tocar o SQLite.
    pub fn published(&self) -> Arc<Vec<Task>> {
        self.published.read().unwrap_or_else(std::sync::PoisonError::into_inner).1.clone()
    }
    /// O destino de sessão que a execução seguiu passa a ser o gravado (`Store::rebind`).
    pub async fn rebind(&self, id: &str, from: Target, to: Target) -> Result<bool, Error> {
        let key = id.to_owned();
        let saved = self.blocking(move |store| store.rebind(&key, &from, to)).await;
        if matches!(saved, Ok(true)) {
            self.publish_change().await;
        }
        saved
    }
    pub async fn get(&self, id: &str) -> Result<Task, Error> {
        let key = id.to_owned();
        self.blocking(move |store| store.get(&key)).await
    }
    /// `Store::owner`: de quem é a tarefa, mesmo ilegível.
    pub async fn owner(&self, id: &str) -> Result<Option<String>, Error> {
        let key = id.to_owned();
        self.blocking(move |store| store.owner(&key)).await
    }
    pub async fn create(&self, input: TaskInput) -> Result<Task, Error> {
        self.create_with_request(input, None).await
    }
    pub async fn create_with_request(&self, input: TaskInput, request_id: Option<&str>) -> Result<Task, Error> {
        self.create_as(input, request_id, None).await
    }
    /// A tarefa que este mesmo pedido já criou; `None` = pedido novo.
    pub async fn created_by(&self, input: &TaskInput, request_id: Option<&str>, guest: Option<&str>) -> Result<Option<Task>, Error> {
        if guest.is_some() && input.visibility != Visibility::Visible {
            return Err(Error {
                status: 403,
                code: "scheduled_visibility_owner_only",
                message: "Só o dono pode agendar tarefas ocultas.".into(),
            });
        }
        let Some(request_id) = request_id.map(str::to_owned) else { return Ok(None) };
        match self.blocking(move |store| store.find_request(&request_id)).await? {
            Some(task) => crate::store::repeated(task, input, guest).map(Some),
            None => Ok(None),
        }
    }
    /// A repetição responde antes de conferir o destino, que pode ter mudado desde a primeira criação.
    pub async fn create_as(&self, input: TaskInput, request_id: Option<&str>, guest: Option<&str>) -> Result<Task, Error> {
        self.create_task(input, request_id, guest, None).await
    }
    /// `webhook`: `Store::create_task`.
    pub async fn create_task(
        &self,
        mut input: TaskInput,
        request_id: Option<&str>,
        guest: Option<&str>,
        webhook: Option<(String, Endpoint)>,
    ) -> Result<Task, Error> {
        if let Some(task) = self.created_by(&input, request_id, guest).await? {
            return Ok(task);
        }
        let (request_id, guest) = (request_id.map(str::to_owned), guest.map(str::to_owned));
        self.prepare(&mut input, guest.as_deref()).await?;
        let (now, zone) = (self.now(), self.timezone);
        let created = self
            .blocking(move |store| {
                let webhook = webhook.as_ref().map(|(id, endpoint)| (id.as_str(), endpoint));
                store.create_task(input, request_id.as_deref(), guest.as_deref(), webhook, now, &zone)
            })
            .await;
        self.mutated(created).await
    }
    async fn prepare(&self, input: &mut TaskInput, guest: Option<&str>) -> Result<(), Error> {
        unbind_clear(input);
        input.target = self.host.prepare_target(input.target.clone(), guest).await?;
        unbind_clear(input);
        Ok(())
    }
    /// A edição traz só o que muda; o resto vem da tarefa gravada nessa mesma revisão.
    pub async fn update(&self, id: &str, patch: TaskPatch, revision: u64) -> Result<Task, Error> {
        self.update_task(id, patch, revision, None).await
    }
    /// `endpoint`: `Store::update_task`.
    pub async fn update_task(&self, id: &str, patch: TaskPatch, revision: u64, endpoint: Option<Endpoint>) -> Result<Task, Error> {
        let key = id.to_owned();
        let stored = self.blocking(move |store| store.get(&key)).await?;
        if stored.revision != revision {
            return Err(Error::conflict());
        }
        // Destino que não muda já foi conferido ao gravar, e a execução confere de novo: a tarefa
        // de um convidado removido continua editável pelo dono.
        let retarget = patch.target.is_some();
        let mut input = patch.apply(stored.input);
        if stored.guest.is_some() && input.visibility != Visibility::Visible {
            return Err(Error {
                status: 403,
                code: "scheduled_visibility_owner_only",
                message: "Só o dono pode agendar tarefas ocultas.".into(),
            });
        }
        // Sem destino, o `Store::update` usa o gravado na hora da escrita.
        if retarget {
            self.prepare(&mut input, stored.guest.as_deref()).await?;
        }
        let (key, now, zone) = (id.to_owned(), self.now(), self.timezone);
        let updated = self.blocking(move |store| store.update_task(&key, input, !retarget, revision, endpoint.as_ref(), now, &zone)).await;
        self.mutated(updated).await
    }
    pub async fn set_enabled(&self, id: &str, enabled: bool, revision: u64) -> Result<Task, Error> {
        let (key, now, zone) = (id.to_owned(), self.now(), self.timezone);
        let saved = self.blocking(move |store| store.set_enabled(&key, enabled, revision, now, &zone)).await;
        self.mutated(saved).await
    }
    pub async fn delete(&self, id: &str, revision: u64) -> Result<(), Error> {
        let key = id.to_owned();
        let deleted = self.blocking(move |store| store.delete(&key, revision)).await;
        self.mutated(deleted).await
    }
    pub async fn delete_unreadable(&self, id: &str) -> Result<(), Error> {
        let key = id.to_owned();
        let deleted = self.blocking(move |store| store.delete_unreadable(&key)).await;
        self.mutated(deleted).await
    }
    pub async fn endpoints(&self) -> Result<Vec<EndpointRow>, Error> {
        self.blocking(Store::endpoints).await
    }
    pub async fn rotate_endpoint(&self, id: &str, endpoint: Endpoint) -> Result<(), Error> {
        let (key, now) = (id.to_owned(), self.now());
        self.blocking(move |store| store.rotate_endpoint(&key, &endpoint, now)).await
    }
    pub async fn set_endpoint_problem(&self, id: &str, problem: Option<&'static str>) -> Result<(), Error> {
        let key = id.to_owned();
        self.blocking(move |store| store.set_endpoint_problem(&key, problem)).await
    }
    pub async fn set_endpoint_github(&self, id: &str, github: GithubHook) -> Result<(), Error> {
        let key = id.to_owned();
        self.blocking(move |store| store.set_endpoint_github(&key, &github)).await
    }
    pub async fn deliveries(&self, id: &str) -> Result<Vec<DeliveryRow>, Error> {
        let key = id.to_owned();
        self.blocking(move |store| store.deliveries(&key)).await
    }
    /// `Store::accept`, com a decifragem de `arrivals` fora das threads do servidor. Só com `Ok` as entregas podem ser
    /// confirmadas ao serviço.
    pub async fn accept(
        &self,
        arrivals: impl FnOnce() -> Vec<Arrival> + Send + 'static,
        unseal: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static,
    ) -> Result<(), Error> {
        let now = self.now();
        if self.blocking(move |store| store.accept(&arrivals(), &unseal, now)).await? {
            self.publish_change().await;
        }
        Ok(())
    }
    pub async fn expire_notices(&self) -> Result<(), Error> {
        let now = self.now();
        self.blocking(move |store| store.expire_notices(now)).await
    }
    pub async fn note_dropped(&self, dropped: Vec<(String, Dropped)>) -> Result<(), Error> {
        let now = self.now();
        self.blocking(move |store| dropped.iter().try_for_each(|(id, totals)| store.note_dropped(id, totals, now).map(drop))).await
    }
    pub async fn recover(&self) -> Result<(), Error> {
        let now = self.now();
        let recovered = self.blocking(move |store| store.recover(now)).await;
        self.mutated(recovered).await
    }
    pub async fn reserve(&self, id: &str, manual: bool) -> Result<Attempt, Error> {
        let (key, now, zone) = (id.to_owned(), self.now(), self.timezone);
        let reserved = self.blocking(move |store| store.reserve(&key, now, &zone, manual)).await;
        self.mutated(reserved).await
    }
    pub async fn dispatch(&self, attempt: Attempt) -> bool {
        let outcome = match self.skipped(&attempt).await {
            Some(outcome) => outcome,
            None => self.host.dispatch(attempt.clone()).await,
        };
        self.finish(&attempt, outcome).await
    }
    /// Intervalo que abre conversa nova não empilha conversas: espera a da execução anterior ser fechada.
    async fn skipped(&self, attempt: &Attempt) -> Option<Outcome> {
        let input = &attempt.task.input;
        if attempt.manual || !matches!((&input.schedule, &input.target), (Schedule::Interval { .. }, Target::New { .. })) {
            return None;
        }
        let previous = attempt.previous_session.clone()?;
        match self.host.is_open(&previous).await {
            Ok(false) => None,
            Ok(true) => Some(Outcome {
                status: Status::Skipped,
                error: Some(format!(
                    "A conversa {previous} da execução anterior ainda está aberta. Feche-a para a tarefa abrir outra."
                )),
                session: Some(previous),
                disable: false,
                conversation: None,
            }),
            Err(error) => Some(Outcome {
                status: Status::Failed,
                error: Some(format!("Não foi possível conferir a conversa anterior: {}", error.message)),
                session: Some(previous),
                disable: false,
                conversation: None,
            }),
        }
    }
    /// O envio já aconteceu: falha do armazenamento repete só a gravação, senão a reserva prende a tarefa.
    pub async fn finish(&self, attempt: &Attempt, outcome: Outcome) -> bool {
        let mut wait = std::time::Duration::from_secs(1);
        loop {
            let (attempt, outcome, now) = (attempt.clone(), outcome.clone(), self.now());
            match self.blocking(move |store| store.finish(&attempt, outcome, now)).await {
                Ok(saved) => {
                    self.publish_change().await;
                    return saved;
                }
                Err(error) => {
                    tracing::warn!(code = error.code, "resultado da tarefa agendada não gravado; nova tentativa");
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(std::time::Duration::from_secs(60));
                }
            }
        }
    }
}
