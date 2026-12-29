use std::collections::HashSet;
use std::fs::OpenOptions;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, Duration, TimeZone, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::schedule::{parse_instant, validate_schedule};
use crate::{Arrival, Attempt, DeliveryRow, Dropped, Endpoint, EndpointRow, Error, GithubHook, Outcome, Schedule, Status, Target, Task, TaskInput, Unreadable, card, deliveries, next_run};

pub struct Store {
    connection: Mutex<Connection>,
    /// O (id, motivo) já registrado de cada linha ilegível: a lista é lida a toda hora, e o registro sai só na mudança.
    logged: Mutex<HashSet<(String, String)>>,
}

/// Espera de cada nova tentativa depois de um envio que comprovadamente não saiu, em minutos.
const RETRY_MINUTES: [i64; 3] = [1, 5, 15];

impl Store {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let parent = path.parent().ok_or_else(Error::unavailable)?;
        std::fs::create_dir_all(parent).map_err(|_| Error::unavailable())?;
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map_err(|_| Error::unavailable())?;
        let mut connection = Connection::open(path).map_err(|_| Error::unavailable())?;
        connection
            .busy_timeout(std::time::Duration::from_secs(2))
            .map_err(|_| Error::unavailable())?;
        connection.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS scheduled_tasks (id TEXT PRIMARY KEY, body TEXT NOT NULL);")
            .map_err(|_| Error::unavailable())?;
        // Arquivo criado antes do request_id ganha a coluna; a trava evita duas aberturas somando a mesma.
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| Error::unavailable())?;
        let has_request_id = tx
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('scheduled_tasks') WHERE name = 'request_id'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|_| Error::unavailable())?
            > 0;
        if !has_request_id {
            tx.execute_batch("ALTER TABLE scheduled_tasks ADD COLUMN request_id TEXT;")
                .map_err(|_| Error::unavailable())?;
        }
        tx.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS scheduled_tasks_request_id ON scheduled_tasks(request_id) WHERE request_id IS NOT NULL;")
            .map_err(|_| Error::unavailable())?;
        // Tarefa de antes do convidado fica sem ele: é do dono.
        let has_guest = tx
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('scheduled_tasks') WHERE name = 'guest'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|_| Error::unavailable())?
            > 0;
        if !has_guest {
            tx.execute_batch("ALTER TABLE scheduled_tasks ADD COLUMN guest TEXT;")
                .map_err(|_| Error::unavailable())?;
        }
        // Versão anterior apaga a tarefa sem conhecer estas tabelas: a sobra sai aqui.
        tx.execute_batch(deliveries::SCHEMA).map_err(|_| Error::unavailable())?;
        tx.commit().map_err(|_| Error::unavailable())?;
        Ok(Self {
            connection: Mutex::new(connection),
            logged: Mutex::default(),
        })
    }

    pub fn get(&self, id: &str) -> Result<Task, Error> {
        let connection = self.connection.lock().map_err(|_| Error::unavailable())?;
        read(&connection, id)
    }

    pub fn list(&self) -> Result<Vec<Task>, Error> {
        Ok(self.list_all()?.0)
    }

    /// As tarefas e, à parte, as linhas que esta versão não consegue ler.
    pub fn list_all(&self) -> Result<(Vec<Task>, Vec<Unreadable>), Error> {
        let rows = {
            let connection = self.connection.lock().map_err(|_| Error::unavailable())?;
            read_all(&connection)?
        };
        self.log_unreadable(&rows.1);
        Ok(rows)
    }

    fn log_unreadable(&self, rows: &[Unreadable]) {
        let now: HashSet<_> = rows.iter().map(|row| (row.id.clone(), row.reason.clone())).collect();
        let mut logged = self.logged.lock().unwrap_or_else(PoisonError::into_inner);
        for (id, reason) in now.difference(&logged) {
            tracing::warn!(code = "scheduled_task_unreadable", %id, %reason, "tarefa agendada que esta versão não lê; as outras seguem");
        }
        *logged = now;
    }

    /// De quem é a tarefa (`None` = o dono), mesmo com o corpo ilegível.
    pub fn owner(&self, id: &str) -> Result<Option<String>, Error> {
        let connection = self.connection.lock().map_err(|_| Error::unavailable())?;
        connection
            .query_row("SELECT guest FROM scheduled_tasks WHERE id=?1", [id], |row| row.get(0))
            .optional()
            .map_err(|_| Error::unavailable())?
            .ok_or_else(Error::missing)
    }

    pub fn create<T: TimeZone>(
        &self,
        input: TaskInput,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        self.create_with_request(input, None, now, zone)
    }

    /// A tarefa já criada com este `request_id`; a resposta passa por `repeated`.
    pub fn find_request(&self, request_id: &str) -> Result<Option<Task>, Error> {
        validate_request_id(request_id)?;
        let connection = self.connection.lock().map_err(|_| Error::unavailable())?;
        read_request(&connection, request_id)
    }

    /// Resposta perdida não duplica: o mesmo `request_id` devolve a tarefa que ele já criou.
    pub fn create_with_request<T: TimeZone>(
        &self,
        input: TaskInput,
        request_id: Option<&str>,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        self.create_as(input, request_id, None, now, zone)
    }

    /// A criação em nome de `guest` (`None` = o dono).
    pub fn create_as<T: TimeZone>(
        &self,
        input: TaskInput,
        request_id: Option<&str>,
        guest: Option<&str>,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        self.create_task(input, request_id, guest, None, now, zone)
    }

    /// `webhook`: o id escolhido antes, porque o endereço nasce no serviço antes da tarefa, e o endereço dela.
    pub fn create_task<T: TimeZone>(
        &self,
        input: TaskInput,
        request_id: Option<&str>,
        guest: Option<&str>,
        webhook: Option<(&str, &Endpoint)>,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        if matches!(input.schedule, Schedule::Webhook(_)) && webhook.is_none() {
            return Err(deliveries::no_endpoint());
        }
        if let Some(request_id) = request_id {
            validate_request_id(request_id)?;
        }
        self.transaction(|tx| {
            if let Some(request_id) = request_id
                && let Some(task) = read_request(tx, request_id)?
            {
                return repeated(task, &input, guest);
            }
            validate(&input)?;
            require_future_once(&input, now)?;
            let task = Task {
                id: webhook.map_or_else(|| hangar_core::ids::random_hex(16), |(id, _)| id.to_owned()),
                revision: 1,
                next_run_at: scheduled(&input, now, zone)?,
                input,
                last_run_at: None,
                last_status: Status::Never,
                last_error: None,
                last_session: None,
                attempt: None,
                retries: 0,
                guest: guest.map(str::to_owned),
            };
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM scheduled_tasks", [], |row| row.get(0))
                .map_err(|_| Error::unavailable())?;
            if count >= 256 {
                return Err(Error::invalid("O servidor já tem 256 tarefas."));
            }
            // O convidado não esgota o limite do servidor.
            if let Some(guest) = guest {
                let owned: i64 = tx
                    .query_row("SELECT COUNT(*) FROM scheduled_tasks WHERE guest=?1", [guest], |row| row.get(0))
                    .map_err(|_| Error::unavailable())?;
                if owned >= 32 {
                    return Err(Error::invalid("Você já tem 32 tarefas neste servidor."));
                }
            }
            write(tx, &task)?;
            if let Some((_, endpoint)) = webhook {
                deliveries::set_endpoint(tx, &task.id, endpoint)?;
            }
            if let Some(request_id) = request_id {
                tx.execute(
                    "UPDATE scheduled_tasks SET request_id=?2 WHERE id=?1",
                    params![task.id, request_id],
                )
                .map_err(|_| Error::unavailable())?;
            }
            Ok(task)
        })
    }

    /// `keep_target`: a edição não trouxe destino, e vale o gravado agora (a execução pode tê-lo seguido sem subir a revisão).
    pub fn update<T: TimeZone>(
        &self,
        id: &str,
        input: TaskInput,
        keep_target: bool,
        revision: u64,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        self.update_task(id, input, keep_target, revision, None, now, zone)
    }

    /// `endpoint`: o endereço da tarefa que passa a rodar por webhook, ou o segredo de quando a assinatura é ligada.
    #[allow(clippy::too_many_arguments)]
    pub fn update_task<T: TimeZone>(
        &self,
        id: &str,
        mut input: TaskInput,
        keep_target: bool,
        revision: u64,
        endpoint: Option<&Endpoint>,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        validate(&input)?;
        self.transaction(|tx| {
            let mut task = read(tx, id)?;
            check_revision(&task, revision)?;
            if keep_target {
                input.target = task.input.target.clone();
                crate::model::unbind_clear(&mut input);
            }
            let webhook = matches!(input.schedule, Schedule::Webhook(_));
            if let Some(endpoint) = endpoint.filter(|_| webhook) {
                deliveries::set_endpoint(tx, id, endpoint)?;
            }
            if webhook && !deliveries::has_endpoint(tx, id)? {
                return Err(deliveries::no_endpoint());
            }
            if !webhook && task.input.schedule.webhook().is_some() {
                deliveries::forget(tx, id)?;
            }
            // Outra pasta, agente ou opção: a conversa aberta com as antigas não atende mais.
            if !same_opening(&task.input.target, &input.target) {
                deliveries::forget_threads(tx, id)?;
            }
            // Tarefa única já passada continua editável enquanto a data não muda.
            let rescheduled = !same_schedule(&task.input.schedule, &input.schedule);
            if rescheduled {
                require_future_once(&input, now)?;
            }
            if rescheduled || task.input.enabled != input.enabled {
                task.next_run_at = scheduled(&input, now, zone)?;
                task.retries = 0;
            }
            task.input = input;
            requeue(tx, &mut task)?;
            task.revision += 1;
            write(tx, &task)?;
            Ok(task)
        })
    }

    pub fn set_enabled<T: TimeZone>(
        &self,
        id: &str,
        enabled: bool,
        revision: u64,
        now: DateTime<Utc>,
        zone: &T,
    ) -> Result<Task, Error> {
        self.transaction(|tx| {
            let mut task = read(tx, id)?;
            check_revision(&task, revision)?;
            if task.input.enabled != enabled {
                task.input.enabled = enabled;
                task.next_run_at = scheduled(&task.input, now, zone)?;
                task.retries = 0;
            }
            requeue(tx, &mut task)?;
            task.revision += 1;
            write(tx, &task)?;
            Ok(task)
        })
    }

    pub fn delete(&self, id: &str, revision: u64) -> Result<(), Error> {
        self.transaction(|tx| {
            check_revision(&read(tx, id)?, revision)?;
            remove(tx, id)
        })
    }

    /// Sem corpo legível não há revisão a conferir: só apaga a linha que esta versão não lê.
    pub fn delete_unreadable(&self, id: &str) -> Result<(), Error> {
        self.transaction(|tx| {
            match read(tx, id) {
                Ok(_) => return Err(Error::invalid("Informe a revisão da tarefa.")),
                Err(error) if error.is_unreadable() => {}
                Err(error) => return Err(error),
            }
            remove(tx, id)
        })
    }

    pub fn endpoints(&self) -> Result<Vec<EndpointRow>, Error> {
        let connection = self.connection.lock().map_err(|_| Error::unavailable())?;
        deliveries::endpoints(&connection)
    }

    pub fn rotate_endpoint(&self, id: &str, endpoint: &Endpoint, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| {
            read(tx, id)?.input.schedule.webhook().ok_or_else(Error::not_webhook)?;
            deliveries::rotate(tx, id, endpoint, now)
        })
    }

    pub fn set_endpoint_problem(&self, id: &str, problem: Option<&str>) -> Result<(), Error> {
        self.transaction(|tx| deliveries::set_problem(tx, id, problem))
    }

    pub fn set_endpoint_github(&self, id: &str, github: &GithubHook) -> Result<(), Error> {
        self.transaction(|tx| deliveries::set_github(tx, id, github))
    }

    pub fn deliveries(&self, id: &str) -> Result<Vec<DeliveryRow>, Error> {
        let connection = self.connection.lock().map_err(|_| Error::unavailable())?;
        read(&connection, id)?.input.schedule.webhook().ok_or_else(Error::not_webhook)?;
        deliveries::list(&connection, id)
    }

    /// Julga e grava os avisos de um lote numa transação só, e diz se algum entrou na fila. Tarefa que não existe mais
    /// ou trocou de gatilho: nada a gravar. `unseal` abre o segredo guardado; quem chama só confirma a entrega ao
    /// serviço depois do `Ok`.
    pub fn accept(&self, arrivals: &[Arrival], unseal: &dyn Fn(&[u8]) -> Option<Vec<u8>>, now: DateTime<Utc>) -> Result<bool, Error> {
        self.transaction(|tx| {
            let mut any = false;
            for arrival in arrivals {
                let mut task = match read(tx, &arrival.task_id) {
                    Ok(task) if task.input.schedule.webhook().is_none() => continue,
                    Ok(task) => task,
                    Err(error) if error.status == 404 => continue,
                    Err(error) if error.is_unreadable() => {
                        deliveries::accept(tx, None, arrival, unseal, now)?;
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                if deliveries::accept(tx, Some(&task), arrival, unseal, now)? {
                    requeue(tx, &mut task)?;
                    write(tx, &task)?;
                    any = true;
                }
            }
            Ok(any)
        })
    }

    pub fn expire_notices(&self, now: DateTime<Utc>) -> Result<(), Error> {
        self.transaction(|tx| deliveries::expire(tx, now.timestamp_millis()))
    }

    pub fn note_dropped(&self, id: &str, totals: &Dropped, now: DateTime<Utc>) -> Result<bool, Error> {
        self.transaction(|tx| deliveries::note_dropped(tx, id, totals, now))
    }

    pub fn reserve<T: TimeZone>(
        &self,
        id: &str,
        now: DateTime<Utc>,
        zone: &T,
        manual: bool,
    ) -> Result<Attempt, Error> {
        self.transaction(|tx| {
            let mut task = read(tx, id)?;
            if task.last_status == Status::Dispatching {
                return Err(Error {
                    status: 409,
                    code: "scheduled_task_busy",
                    message: "Esta tarefa já está sendo enviada.".into(),
                });
            }
            if !manual
                && (!task.input.enabled
                    || !task
                        .next_run_at
                        .as_ref()
                        .is_some_and(|at| parse_instant(at).is_ok_and(|at| at <= now)))
            {
                return Err(not_due());
            }
            let webhook = task.input.schedule.webhook().is_some();
            let (delivery, filled) = match (webhook, manual) {
                (false, _) => (None, None),
                (true, true) => (None, Some(deliveries::latest(tx, &task, now)?)),
                (true, false) => match deliveries::take(tx, &task, now)? {
                    Some((seq, filled)) => (Some(seq), Some(filled)),
                    None => return Err(not_due()),
                },
            };
            let id = hangar_core::ids::random_hex(16);
            task.attempt = Some(id.clone());
            task.last_run_at = Some(now.to_rfc3339());
            // A execução não sobe a revisão: ela protege a edição da pessoa, e o editor aberto seguiria valendo.
            task.last_status = Status::Dispatching;
            task.last_error = None;
            // A próxima ocorrência parte da volta do servidor; intervalos perdidos não formam uma fila.
            task.next_run_at = match task.input.schedule {
                // "Executar agora" antes da data não cancela a execução marcada.
                // A nova tentativa marcada é a mesma execução: a manual a substitui, senão o pedido sai duas vezes.
                Schedule::Once { .. } if manual && task.retries == 0 => task
                    .next_run_at
                    .take()
                    .filter(|at| parse_instant(at).is_ok_and(|at| at > now)),
                Schedule::Once { .. } if manual => None,
                Schedule::Once { .. } => None,
                Schedule::Webhook(_) => deliveries::next_due(tx, &task)?,
                _ => scheduled(&task.input, now, zone)?,
            };
            let own_name = match &task.input.target {
                Target::New { session_name, .. } => filled.as_ref().map_or_else(|| session_name.clone(), |filled| filled.session_name.clone()),
                Target::Session { .. } => None,
            };
            let own_name = own_name.filter(|name| !hangar_session_open_policy::sanitize_session_name(name).is_empty());
            let session_name = hangar_session_open_policy::scheduled_base(own_name.as_deref().unwrap_or(&task.input.name));
            let thread = filled.as_ref().and_then(|filled| filled.thread.clone());
            let linked = match &thread {
                Some(key) => deliveries::thread(tx, &task.id, key)?,
                None => None,
            };
            let retries_left = match delivery {
                Some(seq) => (deliveries::retries(tx, seq)? as usize) < RETRY_MINUTES.len(),
                None => false,
            };
            let previous_session = task.last_session.clone();
            task.last_session = match &task.input.target {
                Target::Session { name, .. } => Some(name.clone()),
                // O nome decidido só vem com a abertura (`-2` se em uso): o base pode ser outra sessão.
                Target::New { .. } => None,
            };
            write(tx, &task)?;
            // Só a execução leva o pedido montado: a tarefa gravada continua com o modelo.
            let card = match filled {
                Some(filled) => {
                    task.input.prompt = filled.prompt;
                    card::sent(&task, Some(filled.card), now)
                }
                None => card::sent(&task, None, now),
            };
            Ok(Attempt {
                task,
                id,
                session_name,
                linked,
                manual,
                retries_left,
                previous_session,
                delivery,
                thread,
                card,
            })
        })
    }

    pub fn finish(&self, attempt: &Attempt, outcome: Outcome, now: DateTime<Utc>) -> Result<bool, Error> {
        if !matches!(
            outcome.status,
            Status::Sent | Status::Failed | Status::Uncertain | Status::Skipped
        ) {
            return Err(Error::invalid("Resultado de envio inválido."));
        }
        self.transaction(|tx| {
            let mut task = match read(tx, &attempt.task.id) {
                Ok(task) => task,
                // Apagada, ou regravada por uma versão mais nova durante o envio: não há onde anotar o resultado.
                Err(error) if error.status == 404 || error.is_unreadable() => return Ok(false),
                Err(error) => return Err(error),
            };
            if task.last_status != Status::Dispatching
                || task.attempt.as_deref() != Some(&attempt.id)
            {
                return Ok(false);
            }
            task.last_status = outcome.status;
            let error: Option<String> = outcome.error.map(|s| s.chars().take(400).collect());
            if let Some(seq) = attempt.delivery {
                // As tentativas são do aviso: um que falha não gasta as do seguinte.
                task.retries = deliveries::retries(tx, seq)?;
            }
            // Só a falha que prova que nada saiu volta sozinha; a incerta e a manual ficam com a pessoa.
            let regular = task.next_run_at.as_deref().and_then(|at| parse_instant(at).ok());
            // A ocorrência regular que já vem antes da espera faz o papel da nova tentativa.
            if outcome.disable {
                task.input.enabled = false;
                task.next_run_at = None;
                // O editor aberto com a tarefa ligada não a religa calado.
                task.revision += 1;
            }
            // Gatilho trocado durante o envio: o aviso já saiu da fila, e a hora nova da tarefa é de outra execução.
            let same_trigger = attempt.delivery.is_some() == task.input.schedule.webhook().is_some();
            let retry = (outcome.status == Status::Failed && !attempt.manual && task.input.enabled && same_trigger)
                .then(|| RETRY_MINUTES.get(task.retries as usize).copied())
                .flatten()
                .filter(|wait| attempt.delivery.is_some() || regular.is_none_or(|regular| regular > now + Duration::minutes(*wait)));
            if let Some(seq) = attempt.delivery {
                match retry {
                    Some(wait) => deliveries::retry(tx, seq, now + Duration::minutes(wait))?,
                    // A conversa do assunto ainda está no aviso anterior: este só espera a vez.
                    None if outcome.status == Status::Skipped => deliveries::defer(tx, seq, now + Duration::minutes(1))?,
                    None => deliveries::settle(tx, &task.id, seq, outcome.status, error.as_deref(), outcome.session.as_deref())?,
                }
            }
            task.last_error = match retry {
                Some(wait) => {
                    task.retries += 1;
                    task.next_run_at = Some((now + Duration::minutes(wait)).to_rfc3339());
                    let note = format!(
                        "Nova tentativa automática em {wait} min ({} de {}).",
                        task.retries,
                        RETRY_MINUTES.len()
                    );
                    Some(error.map_or(note.clone(), |error| format!("{error} {note}")))
                }
                None => {
                    task.retries = 0;
                    error
                }
            };
            // Na mesma transação do resultado: a tarefa só volta a rodar com a conversa deste aviso já gravada.
            if let (Some(key), Some(conversation)) = (&attempt.thread, &outcome.conversation)
                && task.input.schedule.webhook().is_some()
                // Destino trocado durante o envio: esta conversa já é da abertura antiga.
                && same_opening(&attempt.task.input.target, &task.input.target)
            {
                deliveries::keep_thread(tx, &task.id, key, conversation, now)?;
            }
            // Resultado sem sessão conserva a que a reserva gravou.
            if outcome.session.is_some() {
                task.last_session = outcome.session;
            }
            task.attempt = None;
            requeue(tx, &mut task)?;
            write(tx, &task)?;
            Ok(true)
        })
    }

    /// O vínculo que a execução seguiu (outra vida, outra conversa, outro nome). Só troca o destino que
    /// ainda é `from`: a edição feita durante o envio vence. Não sobe a revisão, como a execução.
    pub fn rebind(&self, id: &str, from: &Target, to: Target) -> Result<bool, Error> {
        self.transaction(|tx| {
            let mut task = read(tx, id)?;
            if task.input.target != *from || !matches!(to, Target::Session { .. }) {
                return Ok(false);
            }
            let mut next = task.input.clone();
            next.target = to;
            crate::model::unbind_clear(&mut next);
            if next.target == task.input.target {
                return Ok(false);
            }
            validate(&next)?;
            task.input = next;
            write(tx, &task)?;
            Ok(true)
        })
    }

    /// A linha ilegível fica intocada: uma versão mais nova pode lê-la.
    pub fn recover(&self, now: DateTime<Utc>) -> Result<(), Error> {
        let unreadable = self.transaction(|tx| {
            let (tasks, unreadable) = read_all(tx)?;
            for mut task in tasks {
                let before = task.next_run_at.clone();
                if task.input.schedule.webhook().is_some() {
                    deliveries::interrupt(tx, &task.id)?;
                    deliveries::prune(tx, &task.id, now.timestamp_millis())?;
                    requeue(tx, &mut task)?;
                }
                let interrupted = task.last_status == Status::Dispatching;
                if interrupted {
                    task.last_status = Status::Uncertain;
                    task.last_error = Some(
                        "O servidor parou durante o envio. Confira a conversa antes de repetir."
                            .into(),
                    );
                    task.attempt = None;
                }
                if interrupted || task.next_run_at != before {
                    write(tx, &task)?;
                }
            }
            Ok(unreadable)
        })?;
        self.log_unreadable(&unreadable);
        Ok(())
    }

    fn transaction<R>(
        &self,
        run: impl FnOnce(&Transaction<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let mut connection = self.connection.lock().map_err(|_| Error::unavailable())?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| Error::unavailable())?;
        let result = run(&tx)?;
        tx.commit().map_err(|_| Error::unavailable())?;
        Ok(result)
    }
}

fn not_due() -> Error {
    Error {
        status: 409,
        code: "scheduled_task_not_due",
        message: "Esta tarefa ainda não tem uma ocorrência pendente.".into(),
    }
}
fn remove(tx: &Transaction<'_>, id: &str) -> Result<(), Error> {
    deliveries::forget(tx, id)?;
    tx.execute("DELETE FROM scheduled_tasks WHERE id=?1", [id]).map_err(|_| Error::unavailable())?;
    Ok(())
}
/// A hora da tarefa com webhook sai da fila dela; desligada, a fila é descartada.
fn requeue(tx: &Transaction<'_>, task: &mut Task) -> Result<(), Error> {
    if task.input.schedule.webhook().is_some() {
        if !task.input.enabled {
            deliveries::discard_queue(tx, &task.id)?;
        }
        task.next_run_at = deliveries::next_due(tx, task)?;
    }
    Ok(())
}
fn scheduled<T: TimeZone>(
    input: &TaskInput,
    now: DateTime<Utc>,
    zone: &T,
) -> Result<Option<String>, Error> {
    if input.enabled {
        Ok(next_run(&input.schedule, now, zone)?.map(|at| at.to_rfc3339()))
    } else {
        Ok(None)
    }
}
/// Os clientes escrevem o mesmo instante com fusos e frações diferentes: compara o instante, não o texto.
fn same_schedule(a: &Schedule, b: &Schedule) -> bool {
    match (a, b) {
        (Schedule::Once { at: a }, Schedule::Once { at: b }) => {
            a == b || matches!((parse_instant(a), parse_instant(b)), (Ok(a), Ok(b)) if a == b)
        }
        _ => a == b,
    }
}
fn require_future_once(input: &TaskInput, now: DateTime<Utc>) -> Result<(), Error> {
    if let Schedule::Once { at } = &input.schedule
        && parse_instant(at)? <= now
    {
        return Err(Error::invalid(
            "Escolha uma data futura para executar uma vez.",
        ));
    }
    Ok(())
}
fn validate_request_id(request_id: &str) -> Result<(), Error> {
    if request_id.is_empty()
        || request_id.len() > 64
        || !request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(Error::request_id());
    }
    Ok(())
}
fn read_request(connection: &Connection, request_id: &str) -> Result<Option<Task>, Error> {
    connection
        .query_row(
            "SELECT body, guest FROM scheduled_tasks WHERE request_id=?1",
            [request_id],
            row_parts,
        )
        .optional()
        .map_err(|_| Error::unavailable())?
        .map(parse)
        .transpose()
}
type RowParts = (rusqlite::Result<String>, Option<String>);

