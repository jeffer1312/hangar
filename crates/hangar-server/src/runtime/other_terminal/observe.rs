//! Uma leitura de arquivos e um quadro alimentam estado, interação e prévia da mesma rodada.
use super::*;
use crate::terminal_state::{ReducerFacts, ReducerMemory};
use hangar_api::state::StateEvent;

pub(super) struct Observation {
    pub state: StateEvent,
    pub memory: ReducerMemory,
    pub pending: Option<PendingInteraction>,
    pub files: Vec<crate::state::preview::HookFile>,
    pub marker: Option<(String, f64)>,
    pub now: f64,
    /// O rodapé do `agy`: modelo e esforço vão ao retrato, que a lista lê.
    pub footer: Option<crate::terminal_state::AgyFooter>,
    /// Erro de cota/rate-limit no `wire.jsonl` do Kimi no turno atual.
    pub kimi_limit_error: Option<String>,
    /// ID de credencial `kimi:<provider>` resolvido a partir da conversa/config do Kimi.
    pub kimi_account: Option<String>,
}
#[derive(Default)]
pub(super) struct FileCache {
    states: crate::list::facts_files::SharedHookStates,
    previews: crate::state::preview::HookFiles,
    agy_bypass: Option<((String, i64), bool)>,
    kimi_wire: super::kimi_status::WireTail,
    kimi_config: super::kimi_status::Stamped<toml::Table>,
    kimi_quotas: super::kimi_status::Stamped<Value>,
}
impl FileCache {
    pub(super) fn new(states: crate::list::facts_files::SharedHookStates) -> Self {
        Self { states, ..Self::default() }
    }
    /// O bypass do `agy` é flag do processo e não aparece no rodapé: o registro da abertura diz, lido uma vez por processo.
    fn agy_bypass(&mut self, target: &OtherTarget) -> bool {
        let life = (target.key.clone(), target.agent_pid);
        if let Some((seen, bypass)) = &self.agy_bypass && *seen == life { return *bypass; }
        let bypass = match crate::session_open::record::read(&target.dirs.home, &target.key) {
            Ok(spec) => spec.is_some_and(|spec| spec.permission_mode == Some(crate::session_open::PermissionMode::BypassPermissions)),
            // Guardado também na falha: reler a cada rodada faria o modo da tela alternar.
            Err(error) => {
                tracing::warn!(session = %target.name, kind = ?error.kind(), "registro do Antigravity ilegível; o modo vem do rodapé");
                false
            }
        };
        self.agy_bypass = Some((life, bypass));
        bypass
    }
    /// O Kimi não publica statusline: a barra sai da conversa, do `config.toml` e do cache de cota.
    fn kimi_line(&mut self, target: &OtherTarget, quota_cache: &std::path::Path, now: f64) -> Option<String> {
        let facts = self.kimi_wire.read(&target.transcript).ok()?.clone();
        let config = self.kimi_config.get(&target.dirs.kimi_home.join("config.toml"), |bytes| std::str::from_utf8(bytes).ok()?.parse().ok());
        let quotas = self.kimi_quotas.get(quota_cache, |bytes| serde_json::from_slice(bytes).ok());
        super::kimi_status::line(&facts, config, quotas, now)
    }
}
const MARKER_TTL_ACTIVE: std::time::Duration = std::time::Duration::from_millis(150);
const MARKER_TTL_IDLE: std::time::Duration = std::time::Duration::from_millis(400);

