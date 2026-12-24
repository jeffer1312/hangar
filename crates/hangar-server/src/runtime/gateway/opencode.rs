//! OpenCode no registro: o ator de cada sessão fala com o serviço local que todas dividem. Não há processo próprio
//! nem cano; o terminal, quando aberto, é outro cliente da mesma conversa.
use super::*;
use super::super::{codex_sidecar,opencode_launch,opencode_link::{self,OpenCodeConnection},opencode_sidecar};
use crate::state::capture::{MuxProcess,TIMEOUT};
use hangar_opencode::{client::Client,events::Hub};

/// Prazo da abertura da conversa: cobre o serviço que ainda vai subir.
const READY_WAIT:Duration = Duration::from_secs(45);

/// Pelo ator, e não direto no hub: só a sessão que pediu recebe o motivo de não abrir.
async fn reconnect(handle:&RuntimeHandle) -> Result<(),RuntimeError> {
    handle.command(RuntimeCommand { operation_id:crate::mods::state::random_hex(16),kind:OperationKind::Restart,payload:json!({}) }).await.map(drop)
}

impl RuntimeRegistry {
    /// A ligação única com o serviço do OpenCode, dividida por todas as sessões dele.
    pub fn opencode_hub(&self) -> Arc<Hub> {
        self.opencode.get_or_init(||{
            let policy = self.policy.clone();
            Arc::new(Hub::new(move||opencode_launch::service(&policy.codex_environment())))
        }).clone()
    }

    fn opencode_dirs(&self) -> (PathBuf,PathBuf) {
        let env = self.policy.codex_environment();
        (opencode_sidecar::dir(&env.home),env.claude_base.join(".hangar-queue"))
    }

    pub(crate) async fn opencode_session(&self,name:&str) -> Option<(String,u64,RuntimeHandle)> {
        self.entries.lock().await.iter().find_map(|(key,entry)|match &entry.handle {
            EntryHandle::Headless(handle) if entry.name == name && entry.provider == "opencode" => Some((key.clone(),entry.generation,handle.clone())),
            _ => None,
        })
    }

    /// `Ok(None)`: `name` não é sessão do OpenCode.
    pub async fn opencode_meta(&self,name:&str) -> Result<Option<Value>,RuntimeError> {
        let path = codex_sidecar::path(&self.opencode_dirs().0,name);
        match tokio::task::spawn_blocking(move||codex_sidecar::read(&path)).await {
            Ok(Ok(meta)) => Ok(meta.map(Value::Object)),
            Ok(Err(_)) => Err(RuntimeError::new("opencode_sidecar_unreadable","o arquivo da sessão do OpenCode existe e não foi lido")),
            Err(_) => Err(failure("sidecar_job")),
        }
    }

    /// Abre o ator da sessão. `start`: sobe o serviço do OpenCode se ele estiver parado; sem isso o ator só espera.
    /// `None`: não há sessão do OpenCode com esse nome.
    pub async fn open_opencode(&self,name:&str,start:bool) -> Option<Result<(),RuntimeError>> {
        let meta = match self.opencode_meta(name).await { Ok(meta) => meta?, Err(error) => return Some(Err(error)) };
        Some(self.open_opencode_meta(name,meta,start).await)
    }