/// Corpo que não é texto é defeito daquela linha, não da leitura.
fn row_parts(row: &rusqlite::Row<'_>) -> rusqlite::Result<RowParts> {
    Ok((row.get(0), row.get(1)?))
}
fn decode((body, guest): RowParts) -> Result<Task, (String, Option<String>)> {
    let body = body.map_err(|error| (error.to_string(), None))?;
    match serde_json::from_str::<Task>(&body) {
        Ok(mut task) => {
            task.guest = guest;
            Ok(task)
        }
        Err(error) => {
            let name = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|body| body["name"].as_str().map(|name| name.chars().take(128).collect::<String>()))
                .filter(|name| !name.trim().is_empty());
            Err((reason(&error), name))
        }
    }
}
fn parse(parts: RowParts) -> Result<Task, Error> {
    decode(parts).map_err(|_| Error::unreadable())
}
/// O motivo do serde cita o valor recusado entre aspas, que pode ser o pedido da pessoa: sai sem ele.
fn reason(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let text = match (text.find('"'), text.rfind('"')) {
        (Some(start), Some(end)) if start < end => format!("{}\"…\"{}", &text[..start], &text[end + 1..]),
        _ => text,
    };
    text.chars().take(300).collect()
}
fn check_revision(task: &Task, revision: u64) -> Result<(), Error> {
    if task.revision == revision {
        Ok(())
    } else {
        Err(Error::conflict())
    }
}
/// A repetição só devolve a tarefa do mesmo pedido e do mesmo dono; a sessão preparada ganhou chave e conversa que o cliente não manda.
pub(crate) fn repeated(task: Task, input: &TaskInput, guest: Option<&str>) -> Result<Task, Error> {
    if task.guest.as_deref() != guest {
        return Err(Error::request_conflict());
    }
    let stored = &task.input;
    let target = match (&stored.target, &input.target) {
        (
            Target::Session {
                name: a,
                session_key: key_a,
                ..
            },
            Target::Session {
                name: b,
                session_key: key_b,
                ..
            },
        ) => a == b && (key_b.is_none() || key_a == key_b),
        (Target::New { session_name: a, .. }, Target::New { session_name: b, .. }) => a == b && same_opening(&stored.target, &input.target),
        _ => false,
    };
    if target
        && stored.name == input.name
        && stored.prompt == input.prompt
        && stored.enabled == input.enabled
        && stored.visibility == input.visibility
        && stored.card == input.card
        && same_schedule(&stored.schedule, &input.schedule)
    {
        Ok(task)
    } else {
        Err(Error::request_conflict())
    }
}
/// As duas abrem a conversa nova do mesmo jeito; o nome dela não conta.
fn same_opening(stored: &Target, input: &Target) -> bool {
    match (stored, input) {
        (
            Target::New { launch: a, worktree: worktree_a, base: base_a, .. },
            Target::New { launch: b, worktree: worktree_b, base: base_b, .. },
        ) => worktree_a == worktree_b && base_a == base_b && same_launch(a, b),
        _ => false,
    }
}
/// O pedido sem agente repete igual depois de o servidor gravar o agente decidido.
fn same_launch(stored: &serde_json::Value, input: &serde_json::Value) -> bool {
    // Nulo e texto vazio são ausência, como na abertura.
    let said = |key: &str| input.get(key).is_some_and(|value| !value.is_null() && value != "");
    if said("provider") {
        return stored == input;
    }
    let undecided = |launch: &serde_json::Value| {
        let mut launch = launch.clone();
        if let Some(fields) = launch.as_object_mut() {
            fields.retain(|key, _| !matches!(key.as_str(), "provider" | "engine" | "engine_account") || said(key));
        }
        launch
    };
    undecided(stored) == undecided(input)
}
fn read(connection: &Connection, id: &str) -> Result<Task, Error> {
    let parts = connection
        .query_row(
            "SELECT body, guest FROM scheduled_tasks WHERE id=?1",
            [id],
            row_parts,
        )
        .optional()
        .map_err(|_| Error::unavailable())?;
    parse(parts.ok_or_else(Error::missing)?)
}
/// Uma linha que não se lê não esconde as outras.
fn read_all(connection: &Connection) -> Result<(Vec<Task>, Vec<Unreadable>), Error> {
    let mut statement = connection
        .prepare("SELECT body, guest, id FROM scheduled_tasks ORDER BY rowid")
        .map_err(|_| Error::unavailable())?;
    let rows = statement
        .query_map([], |row| Ok((row_parts(row)?, row.get::<_, String>(2)?)))
        .map_err(|_| Error::unavailable())?;
    let (mut tasks, mut unreadable) = (Vec::new(), Vec::new());
    for row in rows {
        let (parts, id) = row.map_err(|_| Error::unavailable())?;
        let guest = parts.1.clone();
        match decode(parts) {
            Ok(task) => tasks.push(task),
            Err((reason, name)) => unreadable.push(Unreadable { id, reason, name, guest }),
        }
    }
    Ok((tasks, unreadable))
}
/// O dono só entra na criação: a edição regrava o corpo e nunca troca de quem é a tarefa.
fn write(tx: &Transaction<'_>, task: &Task) -> Result<(), Error> {
    let body = serde_json::to_string(task).map_err(|_| Error::unavailable())?;
    tx.execute("INSERT INTO scheduled_tasks(id,body,guest) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET body=excluded.body",params![task.id,body,task.guest]).map_err(|_| Error::unavailable())?;
    Ok(())
}
fn validate(input: &TaskInput) -> Result<(), Error> {
    if input.name.trim().is_empty()
        || input.name.chars().count() > 128
        || input.name.chars().any(char::is_control)
    {
        return Err(Error::invalid("Informe um nome com até 128 caracteres."));
    }
    if input.prompt.trim().is_empty()
        || input.prompt.len() > 128 * 1024
        || input.prompt.contains('\0')
    {
        return Err(Error::invalid(
            "Informe um pedido com até 128 KiB, sem caractere nulo.",
        ));
    }
    validate_schedule(&input.schedule)?;
    input.card.validate()?;
    match &input.target {
        Target::Session {
            name,
            session_key,
            conversation,
        } => {
            if input.schedule.webhook().is_some_and(|trigger| trigger.continue_by.is_some()) {
                return Err(Error::invalid(
                    "O campo que mantém a mesma conversa (continue_by) só vale com conversa nova: numa sessão que já existe, todo aviso já vai para ela. Tire o campo ou troque o destino.",
                ));
            }
            if !hangar_core::ids::valid_session_name(name)
                || session_key
                    .as_ref()
                    .is_none_or(|key| key.is_empty() || key.len() > 128)
                || conversation
                    .as_ref()
                    .is_some_and(|id| id.is_empty() || id.len() > 256 || id.contains('\0'))
            {
                return Err(Error::invalid(
                    "O destino precisa de uma sessão viva e sua identidade.",
                ));
            }
        }
        Target::New { launch, base, session_name, .. } => {
            if session_name.as_ref().is_some_and(|name| {
                name.trim().is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control)
            }) {
                return Err(Error::invalid("O nome da conversa (session_name) precisa ter até 128 caracteres."));
            }
            let allowed = hangar_session_open_fields::SCHEDULED_LAUNCH;
            let Some(object) = launch.as_object() else {
                return Err(Error::invalid(
                    "As opções da conversa precisam ser um objeto.",
                ));
            };
            if object.keys().any(|key| !allowed.contains(&key.as_str()))
                || serde_json::to_vec(launch)
                    .map_err(|_| Error::invalid("Opções inválidas."))?
                    .len()
                    > 32 * 1024
                || !launch["cwd"].as_str().is_some_and(|cwd| {
                    !cwd.trim().is_empty() && cwd.len() <= 4096 && !cwd.contains('\0')
                })
                || base.as_ref().is_some_and(|base| {
                    base.len() > 256 || base.trim().is_empty() || base.contains('\0')
                })
            {
                return Err(Error::invalid(
                    "As opções contêm campos internos ou inválidos.",
                ));
            }
        }
    }
    Ok(())
}