pub(super) fn read(
    target: &OtherTarget,
    pane: &str,
    memory: ReducerMemory,
    cache: &mut FileCache,
    interested: bool,
) -> Result<Observation, RuntimeError> {
    let now = clock().epoch_s;
    let marker_ttl = if interested { MARKER_TTL_ACTIVE } else { MARKER_TTL_IDLE };
    let marker = cache
        .states
        .marker(&target.config_dirs, &target.binding.conversation, marker_ttl)
        .filter(|marker| marker.ts >= target.agent_birth.max(target.created));
    let mut hook = marker.as_ref().map(|marker| marker.state.clone());
    let mut pending = read_pending_interaction(target)?;
    if pending
        .as_ref()
        .is_some_and(|pending| pending.approval.is_some())
        && !kimi_approval_open(pane)
    {
        pending = None;
    }
    let mut analysis = hangar_other_terminal_policy::screen(target.provider, pane);
    if target.provider == hangar_transcript::Provider::Kimi
        && hook.as_deref() != Some("awaiting_input")
    {
        match hangar_core::provider_state::kimi_turn_boundary(&target.transcript) {
            Ok(Some(boundary))
                if boundary
                    .timestamp_ms
                    .is_none_or(|timestamp| timestamp / 1000.0 >= target.agent_birth) =>
            {
                hook = Some(if boundary.open { "working" } else { "idle" }.into())
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                if hook.as_deref() == Some("idle")
                    && let Some(marker) = &marker
                    && kimi_session_mtime(&target.transcript)
                        .is_some_and(|mtime| mtime > marker.ts + 2.0)
                {
                    hook = Some("working".into());
                }
            }
        }
    }
    if pane.trim().is_empty() && hook.is_none() && pending.is_none() {
        return Err(failed("other_terminal_capture_unavailable"));
    }
    let status = crate::list::facts_files::published_status(
        Some(&target.binding.conversation),
        &target.config_dirs,
        now,
    );
    let (reduced, _) = crate::terminal_state::reduce_analysis(
        analysis,
        memory,
        ReducerFacts {
            hook_state: hook,
            hook_grace: None,
            status_line: status.map(|status| status.line).or_else(|| {
                (target.provider == hangar_transcript::Provider::Kimi)
                    .then(|| {
                        let local = std::env::var("LOCALAPPDATA").ok();
                        let quota_cache = crate::accounts::quotas::cache_path(&target.dirs.home, local.as_deref());
                        cache.kimi_line(target, &quota_cache, now)
                    })
                    .flatten()
            }),
            ..Default::default()
        },
    );
    analysis = reduced.analysis;
    let mut state = StateEvent {
        session: target.name.clone(),
        state: analysis.state,
        label: analysis.label,
        question: analysis.question,
        options: analysis.options,
        status_line: analysis.status_line,
        overlay: analysis.overlay,
        login: analysis.login,
        limited: analysis.limit_reset.is_some(),
        limit_reset: analysis.limit_reset,
        ..Default::default()
    };
    // O Antigravity diz o modo no rodapé; ele sai no mesmo campo do Claude para as telas usarem a mesma pílula.
    let footer = (target.provider == hangar_transcript::Provider::Antigravity)
        .then(|| crate::terminal_state::agy_footer(pane)).flatten();
    state.claude_permission_mode = if footer.is_some() && cache.agy_bypass(target) {
        Some("bypassPermissions".to_owned())
    } else if target.provider == hangar_transcript::Provider::Kimi {
        cache.kimi_wire.read(&target.transcript).ok().and_then(|facts| facts.permission.clone())
    } else {
        footer.as_ref().and_then(|footer| footer.mode).map(str::to_owned)
    };
    if let Some(pending) = &pending {
        state.state = "awaiting_input".into();
        if let Some(approval) = &pending.approval {
            let title = approval["titulo"].as_str().unwrap_or_default();
            let summary = approval["resumo"].as_str().unwrap_or_default();
            state.question = Some(if summary.is_empty() {
                title.into()
            } else {
                format!("{title}\n{summary}")
            });
            state.options = Some(
                approval["escolhas"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|choice| choice["label"].as_str().map(str::to_owned))
                    .collect(),
            );
        }
    }
    if pending.is_none()
        && state.state == "awaiting_input"
        && let Some(options) = &state.options
    {
        if target.provider == hangar_transcript::Provider::Antigravity
            && let Some(question) = hangar_core::terminal_state::agy_question(pane)
        {
            state.question = Some(question.question.clone());
            state.options = Some(question.options.clone());
            pending = Some(hangar_terminal_drive::agy_question_interaction(&question));
        } else {
            pending = Some(menu_interaction(state.question.clone(), options.clone()));
        }
    }
    let files = if interested {
        cache
            .previews
            .read(&target.config_dirs, &target.binding.conversation)
    } else {
        vec![]
    };
    let mut kimi_limit_error = None;
    let mut kimi_account = None;
    if target.provider == hangar_transcript::Provider::Kimi
        && let Ok(facts) = cache.kimi_wire.read(&target.transcript).cloned()
    {
        // Erro gravado antes deste processo nascer é da vida anterior: a mesma conversa retomada não pede outra troca.
        kimi_limit_error = facts
            .limit_error
            .clone()
            .filter(|_| facts.limit_error_ms.is_none_or(|ms| ms / 1000.0 >= target.agent_birth));
        let config = cache.kimi_config.get(&target.dirs.kimi_home.join("config.toml"), |bytes| {
            std::str::from_utf8(bytes).ok()?.parse().ok()
        });
        // O limite é da conta do modelo ativo quando o erro foi gravado, não do escolhido depois.
        let alias = if kimi_limit_error.is_some() { facts.limit_error_alias.as_deref() } else { facts.alias.as_deref() };
        kimi_account = super::kimi_status::credential_id(alias, config);
    }
    Ok(Observation {
        state,
        memory: reduced.memory,
        pending,
        files,
        marker: marker.map(|marker| (marker.state, marker.ts)),
        now,
        footer,
        kimi_limit_error,
        kimi_account,
    })
}