    async fn open_opencode_meta(&self,name:&str,meta:Value,start:bool) -> Result<(),RuntimeError> {
        let key = meta["key"].as_str().filter(|key|!key.is_empty()).ok_or_else(||RuntimeError::new("launch_meta","sidecar sem `key`"))?.to_owned();
        let barrier = self.barrier(&key).await;
        let _guard = barrier.lock().await;
        if let Some((_,_,handle)) = self.opencode_session(name).await {
            if start { reconnect(&handle).await?; }
            return Ok(());
        }
        if self.has_entry(Some(&key),name).await {
            return Err(RuntimeError::new("opencode_entry_conflict","já há outra sessão aberta aqui com este nome ou chave"));
        }
        let env = self.policy.codex_environment();
        let (dir,queue_dir) = self.opencode_dirs();
        let setup = {
            let (env,meta) = (env.clone(),meta.clone());
            tokio::task::spawn_blocking(move||opencode_launch::setup(&env,&meta,start)).await.map_err(|_|failure("launch_job"))??
        };
        let (state_path,lease_path) = super::super::codex_terminal::queue_files(&queue_dir,&key);
        let lease = wait_lease(&lease_path).await?;
        let generation = {
            let (state,queue,key,name) = (state_path.clone(),queue_dir.clone(),key.clone(),name.to_owned());
            tokio::task::spawn_blocking(move||open_observed_store(&state,&queue,QueueState::new(&key,1,&name,Vec::new())).map(|store|store.state().generation)).await
                .map_err(|_|failure("queue_job"))?.map_err(|_|failure("queue_state_read"))?
        };
        let store = open_store(&state_path,&queue_dir,&key,generation,name,lease.clone()).await?;
        let mut metadata = meta;
        metadata["key"] = json!(key);
        metadata["rollout_path"] = json!(setup.mirror.to_string_lossy());
        // Contador dos ids de operação: recomeçar do zero repetiria os da vida anterior.
        if let Some(counter) = store.state().runtime_state["view"].get("runtime_counter") { metadata["runtime_counter"] = counter.clone(); }
        let target = RuntimeTarget { key:key.clone(),generation,name:name.into(),provider:"opencode".into(),
            binding:CanoBinding { pid:0,escuta:String::new(),token:String::new(),versao:2 },transcript:setup.mirror.clone(),
            created:metadata["created"].as_f64().unwrap_or(0.0),metadata:metadata.clone(),lease_path:lease_path.clone(),state_path,projection_dir:queue_dir };
        let conversation = setup.conversation.clone();
        let queue = QueueActor::start(store,lease);
        let revision = self.revisions.lock().await.entry(key.clone()).or_insert_with(||Arc::new(AtomicU64::new(0))).clone();
        let engine = RuntimeEngine::new("opencode",metadata.clone(),generation,ClockSample { monotonic_s:0.0,epoch_s:hangar_core::clock::wall_now() })
            .map(|engine|engine.with_policy(self.policy.clone()).with_publisher(self.events.clone()).with_revision(revision))
            .and_then(|engine|match &self.interactions { Some(store) => engine.with_interactions(key.clone(),store.clone()), None => Ok(engine) });
        let engine = match engine {
            Ok(engine) => engine.with_launch(LaunchConfig { sidecar_dir:dir,backoff:self.respawn_base })
                .with_live(self.live_sender(name)).with_lifecycle(self.self_ref.get().cloned()),
            Err(error) => {
                if let Err(stop) = queue.shutdown().await { tracing::warn!(key=%key,code=%error.code,stop=?stop.kind(),"fila não fechou depois da falha ao abrir o OpenCode"); }
                return Err(error);
            }
        };
        let handle = RuntimeActor::spawn(target.clone(),queue,OpenCodeConnection::new(self.opencode_hub(),setup),engine);
        self.entries.lock().await.insert(key.clone(),Entry { generation,handle:EntryHandle::Headless(handle.clone()),lease_path,name:name.into(),mods_life:0,
            provider:"opencode".into(),account_key:None,relaunch:None,settings_owner:None,
            mode_source:crate::terminal_facts::ModeSource { binding:crate::interactions::InteractionBinding { key:key.clone(),generation,conversation },
                transcript:target.transcript,confirmed:metadata["permission_mode"].as_str().filter(|mode|*mode != "plan").map(str::to_owned) },
            live:self.live_sender(name),runtime_target:None,cano_birth:None,auto_respawn:None,respawn_inflight:false });
        let error = match handle.snapshot().await {
            Ok(snapshot) => match snapshot["error"].as_str() { None => return Ok(()), Some(code) => RuntimeError::new(code,"ator do runtime terminou ao abrir") },
            Err(error) => error,
        };
        if let Err(close) = self.close_locked(&key,generation,false).await { tracing::warn!(key=%key,code=%close.code,"sessão não fechou depois de abrir com erro"); }
        Err(error)
    }

