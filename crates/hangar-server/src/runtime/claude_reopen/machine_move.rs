//! Parar a origem para a mudança de máquina pelos caminhos da transferência: a parada confirma a
//! saída da árvore de processos antes de a conversa ser lida.
use super::*;
use super::super::gateway::EntryHandle;

/// O que a mudança leva da sessão parada.
pub(crate) struct MovedSource { pub spec: SessionSpec, pub conversation: String, pub transcript: PathBuf }

impl RuntimeRegistry {
    /// Pi e omp não passam pela transferência entre agentes: o estado vem do ator do terminal.
    async fn other_move_current(&self, name: &str) -> Option<Result<Current, RuntimeError>> {
        let open = self.writable(name).await.filter(|open| matches!(open.provider.as_str(), "pi" | "omp"))?;
        Some(async {
            if !open.healthy || open.busy { return Err(busy("erro_sessao_iniciando")); }
            let EntryHandle::OtherTerminal { target, handle } = open.handle else { return Err(refused("runtime_binding", "a origem mudou")) };
            let snapshot = handle.snapshot().await?;
            let state = &snapshot["view"]["public_state"];
            if state["state"] != "idle" || !state["question"].is_null() { return Err(busy("erro_sessao_trabalhando")); }
            let sid = target.binding.conversation.clone();
            if sid.is_empty() || !target.transcript.is_file() {
                return Err(refused("lifecycle_conversation", "a conversa ainda não foi identificada"));
            }
            let spec = crate::session_open::record::read(&self.codex_environment().home, &open.key)
                .map_err(|_| refused("session_spec_read", "o registro da sessão não foi lido"))?
                .filter(|spec| spec.name == name)
                .ok_or_else(|| refused("session_spec_read", "a sessão não tem registro"))?;
            Ok(Current { spec, sid, generation: open.generation,
                life: Life::Kimi { transcript: target.transcript.clone(), root: target.agent_pid }, previous_non_plan: None, settings: None })
        }.await)
    }

    async fn move_current(&self, name: &str) -> Result<Current, RuntimeError> {
        match self.other_move_current(name).await {
            Some(current) => current,
            None => {
                let current = self.transfer_current(name).await?;
                // O espelho nasce com a primeira linha: sem ele não há conversa a levar, e a recusa vem antes da parada.
                if let Life::OpenCode { transcript, .. } = &current.life && !transcript.is_file() {
                    return Err(refused("lifecycle_conversation", "a conversa ainda não foi identificada"));
                }
                Ok(current)
            }
        }
    }

    /// A sessão já aceitaria parar agora (livre, sem pergunta aberta); só confere.
    pub(crate) async fn move_ready(&self, name: &str) -> Result<(), String> {
        self.move_current(name).await.map(drop).map_err(|error| match error.code.as_str() {
            "erro_sessao_iniciando" | "erro_sessao_esperando_resposta" | "erro_sessao_trabalhando"
            | "lifecycle_busy" | "lifecycle_uncertain" | "terminal_panel_active" => "session_transfer_source_busy".to_owned(),
            "erro_fila_pendente" => "session_transfer_queue_pending".to_owned(),
            _ => error.code,
        })
    }

    /// Para o agente sem tirar spec, sidecar nem fila, e confirma a saída dos processos. A porta de entrada
    /// fica fechada só durante a parada.
    pub(crate) async fn stop_for_machine_move(&self, name: &str) -> Result<MovedSource, Stop> {
        let current = self.move_current(name).await.map_err(Stop::Before)?;
        let transcript = transfer::current_source(&current, &self.codex_environment());
        self.ingress().hold_transfer(name, Duration::from_secs(60)).await
            .map_err(|_| Stop::Before(refused("session_transfer_gate_unavailable", "a entrada da sessão não fechou")))?;
        // `Headless`: o sidecar sem terminal fica para o desfazer reabrir pelo spec.
        let stopped = self.stop_claude(name, &current, Surface::Headless).await;
        self.ingress().release_transfer(name);
        stopped.map(|()| MovedSource { spec: current.spec, conversation: current.sid, transcript })
    }
}