fn kimi_session_mtime(path: &std::path::Path) -> Option<f64> {
    let mtime = |path: &std::path::Path| {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|mtime| mtime.as_secs_f64())
    };
    let own = mtime(path);
    let Some(agents) = path
        .parent()
        .and_then(std::path::Path::parent)
        .filter(|path| path.file_name().is_some_and(|name| name == "agents"))
    else {
        return own;
    };
    match std::fs::read_dir(agents) {
        Ok(entries) => entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| mtime(&entry.path().join("wire.jsonl")))
            .max_by(f64::total_cmp)
            .or(own),
        Err(_) => {
            if crate::warn_limit::allow(None, "other_kimi_agents_mtime_unavailable") {
                tracing::warn!(
                    code = "other_kimi_agents_mtime_unavailable",
                    "a varredura dos agentes não respondeu; usa mtime principal"
                );
            }
            own
        }
    }
}

#[cfg(test)]
mod kimi_line_tests {
    use super::*;

    /// A barra do Kimi vem dos arquivos da máquina, sem plugin nem tela.
    #[test]
    fn kimi_line_reads_the_conversation_config_and_quota_cache() {
        let dir = tempfile::tempdir().unwrap();
        let mut target = super::super::tests::target();
        target.provider = hangar_transcript::Provider::Kimi;
        target.dirs.home = dir.path().to_owned();
        target.dirs.kimi_home = dir.path().join(".kimi-code");
        target.transcript = dir.path().join("wire.jsonl");
        std::fs::create_dir_all(&target.dirs.kimi_home).unwrap();
        std::fs::write(target.dirs.kimi_home.join("config.toml"),
            "[models.\"kimi-code/k3\"]\nprovider = \"managed:kimi-code\"\nmax_context_size = 262144\ndisplay_name = \"K3\"\n").unwrap();
        std::fs::write(&target.transcript,
            "{\"type\":\"profile.bind\",\"agentId\":\"main\",\"modelAlias\":\"kimi-code/k3\",\"thinkingEffort\":\"high\"}\n{\"type\":\"token_counting.measured\",\"agentId\":\"main\",\"tokens\":52000}\n").unwrap();
        let quota_cache = dir.path().join("cotas-cache.json");
        std::fs::write(&quota_cache,
            r#"{"kimi:managed:kimi-code":{"cota":{"estado":"lida","janelas":[{"rotulo":"30d","pct":12.0,"reset_ts":null}]}}}"#).unwrap();
        let mut cache = FileCache::default();
        assert_eq!(cache.kimi_line(&target, &quota_cache, 0.0).as_deref(), Some("🤖 K3 (high) │ 💬 ctx 52k/262k │ 🗓30d:12%"));
    }
}