    /// Espera a conversa abrir; o motivo de não abrir (OpenCode ausente, versão antiga, pasta recusada) sai no erro.
    pub async fn opencode_ready(&self,name:&str) -> Result<(),RuntimeError> {
        let Some((_,_,handle)) = self.opencode_session(name).await else { return Err(failure("runtime_binding")) };
        let end = tokio::time::Instant::now() + READY_WAIT;
        loop {
            let view = handle.view().await?;
            if view["ready"] == true { return Ok(()); }
            let state = &view["public_state"];
            if let Some(code) = state["problema"].as_str().filter(|code|code.starts_with("opencode_")) {
                return Err(RuntimeError::new(code,state["problema_detalhe"].as_str().unwrap_or("o OpenCode não abriu a conversa")));
            }
            if tokio::time::Instant::now() >= end { return Err(RuntimeError::new("opencode_not_ready","a conversa do OpenCode não abriu a tempo")); }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Para uma troca pedida com o serviço parado: sobe-o e espera a conversa voltar.
    pub async fn opencode_awake(&self,name:&str) -> Result<(),RuntimeError> {
        let Some((_,_,handle)) = self.opencode_session(name).await else { return Err(failure("runtime_binding")) };
        reconnect(&handle).await?;
        self.opencode_ready(name).await
    }

    fn opencode_mux(&self) -> Option<MuxProcess> { self.watcher.get().map(|watcher|MuxProcess::new(watcher.mux_program(),TIMEOUT)) }

    /// O terminal da sessão está aberto. O registro de abertura não sabe: abrir e fechar o pane não mexe nele.
    pub async fn opencode_pane_open(&self,name:&str) -> Result<bool,RuntimeError> {
        let Some(mux) = self.opencode_mux() else { return Ok(false) };
        mux.has_session(name).await.ok_or_else(||RuntimeError::new("close_kill_mux","o multiplexador não respondeu; não sei se o terminal está aberto"))
    }

    /// Grava o arquivo da sessão e abre a conversa, com o terminal se `terminal`.
    pub(crate) async fn enter_opencode(&self,name:&str,meta:&Value,terminal:bool) -> Result<(),RuntimeError> {
        let (dir,owned,fields) = (self.opencode_dirs().0,name.to_owned(),meta.as_object().cloned().unwrap_or_default());
        tokio::task::spawn_blocking(move||codex_sidecar::put(&dir,&owned,&fields)).await.map_err(|_|failure("sidecar_job"))?
            .map_err(|_|RuntimeError::new("opencode_sidecar_io","o arquivo da sessão do OpenCode não foi gravado"))?;
        self.open_opencode(name,true).await.ok_or_else(||failure("runtime_binding"))??;
        self.opencode_ready(name).await?;
        if !terminal { return Ok(()); }
        let env = self.codex_environment();
        let watcher = self.watcher.get().ok_or_else(||RuntimeError::new("runtime_binding","sem a vigia do terminal"))?;
        let mut target = crate::session_open::terminal::TerminalEnv::local(&env.home,&env.base);
        target.program = watcher.mux_program();
        let pane = crate::session_open::opencode::pane(&env,name,meta)?;
        crate::session_open::terminal::spawn(&watcher.spawn_mux(),&target,&pane).await
            .map(drop).map_err(|error|RuntimeError::new(error.code,"o terminal do OpenCode não abriu"))
    }

    /// Tira do OpenCode a sessão que segue noutro agente ou noutra máquina: o ator, o terminal e o arquivo saem; a fila e a
    /// conversa ficam. Quem chama já parou a conversa.
    pub(crate) async fn leave_opencode(&self,name:&str,key:&str) -> Result<(),RuntimeError> {
        if self.opencode_meta(name).await?.is_none_or(|meta|meta["key"] != key) { return Ok(()); }
        if let Some((_,generation,_)) = self.opencode_session(name).await.filter(|(open,..)|open == key) { self.close(key,generation).await?; }
        if self.opencode_pane_open(name).await? && let Some(mux) = self.opencode_mux() && mux.kill_session(name).await != Some(true) {
            return Err(RuntimeError::new("session_kill_unconfirmed","o terminal do OpenCode não fechou"));
        }
        let (dir,owned) = (self.opencode_dirs().0,name.to_owned());
        tokio::task::spawn_blocking(move||codex_sidecar::locked(&dir,&owned,|path|match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        })).await.map_err(|_|failure("sidecar_job"))?.map_err(|_|RuntimeError::new("opencode_sidecar_io","o arquivo da sessão do OpenCode não saiu"))
    }

    /// A vista do ator, com os subagentes em `subagents`. `None`: `name` não é sessão do OpenCode aberta aqui.
    pub async fn opencode_view(&self,name:&str) -> Option<Result<Value,RuntimeError>> {
        let (_,_,handle) = self.opencode_session(name).await?;
        Some(handle.view().await)
    }

    async fn opencode_conversation(&self,name:&str) -> Result<String,RuntimeError> {
        let view = self.opencode_view(name).await.ok_or_else(||failure("runtime_binding"))??;
        view["conversation_id"].as_str().map(str::to_owned).ok_or_else(||failure("runtime_binding"))
    }

    /// Para o subagente e o que ele abriu. `Ok(false)`: nada dele estava rodando, inclusive com o serviço parado.
    pub async fn stop_opencode_subagent(&self,name:&str,agent:&str) -> Result<bool,RuntimeError> {
        let conversation = self.opencode_conversation(name).await?;
        let hub = self.opencode_hub();
        match hub.client(false).await {
            Ok(Some(client)) => opencode_link::stop_subagent(&hub,&client,&conversation,agent).await,
            Ok(None) => Ok(false),
            Err(failure) => Err(RuntimeError::new(failure.code,&failure.detail)),
        }
    }

    /// Mensagem direta ao subagente, como a tela do OpenCode a mandaria; o serviço parado sobe para recebê-la.
    pub async fn tell_opencode_subagent(&self,name:&str,agent:&str,text:&str) -> Result<(),RuntimeError> {
        let _pass = self.ingress.enter(name,Duration::ZERO).await.map_err(|_|RuntimeError::new("session_transfer_busy","a sessão está trocando de agente"))?;
        let conversation = self.opencode_conversation(name).await?;
        self.opencode_awake(name).await?;
        let client = self.opencode_client().await?;
        let message = hangar_runtime_queue::opencode_message_id(&crate::mods::state::random_hex(16));
        opencode_link::tell_subagent(&self.opencode_hub(),&client,&conversation,agent,&message,text).await
    }

    /// Cliente do serviço para leituras fora de uma sessão (modelos); sobe o serviço se preciso.
    pub async fn opencode_client(&self) -> Result<Client,RuntimeError> {
        match self.opencode_hub().client(true).await {
            Ok(Some(client)) => Ok(client),
            Ok(None) => Err(RuntimeError::new("opencode_service_failed","o serviço do OpenCode não respondeu")),
            Err(failure) => Err(RuntimeError::new(failure.code,&failure.detail)),
        }
    }

    /// Na subida: religa cada sessão ao serviço. Ele só sobe por causa de quem tem mensagem esperando.
    pub async fn register_opencode(self:Arc<Self>) {
        self.startup.wait().await;
        let (dir,queue_dir) = self.opencode_dirs();
        let listed = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<(String,bool)>> {
            let entries = match std::fs::read_dir(&dir) { Ok(entries)=>entries,Err(error) if error.kind()==std::io::ErrorKind::NotFound=>return Ok(Vec::new()),Err(error)=>return Err(error) };
            Ok(entries.flatten().map(|entry|entry.path()).filter(|path|path.extension().is_some_and(|ext|ext == "json")).filter_map(|path|{
                let meta = codex_sidecar::read(&path).ok()??;
                let text = |field:&str|meta.get(field).and_then(Value::as_str).filter(|value|!value.is_empty());
                Some((text("name")?.to_owned(),pending(&super::super::codex_terminal::queue_files(&queue_dir,text("key")?).0)))
            }).collect())
        }).await;
        let listed = match listed {
            Ok(Ok(listed)) => listed,
            Ok(Err(error)) => {
                tracing::warn!(kind=?error.kind(),"sidecars do OpenCode ilegíveis na subida");
                self.diag.report("runtime.registration_failed","*","opencode_sidecar_dir","a pasta das sessões do OpenCode não foi lida");
                return;
            }
            Err(_) => {
                self.diag.report("runtime.registration_failed","*","opencode_sidecar_job","a leitura das sessões do OpenCode não terminou na subida");
                return;
            }
        };
        futures_util::future::join_all(listed.into_iter().map(|(name,waiting)|{
            let registry = self.clone();
            async move {
                if let Some(Err(error)) = registry.open_opencode(&name,waiting).await {
                    tracing::warn!(session=%name,code=%error.code,"sessão do OpenCode não abriu na subida");
                    registry.diag.report("runtime.registration_failed",&name,&error.code,"a sessão do OpenCode não abriu na subida do Rust");
                }
            }
        })).await;
    }
}
