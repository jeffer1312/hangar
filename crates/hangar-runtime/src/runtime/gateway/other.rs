//! Posse das sessões Pi/omp/Kimi e reconciliação sem relançar o CLI.
use super::super::other_terminal::*;
use super::*;
use crate::session_open::terminal::{Mux as _, ProcessMux};
pub(super) struct OtherConfiguration {
    pub options: OtherOptions,
    pub discovery: OtherDiscovery,
    pub opening: Mutex<BTreeMap<String, OtherOpening>>,
    wake: Arc<tokio::sync::Notify>,
    watch: std::sync::Mutex<Option<crate::AbortOnDrop>>,
}
impl RuntimeRegistry {
    pub fn bind_other(
        self: &Arc<Self>,
        mut options: OtherOptions,
        discovery: OtherDiscovery,
    ) -> Result<(), RuntimeError> {
        if options.tick.is_zero() {
            return Err(failure("other_terminal_tick"));
        }
        self.bind_lifecycle();
        options.registry = Some(Arc::downgrade(self));
        self.other
            .set(OtherConfiguration {
                options,
                discovery,
                opening: Mutex::new(BTreeMap::new()),
                wake: Arc::new(tokio::sync::Notify::new()),
                watch: Default::default(),
            })
            .map_err(|_| failure("other_runtime_already_bound"))?;
        let weak = Arc::downgrade(self);
        let ready = self.startup.clone();
        let source = self.other.get().unwrap().discovery.clone();
        let wake = self.other.get().unwrap().wake.clone();
        let task = tokio::spawn(async move {
            ready.wait().await;
            if let Ok(names) = (source.names)().await {
                for name in names {
                    if let Some(registry) = weak.upgrade() {
                        let _ = registry.adopt_other(&name).await;
                    } else {
                        return;
                    }
                }
            }
            loop {
                let names = match weak.upgrade() {
                    Some(registry) => registry
                        .other
                        .get()
                        .unwrap()
                        .opening
                        .lock()
                        .await
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>(),
                    None => return,
                };
                if names.is_empty() {
                    wake.notified().await;
                    continue;
                }
                tokio::select! {_=tokio::time::sleep(Duration::from_millis(500))=>{},_=wake.notified()=>{}}
                for name in names {
                    if let Some(registry) = weak.upgrade() {
                        let _ = registry.adopt_other(&name).await;
                    } else {
                        return;
                    }
                }
            }
        });
        *self
            .other
            .get()
            .unwrap()
            .watch
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(crate::AbortOnDrop(task));
        Ok(())
    }
    pub async fn open_other_terminal(&self, target: OtherTarget) -> Result<Value, RuntimeError> {
        if !matches!(
            target.provider,
            hangar_transcript::Provider::Pi
                | hangar_transcript::Provider::Omp
                | hangar_transcript::Provider::Kimi
                | hangar_transcript::Provider::Antigravity
        ) || target.generation == 0
            || target.binding.generation != target.generation
            || target.binding.name != target.name
            || target.binding.conversation.is_empty()
            || target.agent_pid <= 0
            || target.pane_pid <= 0
            || !target.agent_birth.is_finite()
            || target.agent_birth <= 0.0
        {
            return Err(failure("runtime_binding"));
        }
        let _name = crate::session_open::open::NameClaim::take(&target.dirs.home, &target.name)
            .map_err(|_| failure("other_terminal_adoption_busy"))?;
        let barrier = self.barrier(&target.key).await;
        let _guard = barrier.lock().await;
        self.open_other_terminal_locked(target).await
    }
    pub(super) async fn open_other_terminal_locked(
        &self,
        target: OtherTarget,
    ) -> Result<Value, RuntimeError> {
        let configuration = self
            .other
            .get()
            .ok_or_else(|| failure("other_runtime_unavailable"))?;
        let io = configuration
            .options
            .io_override
            .clone()
            .unwrap_or_else(|| Arc::new(ProcessOtherIo::new(&target, &configuration.options)));
        if !io.prove(&target).await? {
            return Err(failure("other_terminal_life_changed"));
        }
        let legacy = if configuration.options.io_override.is_some() {
            Some(target.name.clone())
        } else {
            let owned = target.clone();
            let reader = configuration.options.processes.clone();
            tokio::task::spawn_blocking(move || {
                super::super::other_terminal::targets::legacy_line(&owned, &*reader)
            })
            .await
            .map_err(|_| failure("other_terminal_process_worker"))??
        };
        configuration
            .options
            .inbox
            .bind_session(&target.name, &target.key, legacy.as_deref());
        let existing = {
            let entries = self.entries.lock().await;
            if entries
                .iter()
                .any(|(key, entry)| entry.name == target.name && *key != target.key)
            {
                return Err(failure("runtime_binding"));
            }
            entries
                .get(&target.key)
                .map(|entry| (entry.generation, entry.handle.clone()))
        };
        let handle = match existing {
            Some((
                generation,
                EntryHandle::OtherTerminal {
                    target: old,
                    handle,
                },
            )) if generation == target.generation
                && old.same_life(&target)
                && old.transcript == target.transcript =>
            {
                handle
            }
            Some(_) => return Err(failure("runtime_generation")),
            None => {
                configuration
                    .options
                    .interactions
                    .bind(&crate::interactions::InteractionBinding {
                        key: target.key.clone(),
                        generation: target.generation,
                        conversation: target.binding.conversation.clone(),
                    })
                    .map_err(crate::interactions::runtime_error)?;
                let queue = super::super::other_terminal::open_queue(&target).await?;
                let live = self.live_sender(&target.name);
                let handle = OtherHandle::spawn(
                    target.clone(),
                    queue,
                    configuration.options.clone(),
                    live.clone(),
                );
                self.entries.lock().await.insert(
                    target.key.clone(),
                    Entry {
                        generation: target.generation,
                        handle: EntryHandle::OtherTerminal {
                            target: Box::new(target.clone()),
                            handle: handle.clone(),
                        },
                        lease_path: target.lease_path.clone(),
                        name: target.name.clone(),
                        mods_life: 0,
                        provider: target.provider.as_str().into(),
                        account_key: None,
                        relaunch: None,
                        settings_owner: None,
                        mode_source: crate::terminal_facts::ModeSource {
                            binding: crate::interactions::InteractionBinding {
                                key: target.key.clone(),
                                generation: target.generation,
                                conversation: target.binding.conversation.clone(),
                            },
                            transcript: target.transcript.clone(),
                            confirmed: None,
                        },
                        live,
                        runtime_target: None,
                        cano_birth: None,
                        auto_respawn: None,
                        respawn_inflight: false,
                    },
                );
                handle
            }
        };
        let snapshot = handle.snapshot().await?;
        if let Some(code) = snapshot["error"].as_str().filter(|code| !code.is_empty()) {
            return Err(failure(code));
        }
        Ok(
            json!({"opened":true,"instance":self.instance,"key":target.key,"generation":target.generation,"state":snapshot}),
        )
    }
    async fn retire_claude_before_other(&self, target: &OtherTarget) -> Result<(), RuntimeError> {
        let stale = self
            .entries
            .lock()
            .await
            .iter()
            .filter_map(|(key, entry)| match &entry.handle {
                EntryHandle::Terminal { target: old, .. }
                    if entry.name == target.name
                        && (key != &target.key
                            || old.binding.created != target.binding.created) =>
                {
                    Some((key.clone(), entry.generation, old.binding.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if stale.is_empty() {
            return Ok(());
        }
        let _name = crate::session_open::open::NameClaim::take(&target.dirs.home, &target.name)
            .map_err(|_| failure("other_terminal_adoption_busy"))?;
        let config = self
            .other
            .get()
            .ok_or_else(|| failure("other_runtime_unavailable"))?;
        let io = config
            .options
            .io_override
            .clone()
            .unwrap_or_else(|| Arc::new(ProcessOtherIo::new(target, &config.options)));
        if !io.prove(target).await? {
            return Err(failure("other_terminal_life_changed"));
        }
        let shown = mux(
            &target.binding,
            vec![
                "show-environment".into(),
                "-t".into(),
                super::super::claude_terminal::session_target(&target.name),
                "CP_SESSION_KEY".into(),
            ],
        )
        .await;
        if shown.code != Some(0)
            || super::super::claude_terminal::session_key(&shown.stdout).as_deref()
                != Some(target.key.as_str())
        {
            return Err(failure("other_terminal_life_changed"));
        }
        for (key, generation, binding) in stale {
            let barrier = self.barrier(&key).await;
            let _guard = barrier.lock().await;
            let unchanged=self.entries.lock().await.get(&key).is_some_and(|entry|entry.generation==generation && entry.name==target.name && matches!(&entry.handle,EntryHandle::Terminal {target:old,..} if old.binding==binding));
            if unchanged {
                self.close_locked(&key, generation, false).await?;
            }
        }
        Ok(())
    }

    pub async fn ensure_other(&self, name: &str) -> Option<Result<(), RuntimeError>> {
        self.adopt_other(name).await
    }
    pub(super) async fn adopt_other(&self, name: &str) -> Option<Result<(), RuntimeError>> {
        let found=self.other_for_adoption(name).await?;
        let _pass=match self.ingress.enter(name,Duration::ZERO).await {
            Ok(pass)=>pass,Err(_)=>return Some(Err(failure("session_transfer_busy"))),
        };
        self.adopt_other_discovered(name,found).await
    }
    /// Quem chama já mantém a porta fechada ou segura uma passagem dela.
    pub(in crate::runtime) async fn adopt_other_entered(&self,name:&str) -> Option<Result<(),RuntimeError>> {
        let found=self.other_for_adoption(name).await?;
        self.adopt_other_discovered(name,found).await
    }
    async fn other_for_adoption(&self,name:&str) -> Option<Result<OtherDiscoveryState,RuntimeError>> {
        let config=self.other.get()?;
        let found=(config.discovery.find)(name.into()).await;
        if found.as_ref().is_none_or(|found|matches!(found,Err(error) if error.code == "other_terminal_dead")) {config.opening.lock().await.remove(name);}
        found
    }
    async fn adopt_other_discovered(&self,name:&str,found:Result<OtherDiscoveryState,RuntimeError>) -> Option<Result<(),RuntimeError>> {
        let config=self.other.get()?;
        Some(match found {
            Err(error) => Err(error),
            Ok(OtherDiscoveryState::Ready(target)) if target.name == name => {
                let target_check = target.clone();
                if let Err(error) = self.retire_claude_before_other(&target).await {
                    return Some(Err(error));
                }
                let existing = self
                    .entries
                    .lock()
                    .await
                    .values()
                    .find(|entry| entry.name == name)
                    .and_then(|entry| match &entry.handle {
                        EntryHandle::OtherTerminal { target, .. } => Some((**target).clone()),
                        _ => None,
                    });
                let result = if existing.as_ref().is_some_and(|old| {
                    !old.same_life(&target) || old.transcript != target.transcript
                }) {
                    self.reconcile_other_entered(name, Some(OtherDiscoveryState::Ready(target)))
                        .await
                } else {
                    self.open_other_terminal(target).await.map(|_| ())
                };
                // A vida do primeiro uso segue no laço da abertura: quando a tela sair, a sessão volta a esperar a conversa.
                if result.is_ok() && !super::super::other_terminal::targets::is_onboarding(&target_check) {
                    config.opening.lock().await.remove(name);
                }
                result
            }
            Ok(OtherDiscoveryState::Opening(opening))
                if opening.spec.name == name
                    && opening.binding.name == name
                    && opening.spec.surface == crate::session_open::Surface::Terminal =>
            {
                // A tela do primeiro uso saiu ou o bilhete foi limpo por `/clear`: fecha a vida anterior e volta a esperar a conversa.
                let needs_reconcile = self.entries.lock().await.values().any(|entry| entry.name == name
                    && matches!(&entry.handle, EntryHandle::OtherTerminal { target, .. }
                        if opening.cleared || super::super::other_terminal::targets::is_onboarding(target)));
                if needs_reconcile {
                    return Some(self.reconcile_other_entered(name, Some(OtherDiscoveryState::Opening(opening))).await
                        .and(Err(failure("other_terminal_starting"))));
                }
                // O `agy` só cria a conversa no primeiro prompt: sem entregar o prompt inicial que a abertura
                // pôs na fila, a sessão nunca sai daqui. A entrega é a mesma da rota de entrada, com a fila e a
                // prova de sempre; enquanto o pane não está pronto, ela adia e a próxima volta tenta de novo.
                if opening.spec.provider == crate::session_open::AgentProvider::Antigravity
                    && !self.queue_held(name)
                    && hangar_runtime_queue::undelivered(&opening.dirs.claude, name)
                {
                    match super::super::other_terminal::storage::open((&opening).into()).await {
                        Ok((store, lease)) => {
                            let queue = QueueActor::start(store, lease);
                            if let Err(error) = super::super::other_terminal::send_opening(&opening, &queue, &config.options).await {
                                tracing::debug!(session = %name, code = %error.code, "prompt inicial ainda não entregue");
                            }
                            let _ = queue.shutdown().await;
                        }
                        Err(error) => tracing::debug!(session = %name, code = %error.code, "fila da abertura ocupada"),
                    }
                }
                config.opening.lock().await.insert(name.into(), opening);
                config.wake.notify_one();
                Err(failure("other_terminal_starting"))
            }
            _ => Err(failure("runtime_binding")),
        })
    }
    pub async fn other_info(&self, name: &str) -> Option<crate::transcript::InternalInfo> {
        let target = {
            let entries = self.entries.lock().await;
            let mut found = entries.values().filter(|entry| entry.name == name);
            match (found.next(), found.next()) {
                (
                    Some(Entry {
                        handle: EntryHandle::OtherTerminal { target, .. },
                        ..
                    }),
                    None,
                ) => Some(target.clone()),
                (None, None) => None,
                _ => return None,
            }
        };
        let life = match target {
            Some(target) => OtherDiscoveryState::Ready(*target),
            None => OtherDiscoveryState::Opening(
                self.other.get()?.opening.lock().await.get(name)?.clone(),
            ),
        };
        Some(other_internal_info(name, life))
    }
    /// Dados da sessão já adotada com conversa definitiva (fora da abertura e do primeiro uso):
    /// `/history` e `/events` lêem direto daqui sem disputar a porta de entrada (`ensure_other`).
    pub async fn other_ready_info(&self, name: &str) -> Option<crate::transcript::InternalInfo> {
        let target = {
            let entries = self.entries.lock().await;
            let mut found = entries.values().filter(|entry| entry.name == name);
            match (found.next(), found.next()) {
                (
                    Some(Entry {
                        handle: EntryHandle::OtherTerminal { target, .. },
                        ..
                    }),
                    None,
                ) if !super::super::other_terminal::targets::is_onboarding(target) => {
                    Some((**target).clone())
                }
                _ => None,
            }
        }?;
        Some(other_internal_info(name, OtherDiscoveryState::Ready(target)))
    }
    pub async fn other_opening_key(&self, name: &str) -> Option<String> {
        Some(
            self.other
                .get()?
                .opening
                .lock()
                .await
                .get(name)?
                .spec
                .key
                .clone(),
        )
    }
    pub(crate) async fn apply_other_opening_permission_mode(
        &self,
        name: &str,
        key: &str,
        mode: &str,
    ) -> Result<bool, RuntimeError> {
        let Some(config) = self.other.get() else {
            return Ok(false);
        };
        let Some(opening) = config
            .opening
            .lock()
            .await
            .get(name)
            .filter(|opening| opening.spec.key == key)
            .cloned()
        else {
            return Ok(false);
        };
        super::super::other_terminal::set_opening_permission_mode(&opening, &config.options, mode)
            .await
    }
    pub async fn queue_other_opening(
        &self,
        name: &str,
        key: &str,
        text: &str,
        id: &str,
    ) -> Result<Value, RuntimeError> {
        if !super::super::queue::queue_text_ok(text) {
            return Err(failure("invalid_text"));
        }
        let config = self
            .other
            .get()
            .ok_or_else(|| failure("other_runtime_unavailable"))?;
        let found = (config.discovery.find)(name.into())
            .await
            .ok_or_else(|| failure("other_terminal_life_changed"))??;
        if found.key() != key {
            return Err(failure("other_terminal_life_changed"));
        }
        let _name = crate::session_open::open::NameClaim::take(&found.dirs().home, name)
            .map_err(|_| failure("other_terminal_adoption_busy"))?;
        let barrier = self.barrier(key).await;
        let _guard = barrier.lock().await;
        match found {
            OtherDiscoveryState::Ready(target) => {
                self.open_other_terminal_locked(target).await?;
                let handle = self
                    .entries
                    .lock()
                    .await
                    .get(key)
                    .ok_or_else(|| failure("runtime_binding"))?
                    .handle
                    .clone();
                handle
                    .queue(
                        format!("opening:{id}"),
                        Action::Append {
                            text: text.into(),
                            delivered: false,
                            ts: None,
                            pre_transcript: true,
                            entry_id: Some(id.into()),
                        },
                    )
                    .await?;
            }
            OtherDiscoveryState::Opening(opening) => {
                let (store, lease) =
                    super::super::other_terminal::storage::open((&opening).into()).await?;
                let mut store = store;
                store
                    .exec(
                        opening.binding.generation,
                        &format!("opening:{id}"),
                        clock_sample(),
                        Action::Append {
                            text: text.into(),
                            delivered: false,
                            ts: None,
                            pre_transcript: true,
                            entry_id: Some(id.into()),
                        },
                    )
                    .map_err(|_| failure("queue_io"))?;
                let queue = QueueActor::start(store, lease);
                let sent = if self.queue_held(name) {
                    Ok(())
                } else {
                    super::super::other_terminal::send_opening(&opening, &queue, &config.options).await
                };
                queue.shutdown().await.map_err(|_| failure("queue_io"))?;
                sent?;
                config.opening.lock().await.insert(name.into(), opening);
                config.wake.notify_one();
            }
        }
        Ok(json!({"ok":true,"delivered":false,"steered":false,"native":false,"queue_id":id}))
    }
    pub async fn reconcile_other(&self, name: &str) -> Option<Result<(), RuntimeError>> {
        let config = self.other.get()?;
        let found = (config.discovery.find)(name.into()).await;
        if self.entries.lock().await.values().all(|entry| {
            entry.name != name || !matches!(entry.handle, EntryHandle::OtherTerminal { .. })
        }) {
            return found.map(|_| Err(failure("runtime_binding")));
        }
        let found = match found {
            Some(Ok(found)) => Some(found),
            Some(Err(error)) if error.code != "other_terminal_dead" => return Some(Err(error)),
            _ => None,
        };
        Some(self.reconcile_other_entered(name, found).await)
    }
    async fn reconcile_other_entered(
        &self,
        name: &str,
        next: Option<OtherDiscoveryState>,
    ) -> Result<(), RuntimeError> {
        let old = self
            .entries
            .lock()
            .await
            .values()
            .find_map(|entry| match &entry.handle {
                EntryHandle::OtherTerminal { target, .. } if entry.name == name => {
                    Some((**target).clone())
                }
                _ => None,
            })
            .ok_or_else(|| failure("runtime_binding"))?;
        let cleared_to_opening = matches!(&next, Some(OtherDiscoveryState::Opening(opening)) if opening.cleared);
        if let Some(OtherDiscoveryState::Opening(opening)) = &next
            && !super::super::other_terminal::targets::is_onboarding(&old)
            && !opening.cleared
        {
            if opening.agent.as_ref().is_some_and(|agent| {
                agent.pid == old.agent_pid
                    && crate::terminal_facts::same_birth(agent.birth, old.agent_birth)
            }) {
                return Ok(());
            }
        }
        if let Some(OtherDiscoveryState::Ready(target)) = &next {
            if old.same_life(target) && old.transcript == target.transcript {
                return Ok(());
            }
        }
        let _claim = crate::session_open::open::NameClaim::take(&old.dirs.home, name)
            .map_err(|_| failure("other_terminal_adoption_busy"))?;
        let barrier = self.barrier(&old.key).await;
        let _guard = barrier.lock().await;
        if next.is_none()
            && !self
                .other_life_ended(&OtherDiscoveryState::Ready(old.clone()))
                .await?
        {
            return Err(failure("other_terminal_life_uncertain"));
        }
        self.close_locked(&old.key, old.generation, false).await?;
        match next {
            Some(OtherDiscoveryState::Opening(opening))
                if super::super::other_terminal::targets::is_onboarding(&old) || cleared_to_opening =>
            {
                if let Some(config) = self.other.get() {
                    config.opening.lock().await.insert(name.into(), opening);
                    config.wake.notify_one();
                }
            }
            Some(OtherDiscoveryState::Ready(mut target)) => {
                let check = target.clone();
                target.generation = tokio::task::spawn_blocking(move || {
                    super::super::other_terminal::storage::desired_generation(&check)
                })
                .await
                .map_err(|_| failure("queue_worker"))??;
                target.binding.generation = target.generation;
                self.open_other_terminal_locked(target).await?;
            }
            _ => {
                if let Some(config) = self.other.get() {
                    config.opening.lock().await.remove(name);
                    if let Some(after) = &config.options.after_closed {
                        after(OtherClosed {
                            life: OtherDiscoveryState::Ready(old),
                            reason: OtherEnd::Disappeared,
                        })
                        .await?;
                    }
                }
            }
        }
        Ok(())
    }
    pub async fn other_life_ended(&self, life: &OtherDiscoveryState) -> Result<bool, RuntimeError> {
        if !mux_present(life.binding()).await? {
            return Ok(true);
        }
        let current = (self
            .other
            .get()
            .ok_or_else(|| failure("other_runtime_unavailable"))?
            .discovery
            .find)(life.name().into())
        .await;
        match current {
            Some(Ok(current))
                if current.key() == life.key()
                    && current.binding().created == life.binding().created =>
            {
                match (life.agent(), current.agent()) {
                    (Some(old), Some(now)) => Ok(old.pid != now.pid
                        || !crate::terminal_facts::same_birth(old.birth, now.birth)),
                    (Some(old), None) => {
                        let procs = self.other.get().unwrap().options.processes.clone();
                        tokio::task::spawn_blocking(move || {
                            Ok(procs.start_time(old.pid).is_none_or(|birth| {
                                !crate::terminal_facts::same_birth(birth, old.birth)
                            }))
                        })
                        .await
                        .map_err(|_| failure("other_terminal_process_worker"))?
                    }
                    _ => Ok(false),
                }
            }
            Some(Err(error)) => Err(error),
            _ => Ok(false),
        }
    }
    pub async fn close_other(&self, name: &str) -> Option<Result<Value, RuntimeError>> {
        let config = self.other.get()?;
        let current = self
            .entries
            .lock()
            .await
            .values()
            .find_map(|entry| match &entry.handle {
                EntryHandle::OtherTerminal { target, .. } if entry.name == name => {
                    Some(OtherDiscoveryState::Ready((**target).clone()))
                }
                _ => None,
            });
        let life = match current.or_else(|| {
            config
                .opening
                .try_lock()
                .ok()
                .and_then(|map| map.get(name).cloned())
                .map(OtherDiscoveryState::Opening)
        }) {
            Some(life) => life,
            None => match (config.discovery.find)(name.into()).await? {
                Ok(life) => life,
                Err(error) => return Some(Err(error)),
            },
        };
        Some(self.close_other_life(life).await)
    }
    /// Encerra a sessão de outro terminal apenas se ela ainda corresponder à vida capturada na abertura.
    pub async fn close_other_if_life(
        &self,
        name: &str,
        expected_life: &str,
    ) -> Option<Result<Value, RuntimeError>> {
        let config = self.other.get()?;
        let current = self
            .entries
            .lock()
            .await
            .values()
            .find_map(|entry| match &entry.handle {
                EntryHandle::OtherTerminal { target, .. } if entry.name == name => {
                    Some(OtherDiscoveryState::Ready((**target).clone()))
                }
                _ => None,
            });
        let life = match current.or_else(|| {
            config
                .opening
                .try_lock()
                .ok()
                .and_then(|map| map.get(name).cloned())
                .map(OtherDiscoveryState::Opening)
        }) {
            Some(life) => life,
            None => match (config.discovery.find)(name.into()).await? {
                Ok(life) => life,
                Err(error) => return Some(Err(error)),
            },
        };
        if !expected_life.starts_with("k:") {
            // `t:` não é única no mesmo segundo; aborta sem encerrar.
            return Some(Err(failure("other_terminal_life_unverifiable")));
        }
        let key_life = crate::list::links::session_life(Some(life.key()), None);
        if key_life.as_deref() != Some(expected_life) {
            return Some(Ok(json!({"closed": false, "replaced": true})));
        }
        Some(self.close_other_life_checked(life, Some(expected_life)).await)
    }
    pub(super) async fn close_other_life(
        &self,
        life: OtherDiscoveryState,
    ) -> Result<Value, RuntimeError> {
        self.close_other_life_checked(life, None).await
    }
    async fn close_other_life_checked(
        &self,
        life: OtherDiscoveryState,
        expected_life: Option<&str>,
    ) -> Result<Value, RuntimeError> {
        let _claim = crate::session_open::open::NameClaim::take(&life.dirs().home, life.name())
            .map_err(|_| failure("other_terminal_adoption_busy"))?;
        let _closed =
            super::super::lifecycle::ClosedIngress::acquire_exclusive(&self.ingress, life.name())
                .await?;
        let barrier = self.barrier(life.key()).await;
        let _guard = barrier.lock().await;
        if let Some(expected) = expected_life {
            if crate::list::links::session_life(Some(life.key()), None).as_deref() != Some(expected) {
                return Ok(json!({"closed": false, "replaced": true}));
            }
            if mux_present(life.binding()).await? {
                let Some(found) = (self.other.get().unwrap().discovery.find)(life.name().into()).await else {
                    return Ok(json!({"closed": false, "replaced": true}));
                };
                let found = found?;
                if crate::list::links::session_life(Some(found.key()), None).as_deref() != Some(expected) {
                    return Ok(json!({"closed": false, "replaced": true}));
                }
            }
        }
        self.close_locked(life.key(), life.generation(), false)
            .await?;
        let result = async {
            if mux_present(life.binding()).await? {
                let found = (self.other.get().unwrap().discovery.find)(life.name().into())
                    .await
                    .ok_or_else(|| failure("other_terminal_life_changed"))??;
                if found.key() != life.key()
                    || found.binding().created != life.binding().created
                    || found.agent().zip(life.agent()).is_some_and(|(new, old)| {
                        new.pid != old.pid
                            || !crate::terminal_facts::same_birth(new.birth, old.birth)
                    })
                {
                    return Err(failure("other_terminal_life_changed"));
                }
                let output = mux(
                    life.binding(),
                    vec![
                        "kill-session".into(),
                        "-t".into(),
                        super::super::claude_terminal::session_target(life.name()),
                    ],
                )
                .await;
                if output.code != Some(0) {
                    return Err(failure("other_terminal_kill_failed"));
                }
                let end = std::time::Instant::now() + Duration::from_secs(5);
                while mux_present(life.binding()).await? {
                    if std::time::Instant::now() >= end {
                        return Err(failure("other_terminal_kill_unconfirmed"));
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            if let Some(agent) = life.agent() {
                let processes = self.other.get().unwrap().options.processes.clone();
                if super::super::lifecycle::wait_absent(
                    &*processes,
                    agent.pid,
                    agent.birth,
                    "other_terminal_agent_still_alive",
                )
                .await
                .is_err()
                {
                    super::super::claude_reopen::stop_tree(vec![(agent.pid, agent.birth)]).await?;
                    super::super::lifecycle::wait_absent(
                        &*processes,
                        agent.pid,
                        agent.birth,
                        "other_terminal_agent_still_alive",
                    )
                    .await?;
                }
            }
            Ok::<_, RuntimeError>(())
        }
        .await;
        if let Err(error) = result {
            if let OtherDiscoveryState::Ready(target) = &life {
                let _ = self.open_other_terminal_locked(target.clone()).await;
            }
            return Err(error);
        }
        // O shell do painel (`term-<nome>`) sai junto, só com a marca de que é nosso.
        let hidden = format!("term-{}", life.name());
        let marked = mux(life.binding(), vec!["show-options".into(), "-v".into(), "-t".into(), format!("={hidden}:"), "@cp_hidden".into()]).await;
        if marked.code == Some(0) && marked.stdout.trim() == "1" {
            let target = super::super::claude_terminal::session_target(&hidden);
            if mux(life.binding(), vec!["kill-session".into(), "-t".into(), target]).await.code != Some(0) {
                tracing::warn!(session = %life.name(), "shell escondido do Pi/omp/Kimi não fechou");
            }
        }
        let config = self.other.get().unwrap();
        config.opening.lock().await.remove(life.name());
        let location = match &life {
            OtherDiscoveryState::Ready(target) => {
                super::super::other_terminal::storage::Location::from(target)
            }
            OtherDiscoveryState::Opening(opening) => {
                super::super::other_terminal::storage::Location::from(opening)
            }
        };
        let (mut store, lease) = super::super::other_terminal::storage::open(location).await?;
        store
            .exec(
                life.generation(),
                &format!("closed:{}:{}", life.key(), life.generation()),
                clock_sample(),
                Action::Clear,
            )
            .map_err(|_| failure("queue_io"))?;
        store.ensure_projection().map_err(|_| failure("queue_io"))?;
        drop(store);
        drop(lease);
        let warnings = match &config.options.after_closed {
            Some(after) => match after(OtherClosed {
                life: life.clone(),
                reason: OtherEnd::Requested,
            })
            .await
            {
                Ok(warnings) => warnings,
                Err(error) => vec![json!({"code":error.code})],
            },
            None => vec![],
        };
        Ok(json!({"closed":true,"killed":true,"warnings":warnings}))
    }
    /// Sessão de terminal de outro provedor ainda em abertura (antes do 1º prompt/transcript).
    pub(crate) async fn other_opening(&self, name: &str) -> Option<super::super::other_terminal::OtherOpening> {
        self.other.get()?.opening.lock().await.get(name).cloned()
    }
    /// Remove estado em memória de terminal Antigravity/Kimi (`opening` e entrada adotada) após encerrar
    /// uma tentativa que falhou, evitando que o rollback confunda o destino morto com a origem restaurada.
    pub(crate) async fn clear_other_state(&self, name: &str, expected_key: &str) {
        let entry = self.entries.lock().await.values().find_map(|entry| match &entry.handle {
            EntryHandle::OtherTerminal { target, .. }
                if entry.name == name && target.key == expected_key =>
            {
                Some((target.key.clone(), target.generation))
            }
            _ => None,
        });
        if let Some((key, generation)) = entry {
            let _ = self.close(&key, generation).await;
        }
        if let Some(config) = self.other.get() {
            let mut opening = config.opening.lock().await;
            if opening.get(name).is_some_and(|item| item.spec.key == expected_key) {
                opening.remove(name);
            }
        }
    }
    /// Troca de superfície ou de agente: o pane e o agente saem como no fechamento, mas fila, grupo, convites e
    /// o resto da sessão ficam, porque ela segue no mesmo nome. Quem chama segura a porta de entrada.
    pub async fn stop_other_for_switch(&self, name: &str) -> Result<(), RuntimeError> {
        let ready = self.entries.lock().await.values().find_map(|entry| match &entry.handle {
            EntryHandle::OtherTerminal { target, .. } if entry.name == name => Some((**target).clone()),
            _ => None,
        });
        let life = match ready.clone() {
            Some(target) => OtherDiscoveryState::Ready(target),
            None => OtherDiscoveryState::Opening(
                self.other_opening(name)
                    .await
                    .ok_or_else(|| failure("other_terminal_not_open"))?,
            ),
        };
        let barrier = self.barrier(life.key()).await;
        let _guard = barrier.lock().await;
        if ready.is_some() {
            self.close_locked(life.key(), life.generation(), false).await?;
        }
        let stopped = async {
            if mux_present(life.binding()).await? {
                if ready.is_none() {
                    let target = super::super::claude_terminal::session_target(life.name());
                    let shown = mux(life.binding(), vec!["show-environment".into(), "-t".into(), target, "CP_SESSION_KEY".into()]).await;
                    let live_key = (shown.code == Some(0))
                        .then(|| shown.stdout.trim().strip_prefix("CP_SESSION_KEY="))
                        .flatten();
                    if live_key != Some(life.key()) {
                        return Err(failure("other_terminal_life_changed"));
                    }
                }
                let output = mux(life.binding(), vec!["kill-session".into(), "-t".into(), super::super::claude_terminal::session_target(life.name())]).await;
                if output.code != Some(0) { return Err(failure("other_terminal_kill_failed")); }
                let end = std::time::Instant::now() + Duration::from_secs(5);
                while mux_present(life.binding()).await? {
                    if std::time::Instant::now() >= end {
                        if let Some(config) = self.other.get() {
                            let mut opening = config.opening.lock().await;
                            if opening.get(life.name()).is_some_and(|item| item.spec.key == life.key()) {
                                opening.remove(life.name());
                            }
                        }
                        return Err(failure("other_terminal_kill_unconfirmed"));
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            if let Some(config) = self.other.get() {
                let mut opening = config.opening.lock().await;
                if opening.get(life.name()).is_some_and(|item| item.spec.key == life.key()) {
                    opening.remove(life.name());
                }
            }
            if let Some(agent) = life.agent() {
                let processes = self.other.get().ok_or_else(|| failure("other_terminal_unavailable"))?.options.processes.clone();
                if super::super::lifecycle::wait_absent(&*processes, agent.pid, agent.birth, "other_terminal_agent_still_alive").await.is_err() {
                    super::super::claude_reopen::stop_tree(vec![(agent.pid, agent.birth)]).await?;
                    super::super::lifecycle::wait_absent(&*processes, agent.pid, agent.birth, "other_terminal_agent_still_alive").await?;
                }
            }
            Ok::<_, RuntimeError>(())
        }.await;
        if let Err(error) = stopped {
            if let Some(target) = ready
                && let Err(reopen) = self.open_other_terminal_locked(target).await
            {
                tracing::warn!(session = %name, code = %reopen.code, "o terminal não voltou depois da troca que não fechou");
                self.diag.report("runtime.registration_failed", name, &reopen.code, "o ator do terminal não voltou depois de um fechamento para troca que falhou");
            }
            return Err(error);
        }
        if let Some(config) = self.other.get() { config.opening.lock().await.remove(life.name()); }
        Ok(())
    }
    pub(super) fn stop_other_watch(&self) {
        if let Some(config) = self.other.get() {
            config
                .watch
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
        }
    }
}
fn clock_sample() -> ClockSample {
    ClockSample {
        monotonic_s: 0.0,
        epoch_s: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |time| time.as_secs_f64()),
    }
}
async fn mux(
    binding: &crate::terminal_input::TerminalBinding,
    args: Vec<String>,
) -> crate::session_open::terminal::MuxOutput {
    ProcessMux::default()
        .run(binding.mux_argv.iter().cloned().chain(args).collect())
        .await
}
async fn mux_present(
    binding: &crate::terminal_input::TerminalBinding,
) -> Result<bool, RuntimeError> {
    let output = mux(
        binding,
        vec![
            "has-session".into(),
            "-t".into(),
            super::super::claude_terminal::session_target(&binding.name),
        ],
    )
    .await;
    match output.code {
        Some(0) => Ok(true),
        Some(1) if output.stdout.trim().is_empty() && output.stderr.trim().is_empty() => Ok(false),
        Some(_) if crate::list::mux::is_absence(output.stderr.trim()) => Ok(false),
        _ => Err(failure("other_terminal_mux_unavailable")),
    }
}

impl RuntimeRegistry {
    pub async fn other_cleanup_allowed(
        &self,
        life: &OtherDiscoveryState,
    ) -> Result<bool, RuntimeError> {
        if !mux_present(life.binding()).await? {
            return Ok(true);
        }
        let current = (self
            .other
            .get()
            .ok_or_else(|| failure("other_runtime_unavailable"))?
            .discovery
            .find)(life.name().into())
        .await;
        match current {
            Some(Ok(OtherDiscoveryState::Opening(opening)))
                if opening.spec.key == life.key()
                    && opening.binding.created == life.binding().created
                    && opening.binding.generation == life.generation()
                    && opening.spec.provider.name() == life.provider()
                    && opening.agent.is_none() =>
            {
                self.other_life_ended(life).await
            }
            _ => Ok(false),
        }
    }
}

fn other_internal_info(
    name: &str,
    life: OtherDiscoveryState,
) -> crate::transcript::InternalInfo {
    crate::transcript::InternalInfo {
        provider: life.provider().into(),
        jsonl: life.transcript().map(PathBuf::from),
        session_key: life.binding().conversation.clone(),
        history: json!({"queue":super::super::queue::projection_path(life.projection_dir(),name)}),
        headless: false,
        lifecycle_id: Some(life.lifecycle_id()),
        cwd: Some(match life {
            OtherDiscoveryState::Ready(target) => target.cwd.into(),
            OtherDiscoveryState::Opening(opening) => opening.spec.cwd.into(),
        }),
    }
}

#[cfg(test)]
mod transfer_adoption_tests {
    use super::*;
    #[tokio::test]
    async fn recovery_adoption_keeps_the_transfer_gate_closed_to_other_writers() {
        let registry = Arc::new(RuntimeRegistry::new("fixture".into()));
        let options = OtherOptions::new(crate::terminal_control::TerminalPool::new(),crate::provider_models::inbox::Store::new(),
            Arc::new(crate::list::procs::SystemProcs::default()),Arc::new(crate::interactions::InteractionStore::default()));
        registry.bind_other(options,OtherDiscovery {
            find:Arc::new(|name|Box::pin(async move {if name == "claude" {None} else {Some(Err(RuntimeError::new("probe_reached","descoberta alcançada")))}})),
            names:Arc::new(||Box::pin(async {Ok(Vec::new())})),
        }).unwrap();
        registry.ingress.hold_transfer("source",Duration::ZERO).await.unwrap();
        assert_eq!(registry.ensure_other("source").await.unwrap().unwrap_err().code,"session_transfer_busy");
        assert_eq!(registry.adopt_other_entered("source").await.unwrap().unwrap_err().code,"probe_reached");
        assert!(registry.ingress.enter("source",Duration::ZERO).await.is_err(),"adotar internamente não libera escritores externos");
        registry.ingress.release_transfer("source");
        registry.ingress.hold_transfer("claude",Duration::ZERO).await.unwrap();
        assert!(registry.ensure_other("claude").await.is_none(),"a porta de Claude não é uma sessão Other ocupada");
        registry.ingress.release_transfer("claude");
    }

    #[tokio::test]
    async fn other_ready_info_returns_adopted_session_without_blocking_on_transfer_gate() {
        struct FakeIo;
        impl crate::runtime::other_terminal::OtherIo for FakeIo {
            fn prove<'a>(&'a self, _: &'a crate::runtime::other_terminal::OtherTarget) -> futures_util::future::BoxFuture<'a, Result<bool, RuntimeError>> {
                Box::pin(async { Ok(true) })
            }
            fn capture<'a>(&'a self) -> futures_util::future::BoxFuture<'a, Result<crate::runtime::other_terminal::OtherFrame, RuntimeError>> {
                Box::pin(async { Ok(crate::runtime::other_terminal::OtherFrame::from_styled("> \n".into())) })
            }
            fn write<'a>(&'a self, _: &'a crate::runtime::other_terminal::OtherTarget, _: &'a str, _: bool, _: Option<&'a crate::runtime::other_terminal::OtherWriteGuard>) -> futures_util::future::BoxFuture<'a, Result<(), RuntimeError>> {
                Box::pin(async { Ok(()) })
            }
            fn kimi_permission(&self) -> futures_util::future::BoxFuture<'_, Result<Option<String>, RuntimeError>> {
                Box::pin(async { Ok(None) })
            }
            fn release<'a>(&'a self) -> futures_util::future::BoxFuture<'a, ()> {
                Box::pin(async {})
            }
        }
        // O pid do cenário existe de verdade em algumas máquinas, e o fechamento esperaria aquele processo sair.
        struct AgentGone;
        impl crate::list::procs::ProcessView for AgentGone {
            fn children(&self, _: Duration) -> std::io::Result<Arc<crate::list::procs::ChildrenMap>> { Ok(Arc::default()) }
            fn argv(&self, _: i64) -> Vec<String> { Vec::new() }
            fn cwd(&self, _: i64) -> Option<PathBuf> { None }
            fn env_var(&self, _: i64, _: &str) -> std::io::Result<Option<std::ffi::OsString>> { Ok(None) }
            fn start_time(&self, _: i64) -> Option<f64> { None }
            fn recipe(&self, _: i64) -> std::io::Result<crate::list::procs::ProcessRecipe> { Err(std::io::ErrorKind::NotFound.into()) }
        }
        let root = tempfile::tempdir().unwrap();
        let registry = Arc::new(RuntimeRegistry::new("fixture".into()));
        let mut options = OtherOptions::new(
            crate::terminal_control::TerminalPool::new(),
            crate::provider_models::inbox::Store::new(),
            Arc::new(AgentGone),
            Arc::new(crate::interactions::InteractionStore::default()),
        );
        options.tick = Duration::from_secs(60);
        options.io_override = Some(Arc::new(FakeIo));
        registry.bind_other(options, OtherDiscovery {
            find: Arc::new(|_| Box::pin(async { None })),
            names: Arc::new(|| Box::pin(async { Ok(Vec::new()) })),
        }).unwrap();

        let transcript = root.path().join("transcript_full.jsonl");
        std::fs::write(&transcript, b"").unwrap();
        let mut target = crate::runtime::other_terminal::OtherTarget {
            key: "life-agy".into(),
            generation: 1,
            name: "agy-ready".into(),
            provider: hangar_transcript::Provider::Antigravity,
            binding: crate::terminal_input::TerminalBinding {
                name: "agy-ready".into(),
                pane: "%9".into(),
                conversation: "conv-1234".into(),
                generation: 1,
                created: 100,
                mux_argv: vec!["tmux".into()],
                windows: false,
                clipboard_lock_path: None,
            },
            pane_address: "%9".into(),
            dirs: crate::list::discover_other::Dirs {
                home: root.path().to_owned(),
                claude: root.path().join(".claude"),
                codex_home: root.path().join(".codex"),
                pi_sessions: root.path().join(".pi"),
                omp_config: root.path().join(".omp"),
                omp_agent: root.path().join(".omp/agent"),
                kimi_home: root.path().join(".kimi"),
            },
            cwd: root.path().to_string_lossy().into_owned(),
            pane_pid: 100,
            agent_pid: 101,
            agent_birth: 100.0,
            transcript: transcript.clone(),
            state_path: root.path().join("state.json"),
            lease_path: root.path().join("state.lock"),
            projection_dir: root.path().join("queue"),
            config_dirs: vec![],
            created: 100.0,
        };
        registry.open_other_terminal(target.clone()).await.unwrap();

        // Mesmo com a porta de transferência fechada, `other_ready_info` responde direto.
        registry.ingress.hold_transfer("agy-ready", Duration::ZERO).await.unwrap();
        let ready = registry.other_ready_info("agy-ready").await.expect("sessão adotada deve responder direto");
        assert_eq!(ready.provider, "antigravity");
        assert_eq!(ready.jsonl.as_deref(), Some(transcript.as_path()));
        registry.ingress.release_transfer("agy-ready");
        registry.close_other("agy-ready").await;

        // Vida provisória de onboarding continua exigindo `ensure_other` (retorna None em `other_ready_info`).
        target.name = "agy-onboard".into();
        target.key = "life-onboard".into();
        target.binding.name = "agy-onboard".into();
        target.binding.conversation = crate::runtime::other_terminal::targets::onboarding_conversation(&target.key);
        target.state_path = root.path().join("state-ob.json");
        target.lease_path = root.path().join("state-ob.lock");
        registry.open_other_terminal(target).await.unwrap();
        assert!(registry.other_ready_info("agy-onboard").await.is_none());
        assert!(registry.other_info("agy-onboard").await.is_some());
        registry.close_other("agy-onboard").await;
    }
}
