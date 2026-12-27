//! Executores de destino inline (Antigravity, Kimi e OpenCode), limpeza de destino parcial e rollback
//! das origens Codex, Kimi e OpenCode na transferência entre harnesses.
use std::path::{Path, PathBuf};
use std::time::Duration;

use hangar_conversation_transfer::{
    ImportBoundary, Store, TransferError, TransferPhase, TransferRecord,
};
use serde_json::{Value, json};

use crate::accounts::AccountService;
use crate::runtime::claude_reopen::{Current, Life, STARTUP_WAIT};
use crate::runtime::gateway::RuntimeRegistry;
use crate::runtime::protocol::{OperationKind, RuntimeCommand};
use crate::session_open::terminal::TerminalEnv;
use crate::session_open::{Account, AccountSource, AgentProvider, PermissionMode, SessionSpec, Surface};

use super::{
    CanonicalPermission, OPENCODE_CREDENTIAL, Request, antigravity_launch_permission, destination_error, digest, error,
    map_to_antigravity_permission, map_to_kimi_permission, origin_metadata, processes,
    recorded_alive, source_root_and_original, stop_recorded, target_surface, transfer_error,
    unchanged_source,
};

impl RuntimeRegistry {
    pub(super) async fn transfer_to_antigravity(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        store: &Store,
        current: Current,
        source: PathBuf,
        canonical: CanonicalPermission,
        cached_only: bool,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        let account = check_antigravity_target(&service, &request.credential_id, cached_only).await?;
        let handoff = request.when_idle && self.handoff_held(name);
        let held = handoff || self.limit_held(name);
        self.transfer_queue_empty(name, &current.spec.key, held).await?;

        let fresh = self.transfer_current(name).await.map_err(transfer_error)?;
        if !unchanged_source(&current, &fresh, &env) {
            return Err(error("session_transfer_source_changed"));
        }

        let surface = target_surface(current.spec.surface, AgentProvider::Antigravity);
        let desired_mode = map_to_antigravity_permission(canonical);
        let gemini_dir = account.gemini_dir(&env.home);
        let id = hangar_core::ids::uuid4(&crate::mods::state::random_hex(16));

        let mut next = current.spec.clone();
        next.provider = AgentProvider::Antigravity;
        next.surface = surface;
        next.account = Account::Antigravity {
            gemini_home: account.gemini_home.as_ref().map(|p| p.to_string_lossy().into_owned()),
        };
        next.account_source = AccountSource::Explicit;
        next.model = request.model.clone();
        next.effort = request.effort.clone();
        next.service_tier = None;
        next.permission_mode = Some(desired_mode);
        next.conversation = None;
        next.subagent_model = None;
        next.customizations = None;
        next.code_mode = false;

        let origin = origin_metadata(name, &current, &source, &env);
        let mut record = TransferRecord {
            id: id.clone(),
            name: name.into(),
            source_life: request.source_life.clone(),
            phase: TransferPhase::Preparing,
            source: None,
            origin_meta: origin,
            destination_meta: Some(json!({
                "name": name,
                "provider": "antigravity",
                "cwd": next.cwd,
                "key": next.key,
                "config_dir": gemini_dir,
                "headless": surface == Surface::Headless,
                "model": next.model,
                "effort": next.effort,
                "permission_mode": desired_mode.name(),
                "lifecycle_id": format!("k:{}", next.key),
                "transfer_id": id,
            })),
            boundary: None,
            error_code: None,
            inline_pending: None,
        };

        let (root, original) = source_root_and_original(&current, &record.origin_meta);
        let lives = if root > 0 { processes(root)? } else { json!({}) };
        store.prepare_runtime(&id, original, lives)?;
        let mut private = store.runtime(&id)?;
        private["spec"] = serde_json::to_value(&current.spec)
            .map_err(|_| error("session_transfer_invalid_record"))?;
        private["settings"] = current.settings.clone().unwrap_or(Value::Null);
        private["source_provider"] = json!(current.spec.provider.name());
        private["source_path"] = json!(source);
        if source.as_os_str().is_empty() || !source.is_file() {
            private["source_empty"] = json!(true);
        }
        if root > 0 {
            private["root_pid"] = json!(root);
        }
        store.write_runtime(&id, &private)?;
        store.save(&record)?;

        let outcome = async {
            self.stop_claude(name, &current, Surface::Terminal)
                .await
                .map_err(|_| error("session_transfer_source_not_stopped"))?;
            private["source_stopped"] = json!(true);
            store.write_runtime(&id, &private)?;
            record.phase = TransferPhase::SourceStopped;
            store.save(&record)?;

            if held {
                let since = match &current.life {
                    Life::Terminal { target } => target.created - 900.0,
                    _ => 0.0,
                };
                self.restamp_asleep(&current.spec.key, since, true)
                    .await
                    .map_err(|_| error("session_transfer_queue_unavailable"))?;
            }

            let context = self
                .prepare_portable_context(store, &mut record, &source, &current)
                .await?;
            let omitted_images = context.as_ref().map_or(0, |c| c.omitted_images);
            if omitted_images > 0
                && let Some(meta) = record.destination_meta.as_mut()
            {
                meta["images_omitted"] = json!(true);
            }
            if let Some(context) = &context {
                let inline = hangar_conversation_transfer::render_inline_dossier(&id, context);
                record.inline_pending = Some(inline);
            }
            record.phase = TransferPhase::Imported;
            store.save(&record)?;

            match self.agent_prep() {
                Some(prep) => crate::session_open::agents::agy_pretrust(&*prep, &env.home, &env.base, &next.account, &next.cwd),
                None => tracing::warn!(session = %name, "troca para o Antigravity sem o preparo da conta; a pasta pode pedir confiança"),
            }
            record.phase = TransferPhase::Publishing;
            store.save(&record)?;
            crate::session_open::record::write(&env.home, &next)
                .map_err(|_| error("session_transfer_publish_failed"))?;

            if surface == Surface::Headless {
                let created = crate::accounts::quotas::now();
                let mut sidecar = json!({
                    "name": name,
                    "provider": "antigravity",
                    "headless": true,
                    "key": next.key,
                    "cwd": next.cwd,
                    "gemini_home": account.gemini_home,
                    "brain_dir": account.brain_dir(&env.home),
                    "conversation_id": Value::Null,
                    "model": next.model,
                    "permission_mode": desired_mode.name(),
                    "jev": next.jev,
                    "created": created,
                });
                crate::session_open::open::worktree_origin(&next, &mut sidecar);
                let dir = crate::runtime::antigravity_sidecar::dir(&env.home);
                let owned = name.to_owned();
                let meta_map = sidecar.as_object().cloned().unwrap_or_default();
                tokio::task::spawn_blocking(move || {
                    crate::runtime::codex_sidecar::put(&dir, &owned, &meta_map)
                })
                .await
                .map_err(|_| error("session_transfer_publish_failed"))?
                .map_err(|_| error("session_transfer_publish_failed"))?;

                self.open_antigravity_headless(name)
                    .await
                    .ok_or_else(|| error("session_transfer_destination_failed").with_status(502))?
                    .map_err(destination_error)?;
                self.antigravity_wait_ready(name)
                    .await
                    .map_err(destination_error)?;

                if let Some(meta) = self.antigravity_headless_meta(name).await
                    && let Some(conv) = meta["conversation_id"]
                        .as_str()
                        .filter(|s| hangar_antigravity::paths::valid_conversation_id(s))
                {
                    let transcript = Path::new(meta["brain_dir"].as_str().unwrap_or(""))
                        .join(conv)
                        .join(".system_generated/logs/transcript_full.jsonl");
                    next.conversation = Some(conv.to_owned());
                    crate::session_open::record::write(&env.home, &next)
                        .map_err(|_| error("session_transfer_publish_failed"))?;
                    if context.is_some() {
                        record.boundary = Some(ImportBoundary {
                            thread_id: conv.to_owned(),
                            rollout_path: transcript.to_string_lossy().into_owned(),
                            min_offset: 0,
                            imported_item_ids: Vec::new(),
                            prefix_digest: None,
                        });
                    }
                }
            } else {
                let watcher = self
                    .watcher_ref()
                    .ok_or_else(|| error("session_transfer_native_unavailable"))?;
                let mut terminal = TerminalEnv::local(&env.home, &env.base);
                terminal.program = watcher.mux_program();
                let runtime_cfg = hangar_core::account_env::runtime_config(&env);
                let ctx = crate::session_open::agents::AgentContext {
                    home: &env.home,
                    server_env: &env.base,
                    runtime_config: &runtime_cfg,
                    read_only: None,
                    windows: terminal.windows,
                };
                let mut launch_spec = next.clone();
                launch_spec.permission_mode = Some(antigravity_launch_permission(surface, desired_mode));
                let pane = crate::session_open::agents::pane(
                    &launch_spec,
                    crate::session_open::agents::Conversation::New(""),
                    &ctx,
                )
                .map_err(|_| error("session_transfer_destination_failed").with_status(502))?;
                crate::session_open::terminal::spawn(&watcher.spawn_mux(), &terminal, &pane)
                    .await
                    .map_err(|_| error("session_transfer_destination_failed").with_status(502))?;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                loop {
                    let adopted = self.adopt_other_entered(name).await;
                    if matches!(adopted, Some(Ok(())))
                        && let Some(target) = self.writable(name).await
                        && target.key == next.key
                        && target.provider == "antigravity"
                    {
                        if desired_mode == PermissionMode::Manual {
                            let applied = target
                                .handle
                                .command(RuntimeCommand {
                                    operation_id: format!("transfer-mode:{}", crate::mods::state::random_hex(8)),
                                    kind: OperationKind::SetPermissionMode,
                                    payload: json!({"mode": PermissionMode::Manual.name()}),
                                })
                                .await
                                .is_ok_and(|reply| reply.disposition == crate::runtime::protocol::Disposition::Accepted);
                            if !applied {
                                if tokio::time::Instant::now() >= deadline {
                                    return Err(error("session_transfer_destination_failed").with_status(502));
                                }
                                tokio::time::sleep(Duration::from_millis(200)).await;
                                continue;
                            }
                        }
                        if let Some(info) = self.other_info(name).await {
                            if let Some(meta) = record.destination_meta.as_mut()
                                && let Some(life) = info.lifecycle_id.as_deref()
                            {
                                meta["lifecycle_id"] = json!(life);
                            }
                            if context.is_some()
                                && !info.session_key.is_empty()
                                && let Some(jsonl) = info.jsonl.as_deref()
                            {
                                crate::session_open::record::remember_privacy(&env.home, &next.key, Some(&info.session_key))
                                    .map_err(|_| error("session_transfer_publish_failed"))?;
                                record.boundary = Some(ImportBoundary {
                                    thread_id: info.session_key,
                                    rollout_path: jsonl.to_string_lossy().into_owned(),
                                    min_offset: 0,
                                    imported_item_ids: Vec::new(),
                                    prefix_digest: None,
                                });
                            }
                        }
                        break;
                    }
                    if self
                        .other_opening(name)
                        .await
                        .is_some_and(|opening| opening.spec.key == next.key && opening.spec.provider == next.provider)
                    {
                        let ready = if desired_mode == PermissionMode::Manual {
                            self.apply_other_opening_permission_mode(
                                name,
                                &next.key,
                                PermissionMode::Manual.name(),
                            )
                            .await
                            .unwrap_or(false)
                        } else {
                            true
                        };
                        if ready {
                            if let Some(info) = self.other_info(name).await
                                && let Some(meta) = record.destination_meta.as_mut()
                                && let Some(life) = info.lifecycle_id.as_deref()
                            {
                                meta["lifecycle_id"] = json!(life);
                            }
                            break;
                        }
                    }
                    if tokio::time::Instant::now() >= deadline {
                        return Err(error("session_transfer_destination_failed").with_status(502));
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }

            // Só injeta o dossiê na fila retida depois de confirmar o destino, evitando contaminar a origem em rollback.
            if held && context.is_some() {
                // Sem a injeção o dossiê segue pendente e vai na próxima mensagem direta; a falha fica no log.
                if let Err(cause) = self.inject_inline_pending_into_queue(name, &next.key, &id).await {
                    tracing::warn!(session = %name, code = %cause.code, "dossiê não entrou na fila retida");
                }
            }
            self.cleanup_origin_sidecar(name, &current, AgentProvider::Antigravity, surface)
                .await;
            // Relê para preservar a limpeza de `inline_pending` feita pela injeção na fila, se ocorreu.
            if let Ok(Some(reloaded)) = store.load(&id) {
                record.inline_pending = reloaded.inline_pending;
            }
            record.phase = TransferPhase::Complete;
            store.save(&record)?;
            Ok(json!({
                "ok": true,
                "provider": "antigravity",
                "conta": request.credential_id,
                "model": next.model,
                "effort": next.effort,
                "transfer_id": id,
                "images_omitted": omitted_images > 0,
            }))
        }
        .await;

        if let Err(cause) = outcome {
            record.error_code = Some(cause.code.clone());
            self.restore_transfer_record(store, &mut record).await?;
            return Err(cause);
        }
        outcome
    }

    pub(super) async fn transfer_to_kimi(
        &self,
        name: &str,
        request: Request,
        service: AccountService,
        store: &Store,
        current: Current,
        source: PathBuf,
        canonical: CanonicalPermission,
        cached_only: bool,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        check_kimi_target(&service, &request.credential_id, cached_only).await?;
        let model = kimi_transfer_model(&service, &request.credential_id, request.model.as_deref()).await?;
        let handoff = request.when_idle && self.handoff_held(name);
        let held = handoff || self.limit_held(name);
        self.transfer_queue_empty(name, &current.spec.key, held).await?;

        let fresh = self.transfer_current(name).await.map_err(transfer_error)?;
        if !unchanged_source(&current, &fresh, &env) {
            return Err(error("session_transfer_source_changed"));
        }

        let surface = target_surface(current.spec.surface, AgentProvider::Kimi);
        let desired_mode = map_to_kimi_permission(canonical);
        let id = hangar_core::ids::uuid4(&crate::mods::state::random_hex(16));

        let mut next = current.spec.clone();
        next.provider = AgentProvider::Kimi;
        next.surface = surface;
        next.account = Account::Default;
        next.account_source = AccountSource::Explicit;
        next.model = Some(model);
        next.effort = None;
        next.service_tier = None;
        next.permission_mode = desired_mode;
        next.conversation = None;
        next.subagent_model = None;
        next.customizations = None;
        next.code_mode = false;

        let origin = origin_metadata(name, &current, &source, &env);
        let mut record = TransferRecord {
            id: id.clone(),
            name: name.into(),
            source_life: request.source_life.clone(),
            phase: TransferPhase::Preparing,
            source: None,
            origin_meta: origin,
            destination_meta: Some(json!({
                "name": name,
                "provider": "kimi",
                "cwd": next.cwd,
                "key": next.key,
                "config_dir": request.credential_id,
                "headless": false,
                "model": next.model,
                "permission_mode": desired_mode.map(PermissionMode::name),
                "lifecycle_id": format!("k:{}", next.key),
                "transfer_id": id,
            })),
            boundary: None,
            error_code: None,
            inline_pending: None,
        };

        let (root, original) = source_root_and_original(&current, &record.origin_meta);
        let lives = if root > 0 { processes(root)? } else { json!({}) };
        store.prepare_runtime(&id, original, lives)?;
        let mut private = store.runtime(&id)?;
        private["spec"] = serde_json::to_value(&current.spec)
            .map_err(|_| error("session_transfer_invalid_record"))?;
        private["settings"] = current.settings.clone().unwrap_or(Value::Null);
        private["source_provider"] = json!(current.spec.provider.name());
        private["source_path"] = json!(source);
        if source.as_os_str().is_empty() || !source.is_file() {
            private["source_empty"] = json!(true);
        }
        if root > 0 {
            private["root_pid"] = json!(root);
        }
        store.write_runtime(&id, &private)?;
        store.save(&record)?;

        let outcome = async {
            self.stop_claude(name, &current, Surface::Terminal)
                .await
                .map_err(|_| error("session_transfer_source_not_stopped"))?;
            private["source_stopped"] = json!(true);
            store.write_runtime(&id, &private)?;
            record.phase = TransferPhase::SourceStopped;
            store.save(&record)?;

            if held {
                let since = match &current.life {
                    Life::Terminal { target } => target.created - 900.0,
                    _ => 0.0,
                };
                self.restamp_asleep(&current.spec.key, since, true)
                    .await
                    .map_err(|_| error("session_transfer_queue_unavailable"))?;
            }

            let context = self
                .prepare_portable_context(store, &mut record, &source, &current)
                .await?;
            let omitted_images = context.as_ref().map_or(0, |c| c.omitted_images);
            if omitted_images > 0
                && let Some(meta) = record.destination_meta.as_mut()
            {
                meta["images_omitted"] = json!(true);
            }
            if let Some(context) = &context {
                let inline = hangar_conversation_transfer::render_inline_dossier(&id, context);
                record.inline_pending = Some(inline);
            }
            record.phase = TransferPhase::Imported;
            store.save(&record)?;

            let kimi_home = crate::session_open::agents::kimi_home(&env.home, &env.base);
            let now_ms = (crate::accounts::quotas::now() * 1000.0) as u64;
            crate::session_open::agents::kimi_pretrust(&kimi_home, &next.cwd, now_ms);
            record.phase = TransferPhase::Publishing;
            store.save(&record)?;
            crate::session_open::record::write(&env.home, &next)
                .map_err(|_| error("session_transfer_publish_failed"))?;

            let watcher = self
                .watcher_ref()
                .ok_or_else(|| error("session_transfer_native_unavailable"))?;
            let mut terminal = TerminalEnv::local(&env.home, &env.base);
            terminal.program = watcher.mux_program();
            let runtime_cfg = hangar_core::account_env::runtime_config(&env);
            let ctx = crate::session_open::agents::AgentContext {
                home: &env.home,
                server_env: &env.base,
                runtime_config: &runtime_cfg,
                read_only: None,
                windows: terminal.windows,
            };
            let pane = crate::session_open::agents::pane(
                &next,
                crate::session_open::agents::Conversation::New(""),
                &ctx,
            )
            .map_err(|_| error("session_transfer_destination_failed").with_status(502))?;
            crate::session_open::terminal::spawn(&watcher.spawn_mux(), &terminal, &pane)
                .await
                .map_err(|_| error("session_transfer_destination_failed").with_status(502))?;

            let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            loop {
                let adopted = self.adopt_other_entered(name).await;
                if matches!(adopted, Some(Ok(())))
                    && let Some(target) = self.writable(name).await
                    && target.key == next.key
                    && target.provider == "kimi"
                {
                    if let Some(info) = self.other_info(name).await {
                        if let Some(meta) = record.destination_meta.as_mut()
                            && let Some(life) = info.lifecycle_id.as_deref()
                        {
                            meta["lifecycle_id"] = json!(life);
                        }
                        if context.is_some()
                            && !info.session_key.is_empty()
                            && let Some(jsonl) = info.jsonl.as_deref()
                        {
                            crate::session_open::record::remember_privacy(&env.home, &next.key, Some(&info.session_key))
                                .map_err(|_| error("session_transfer_publish_failed"))?;
                            record.boundary = Some(ImportBoundary {
                                thread_id: info.session_key,
                                rollout_path: jsonl.to_string_lossy().into_owned(),
                                min_offset: 0,
                                imported_item_ids: Vec::new(),
                                prefix_digest: None,
                            });
                        }
                    }
                    break;
                }
                if self
                    .other_opening(name)
                    .await
                    .is_some_and(|opening| opening.spec.key == next.key && opening.spec.provider == next.provider)
                {
                    if let Some(info) = self.other_info(name).await
                        && let Some(meta) = record.destination_meta.as_mut()
                        && let Some(life) = info.lifecycle_id.as_deref()
                    {
                        meta["lifecycle_id"] = json!(life);
                    }
                    break;
                }
                if tokio::time::Instant::now() >= deadline {
                    return Err(error("session_transfer_destination_failed").with_status(502));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }

            if held && context.is_some() {
                // Sem a injeção o dossiê segue pendente e vai na próxima mensagem direta; a falha fica no log.
                if let Err(cause) = self.inject_inline_pending_into_queue(name, &next.key, &id).await {
                    tracing::warn!(session = %name, code = %cause.code, "dossiê não entrou na fila retida");
                }
            }
            self.cleanup_origin_sidecar(name, &current, AgentProvider::Kimi, surface)
                .await;
            if let Ok(Some(reloaded)) = store.load(&id) {
                record.inline_pending = reloaded.inline_pending;
            }
            record.phase = TransferPhase::Complete;
            store.save(&record)?;
            Ok(json!({
                "ok": true,
                "provider": "kimi",
                "conta": request.credential_id,
                "model": next.model,
                "effort": Value::Null,
                "transfer_id": id,
                "images_omitted": omitted_images > 0,
            }))
        }
        .await;

        if let Err(cause) = outcome {
            record.error_code = Some(cause.code.clone());
            self.restore_transfer_record(store, &mut record).await?;
            return Err(cause);
        }
        outcome
    }

    /// Entrar no OpenCode: conversa nova no serviço dele, com o contexto na primeira mensagem.
    pub(super) async fn transfer_to_opencode(
        &self,
        name: &str,
        request: Request,
        store: &Store,
        current: Current,
        source: PathBuf,
        canonical: CanonicalPermission,
    ) -> Result<Value, TransferError> {
        let env = self.codex_environment();
        // De OpenCode para OpenCode só mudaria o modelo, que troca na própria conversa.
        if request.credential_id != OPENCODE_CREDENTIAL || current.spec.provider == AgentProvider::OpenCode {
            return Err(error("session_transfer_unknown_account").with_status(400));
        }
        // Serviço e modelo conferidos com a origem ainda de pé.
        let client = self.opencode_client().await.map_err(|failure| {
            tracing::warn!(session = %name, code = %failure.code, "o OpenCode não atendeu; nada foi trocado");
            error("session_transfer_native_unavailable")
        })?;
        let known = match &request.model {
            Some(model) => crate::provider_models::opencode_list::offers(&client, &current.spec.cwd, model, request.effort.as_deref())
                .await
                .map_err(|failure| {
                    tracing::warn!(session = %name, cause = failure.cause(), "a lista de modelos do OpenCode não veio; nada foi trocado");
                    error("session_transfer_native_unavailable")
                })?,
            None => request.effort.is_none(),
        };
        if !known {
            return Err(error("session_transfer_invalid_model_choice"));
        }
        // Os modos do OpenCode têm os mesmos nomes e níveis dos do Antigravity.
        let mode = map_to_antigravity_permission(canonical);
        // Antes de conferir a origem: esta espera daria tempo de um turno começar depois da conferência.
        let meta = json!({"cwd": current.spec.cwd, "model": request.model, "effort": request.effort, "permission_mode": mode.name()});
        let conversation = crate::runtime::opencode_launch::create_conversation(&client, &meta).await.map_err(|failure| {
            tracing::warn!(session = %name, code = %failure.code, "o OpenCode não criou a conversa; nada foi trocado");
            error("session_transfer_native_unavailable")
        })?;
        let handoff = request.when_idle && self.handoff_held(name);
        let held = handoff || self.limit_held(name);
        self.transfer_queue_empty(name, &current.spec.key, held).await?;

        let fresh = self.transfer_current(name).await.map_err(transfer_error)?;
        if !unchanged_source(&current, &fresh, &env) {
            return Err(error("session_transfer_source_changed"));
        }

        let surface = target_surface(current.spec.surface, AgentProvider::OpenCode);
        let id = hangar_core::ids::uuid4(&crate::mods::state::random_hex(16));
        let mirror = crate::runtime::opencode_launch::mirror_path(&env.home, &conversation);

        let mut next = current.spec.clone();
        next.provider = AgentProvider::OpenCode;
        next.surface = surface;
        next.account = Account::Default;
        next.account_source = AccountSource::Explicit;
        next.model = request.model.clone();
        next.effort = request.effort.clone();
        next.service_tier = None;
        next.permission_mode = Some(mode);
        next.conversation = Some(conversation.clone());
        next.subagent_model = None;
        next.customizations = None;
        next.code_mode = false;

        let mut record = TransferRecord {
            id: id.clone(),
            name: name.into(),
            source_life: request.source_life.clone(),
            phase: TransferPhase::Preparing,
            source: None,
            origin_meta: origin_metadata(name, &current, &source, &env),
            destination_meta: Some(json!({
                "name": name,
                "provider": "opencode",
                "cwd": next.cwd,
                "key": next.key,
                "headless": surface == Surface::Headless,
                "model": next.model,
                "effort": next.effort,
                "permission_mode": mode.name(),
                "lifecycle_id": format!("k:{}", next.key),
                "transfer_id": id,
            })),
            boundary: None,
            error_code: None,
            inline_pending: None,
        };

        let (root, original) = source_root_and_original(&current, &record.origin_meta);
        let lives = if root > 0 { processes(root)? } else { json!({}) };
        store.prepare_runtime(&id, original, lives)?;
        let mut private = store.runtime(&id)?;
        private["spec"] = serde_json::to_value(&current.spec)
            .map_err(|_| error("session_transfer_invalid_record"))?;
        private["settings"] = current.settings.clone().unwrap_or(Value::Null);
        private["source_provider"] = json!(current.spec.provider.name());
        private["source_path"] = json!(source);
        if source.as_os_str().is_empty() || !source.is_file() {
            private["source_empty"] = json!(true);
        }
        if root > 0 {
            private["root_pid"] = json!(root);
        }
        store.write_runtime(&id, &private)?;
        store.save(&record)?;

        let outcome: Result<Value, TransferError> = async {
            self.stop_claude(name, &current, Surface::Terminal)
                .await
                .map_err(|_| error("session_transfer_source_not_stopped"))?;
            private["source_stopped"] = json!(true);
            store.write_runtime(&id, &private)?;
            record.phase = TransferPhase::SourceStopped;
            store.save(&record)?;

            if held {
                let since = match &current.life {
                    Life::Terminal { target } => target.created - 900.0,
                    _ => 0.0,
                };
                self.restamp_asleep(&current.spec.key, since, true)
                    .await
                    .map_err(|_| error("session_transfer_queue_unavailable"))?;
            }

            let context = self
                .prepare_portable_context(store, &mut record, &source, &current)
                .await?;
            let omitted_images = context.as_ref().map_or(0, |c| c.omitted_images);
            if omitted_images > 0
                && let Some(meta) = record.destination_meta.as_mut()
            {
                meta["images_omitted"] = json!(true);
            }
            if let Some(context) = &context {
                record.inline_pending = Some(hangar_conversation_transfer::render_inline_dossier(&id, context));
                record.boundary = Some(ImportBoundary {
                    thread_id: conversation.clone(),
                    rollout_path: mirror.to_string_lossy().into_owned(),
                    min_offset: 0,
                    imported_item_ids: Vec::new(),
                    prefix_digest: None,
                });
            }
            record.phase = TransferPhase::Imported;
            store.save(&record)?;
            record.phase = TransferPhase::Publishing;
            store.save(&record)?;
            crate::session_open::record::write(&env.home, &next)
                .map_err(|_| error("session_transfer_publish_failed"))?;

            self.enter_opencode(name, &crate::session_open::opencode::sidecar(&next), surface == Surface::Terminal)
                .await
                .map_err(destination_error)?;

            if held && context.is_some() {
                // Sem a injeção o dossiê segue pendente e vai na próxima mensagem direta; a falha fica no log.
                if let Err(cause) = self.inject_inline_pending_into_queue(name, &next.key, &id).await {
                    tracing::warn!(session = %name, code = %cause.code, "dossiê não entrou na fila retida");
                }
            }
            self.cleanup_origin_sidecar(name, &current, AgentProvider::OpenCode, surface).await;
            // Relê para preservar a limpeza de `inline_pending` feita pela injeção na fila, se ocorreu.
            if let Ok(Some(reloaded)) = store.load(&id) {
                record.inline_pending = reloaded.inline_pending;
            }
            record.phase = TransferPhase::Complete;
            store.save(&record)?;
            Ok(json!({
                "ok": true,
                "provider": "opencode",
                "conta": request.credential_id,
                "model": next.model,
                "effort": next.effort,
                "transfer_id": id,
                "images_omitted": omitted_images > 0,
            }))
        }
        .await;

        if let Err(cause) = outcome {
            record.error_code = Some(cause.code.clone());
            self.restore_transfer_record(store, &mut record).await?;
            return Err(cause);
        }
        outcome
    }

    pub(super) async fn cleanup_origin_sidecar(
        &self,
        name: &str,
        current: &Current,
        dest_provider: AgentProvider,
        dest_surface: Surface,
    ) {
        match current.spec.provider {
            AgentProvider::Claude => {
                let _ = self.remove_claude_sidecar(name).await;
            }
            AgentProvider::Antigravity => {
                if should_cleanup_origin_antigravity_headless(
                    current.spec.provider,
                    current.spec.surface,
                    dest_provider,
                    dest_surface,
                ) {
                    self.finish_leave_headless(name, &current.spec.key).await;
                }
            }
            AgentProvider::Codex | AgentProvider::Kimi | AgentProvider::Pi | AgentProvider::Omp | AgentProvider::OpenCode => {}
        }
    }

    pub(super) async fn cleanup_failed_destination(
        &self,
        record: &TransferRecord,
        spec: &SessionSpec,
    ) -> Result<(), TransferError> {
        let Some(dest_provider) = record
            .destination_meta
            .as_ref()
            .and_then(|meta| meta["provider"].as_str())
        else {
            return Ok(());
        };
        // O destino herda a chave da origem e só nasce depois da parada dela: antes disso, limpar mataria a origem viva.
        let private = super::store(&self.codex_environment().home).runtime(&record.id)?;
        if private["source_stopped"] != true {
            return Ok(());
        }
        match dest_provider {
            "claude" => {
                self.drop_failed_headless(&record.name, &spec.key)
                    .await
                    .map_err(transfer_error)?;
                self.drop_failed_terminal(&record.name, &spec.key)
                    .await
                    .map_err(transfer_error)?;
                self.remove_claude_sidecar(&record.name)
                    .await
                    .map_err(transfer_error)?;
                let destination = record
                    .destination_meta
                    .as_ref()
                    .and_then(|meta| meta["jsonl"].as_str());
                let prefix = record
                    .boundary
                    .as_ref()
                    .and_then(|boundary| boundary.prefix_digest.as_deref());
                if let (Some(path), Some(prefix)) = (destination, prefix)
                    && std::fs::read(path).is_ok_and(|raw| digest(&raw) == prefix)
                {
                    std::fs::remove_file(path)
                        .map_err(|_| error("session_transfer_restore_failed"))?;
                }
            }
            "antigravity" => {
                if let Some((key, generation, _)) = self.antigravity_headless(&record.name).await
                    && key == spec.key
                {
                    self.stop_antigravity_transfer(&record.name, &key, generation)
                        .await
                        .map_err(transfer_error)?;
                }
                self.finish_leave_headless(&record.name, &spec.key).await;
                // Saída não comprovada mantém a recuperação pendente: reabrir a origem deixaria dois agentes na conversa.
                self.drop_failed_terminal(&record.name, &spec.key)
                    .await
                    .map_err(transfer_error)?;
                self.clear_other_state(&record.name, &spec.key).await;
            }
            "kimi" => {
                self.drop_failed_terminal(&record.name, &spec.key)
                    .await
                    .map_err(transfer_error)?;
                self.clear_other_state(&record.name, &spec.key).await;
            }
            "opencode" => {
                // O turno roda no serviço, não no pane: sem pará-lo, ele seguiria na pasta em que a origem reabre.
                let meta = self.opencode_meta(&record.name).await.map_err(transfer_error)?
                    .filter(|meta| meta["key"].as_str() == Some(spec.key.as_str()));
                if let Some(conversation) = meta.as_ref().and_then(|meta| meta["conversation_id"].as_str()) {
                    crate::runtime::opencode_link::interrupt_all(&self.opencode_hub(), conversation).await.map_err(transfer_error)?;
                }
                self.leave_opencode(&record.name, &spec.key).await.map_err(transfer_error)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// A conversa continua no OpenCode: voltar é regravar o arquivo da sessão e religar o ator.
    pub(super) async fn restore_opencode_transfer(
        &self,
        record: &TransferRecord,
        private: &Value,
        spec: &SessionSpec,
    ) -> Result<(), TransferError> {
        let failed = |_: crate::runtime::protocol::RuntimeError| error("session_transfer_restore_failed");
        // A parada recusada deixou a sessão como estava.
        if private["source_stopped"] != true
            && self.opencode_session(&record.name).await.is_some_and(|(key, ..)| key == spec.key)
        {
            return Ok(());
        }
        self.cleanup_failed_destination(record, spec).await?;
        crate::session_open::record::write(&self.codex_environment().home, spec)
            .map_err(|_| error("session_transfer_restore_failed"))?;
        // O terminal é só mais um cliente: sem ele, ou com o serviço fora do ar, a conversa volta no chat.
        let terminal = spec.surface == Surface::Terminal && match self.opencode_pane_open(&record.name).await {
            Ok(open) => !open,
            Err(cause) => {
                tracing::warn!(session = %record.name, code = %cause.code, "a sessão do OpenCode volta sem o terminal");
                false
            }
        };
        if let Err(cause) = self.enter_opencode(&record.name, &private["original"], terminal).await {
            if self.opencode_session(&record.name).await.is_none() {
                return Err(failed(cause));
            }
            tracing::warn!(session = %record.name, code = %cause.code, "a sessão do OpenCode voltou sem o terminal ou à espera do serviço");
        }
        Ok(())
    }

    pub(super) async fn restore_codex_transfer(
        &self,
        record: &TransferRecord,
        private: &Value,
        spec: &SessionSpec,
    ) -> Result<(), TransferError> {
        let env = self.codex_environment();
        if private["source_stopped"] != true {
            if let Some(root) = private["root_pid"].as_i64()
                && recorded_alive(&private["processes"], root)?
            {
                return Ok(());
            }
            if self.codex_headless(&record.name).await.is_some()
                || self
                    .codex_terminals()
                    .await
                    .iter()
                    .any(|t| t.name == record.name && t.key == spec.key)
            {
                return Ok(());
            }
        }
        stop_recorded(&private["processes"]).await?;
        self.cleanup_failed_destination(record, spec).await?;
        crate::session_open::record::write(&env.home, spec)
            .map_err(|_| error("session_transfer_restore_failed"))?;

        let mut meta = private["original"]
            .as_object()
            .cloned()
            .ok_or_else(|| error("session_transfer_invalid_record"))?;
        meta.remove("cano");
        meta.remove("app_pid");
        meta.remove("tui_pid");
        meta.remove("launcher_pid");
        meta.remove("endpoint");
        let missing_rollout = record.source.is_none()
            && private["source_empty"] == true
            && !meta
                .get("rollout_path")
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty())
                .is_some_and(|path| Path::new(path).is_file());
        if missing_rollout {
            // Thread Codex nova sem rollout em disco não pode ser retomada: reabre conversa limpa.
            meta.remove("thread_id");
            meta.remove("rollout_path");
            meta.remove("transfer_id");
        }
        meta.insert("headless".into(), json!(spec.surface == Surface::Headless));
        meta.insert("key".into(), json!(spec.key));
        let collaboration = if spec.permission_mode == Some(PermissionMode::Plan) {
            "plan"
        } else {
            "default"
        };
        meta.insert("collaboration_mode".into(), json!(collaboration));
        let watcher = self
            .watcher_ref()
            .ok_or_else(|| error("session_transfer_restore_failed"))?;
        let adopted = {
            let _round = watcher.misses.lock().await;
            watcher
                .adopt_transfer(self, &record.name, &meta)
                .await
                .map_err(|_| error("session_transfer_restore_failed"))?
        };
        if missing_rollout && spec.conversation.as_deref() != Some(adopted.thread_id.as_str()) {
            let mut updated = spec.clone();
            updated.conversation = Some(adopted.thread_id);
            crate::session_open::record::write(&env.home, &updated)
                .map_err(|_| error("session_transfer_restore_failed"))?;
        }
        Ok(())
    }

    pub(super) async fn restore_kimi_transfer(
        &self,
        record: &TransferRecord,
        private: &Value,
        spec: &SessionSpec,
    ) -> Result<(), TransferError> {
        let env = self.codex_environment();
        if private["source_stopped"] != true {
            if let Some(root) = private["root_pid"].as_i64()
                && recorded_alive(&private["processes"], root)?
            {
                return Ok(());
            }
            if self.other_info(&record.name).await.is_some() {
                return Ok(());
            }
        }
        stop_recorded(&private["processes"]).await?;
        self.cleanup_failed_destination(record, spec).await?;
        crate::session_open::record::write(&env.home, spec)
            .map_err(|_| error("session_transfer_restore_failed"))?;

        let watcher = self
            .watcher_ref()
            .ok_or_else(|| error("session_transfer_restore_failed"))?;
        let mut terminal = TerminalEnv::local(&env.home, &env.base);
        terminal.program = watcher.mux_program();
        let runtime_cfg = hangar_core::account_env::runtime_config(&env);
        let ctx = crate::session_open::agents::AgentContext {
            home: &env.home,
            server_env: &env.base,
            runtime_config: &runtime_cfg,
            read_only: None,
            windows: terminal.windows,
        };
        let sid = record.origin_meta["session_id"].as_str().unwrap_or("");
        let conversation = if sid.starts_with("session_") {
            crate::session_open::agents::Conversation::Resume(sid)
        } else {
            crate::session_open::agents::Conversation::New("")
        };
        let pane = crate::session_open::agents::pane(spec, conversation, &ctx)
            .map_err(|_| error("session_transfer_restore_failed"))?;
        crate::session_open::terminal::spawn(&watcher.spawn_mux(), &terminal, &pane)
            .await
            .map_err(|_| error("session_transfer_restore_failed"))?;
        let deadline = tokio::time::Instant::now() + STARTUP_WAIT;
        loop {
            let adopted = self.adopt_other_entered(&record.name).await;
            if matches!(adopted, Some(Ok(())))
                && let Some(target) = self.writable(&record.name).await
                && target.key == spec.key
                && target.provider == "kimi"
            {
                break;
            }
            if self
                .other_opening(&record.name)
                .await
                .is_some_and(|opening| opening.spec.key == spec.key && opening.spec.provider == spec.provider)
            {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(error("session_transfer_restore_failed"));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Ok(())
    }
}

impl RuntimeRegistry {
    /// Primeiro turno da sessão que chegou de outra máquina: o envelope (nota, ou nota com resumo) fica pendente
    /// num registro marcado como mudança de máquina e entra na primeira linha da fila; sem linha esperando, vai
    /// com a próxima mensagem. O registro não tem origem nem vida de destino: não é troca de agente.
    pub async fn deliver_machine_move_envelope(
        &self,
        name: &str,
        provider: AgentProvider,
        key: &str,
        envelope: String,
    ) -> Result<String, TransferError> {
        let id = hangar_core::ids::uuid4(&crate::mods::state::random_hex(16));
        let meta = json!({"name": name, "provider": provider.name(), "key": key});
        super::store(&self.codex_environment().home).save(&TransferRecord {
            id: id.clone(),
            name: name.into(),
            source_life: format!("{}{id}", hangar_conversation_transfer::MACHINE_MOVE_LIFE),
            phase: TransferPhase::Complete,
            source: None,
            origin_meta: meta.clone(),
            destination_meta: Some(meta),
            boundary: None,
            error_code: None,
            inline_pending: Some(envelope),
        })?;
        // Sem a injeção o envelope segue pendente e vai na próxima mensagem direta; a falha fica no log.
        if let Err(cause) = self.inject_inline_pending_into_queue(name, key, &id).await {
            tracing::warn!(session = %name, code = %cause.code, "envelope da mudança de máquina não entrou na fila");
        }
        Ok(id)
    }
}

async fn check_antigravity_target(
    service: &AccountService,
    id: &str,
    cached_only: bool,
) -> Result<hangar_antigravity::Account, TransferError> {
    let accounts = hangar_antigravity::paths::known_accounts(&service.env.home);
    let account = accounts
        .into_iter()
        .find(|account| {
            let dir = crate::accounts::catalog::resolved(&account.gemini_dir(&service.env.home));
            format!("antigravity:{}", dir.display()) == id
        })
        .ok_or_else(|| error("session_transfer_unknown_account").with_status(400))?;
    // A transferência ainda só leva a conta padrão do Antigravity.
    if !account.is_default() {
        return Err(error("erro_conta_antigravity_adicional").with_status(409));
    }
    let program = crate::runtime::process::resolve_program("agy", &service.env.base)
        .ok_or_else(|| error("session_transfer_native_unavailable"))?;
    let signed = match crate::accounts::antigravity::cached_signed(&account, &service.env.home) {
        Some(value) => Some(value),
        None => {
            let env = hangar_antigravity::env::process_env(&account, service.env.base.keys().cloned());
            let home = service.env.home.clone();
            tokio::task::spawn_blocking(move || {
                hangar_antigravity::probe::signed_in(&program, &home, &env, Duration::from_secs(10))
            })
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
        }
    };
    if signed == Some(false) {
        return Err(error("session_transfer_login_required"));
    }
    let quotas = service
        .quotas(None, false, cached_only)
        .await
        .map_err(|_| error("session_transfer_account_unavailable"))?;
    if quotas
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["id"] == id && row["estado"] == "lida")
        .any(|row| {
            row["janelas"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|w| w["por_modelo"] != true && w["pct"].as_f64().is_some_and(|p| p >= 99.0))
        })
    {
        return Err(error("session_transfer_account_full"));
    }
    Ok(account)
}

pub(super) fn kimi_credential_configured(
    env: &crate::accounts::environment::AccountEnvironment,
    id: &str,
) -> bool {
    if id.strip_prefix("kimi:").is_none_or(|rest| rest.trim().is_empty()) {
        return false;
    }
    let cfg = crate::accounts::quotas::other::load(env);
    cfg.sources
        .iter()
        .any(|source| source.id == id && source.provider == "kimi")
}

pub(super) fn default_kimi_credential(
    env: &crate::accounts::environment::AccountEnvironment,
) -> String {
    let cfg = crate::accounts::quotas::other::load(env);
    if let Some(text) = cfg.kimi_text.as_deref()
        && let Ok(table) = text.parse::<toml::Table>()
        && let Some(model) = table.get("default_model").and_then(toml::Value::as_str)
        && let Some(provider) = table
            .get("models")
            .and_then(toml::Value::as_table)
            .and_then(|models| models.get(model))
            .and_then(toml::Value::as_table)
            .and_then(|entry| entry.get("provider"))
            .and_then(toml::Value::as_str)
            .filter(|provider| !provider.is_empty())
    {
        let candidate = format!("kimi:{provider}");
        if cfg
            .sources
            .iter()
            .any(|source| source.id == candidate && source.provider == "kimi")
        {
            return candidate;
        }
    }
    if let Some(source) = cfg
        .sources
        .iter()
        .find(|source| source.provider == "kimi" && source.id.starts_with("kimi:"))
    {
        return source.id.clone();
    }
    "kimi:managed:kimi-code".into()
}

pub(super) fn should_cleanup_origin_antigravity_headless(
    origin_provider: AgentProvider,
    origin_surface: Surface,
    dest_provider: AgentProvider,
    dest_surface: Surface,
) -> bool {
    origin_provider == AgentProvider::Antigravity
        && origin_surface == Surface::Headless
        && !(dest_provider == AgentProvider::Antigravity && dest_surface == Surface::Headless)
}

/// O seletor manda aliases de qualquer provedor com a credencial fixa: o modelo pedido vale como veio. Sem ele,
/// o `default_model` do Kimi pode ser de outro provedor, e a sessão abriria fora da conta escolhida.
async fn kimi_transfer_model(
    service: &AccountService,
    credential_id: &str,
    requested: Option<&str>,
) -> Result<String, TransferError> {
    if let Some(model) = requested {
        return Ok(model.to_owned());
    }
    let (env, credential) = (service.env.clone(), credential_id.to_owned());
    tokio::task::spawn_blocking(move || {
        crate::accounts::quotas::other::kimi_alias_for(&env, &credential, None)
    })
    .await
    .map_err(|_| error("session_transfer_account_unavailable"))?
    .ok_or_else(|| error("session_transfer_unknown_account").with_status(400))
}

async fn check_kimi_target(service: &AccountService, id: &str, cached_only: bool) -> Result<(), TransferError> {
    if id.strip_prefix("kimi:").is_none_or(|rest| rest.trim().is_empty()) {
        return Err(error("session_transfer_unknown_account").with_status(400));
    }
    let env = service.env.clone();
    let target_id = id.to_owned();
    let configured = tokio::task::spawn_blocking(move || kimi_credential_configured(&env, &target_id))
        .await
        .map_err(|_| error("session_transfer_account_unavailable"))?;
    if !configured {
        return Err(error("session_transfer_unknown_account").with_status(400));
    }
    if crate::runtime::process::resolve_program("kimi", &service.env.base).is_none() {
        return Err(error("session_transfer_native_unavailable"));
    }
    let quotas = service
        .quotas(None, false, cached_only)
        .await
        .map_err(|_| error("session_transfer_account_unavailable"))?;
    if quotas
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["id"] == id && row["estado"] == "lida")
        .any(|row| {
            row["janelas"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|w| w["por_modelo"] != true && w["pct"].as_f64().is_some_and(|p| p >= 99.0))
        })
    {
        return Err(error("session_transfer_account_full"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service_at(home: &Path) -> AccountService {
        let home = home.to_string_lossy().into_owned();
        AccountService::new(crate::accounts::environment::AccountEnvironment::from_pairs([
            ("HOME", home.as_str()),
            ("USERPROFILE", home.as_str()),
        ]))
    }

    #[tokio::test]
    async fn an_additional_antigravity_account_is_refused_before_the_source_stops() {
        let dir = tempfile::tempdir().unwrap();
        let extra = dir.path().join(".antigravity-trabalho");
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join(hangar_antigravity::paths::MARKER), "{}").unwrap();
        let id = format!("antigravity:{}", crate::accounts::catalog::resolved(&extra).display());
        let refused = check_antigravity_target(&service_at(dir.path()), &id, true).await.unwrap_err();
        assert_eq!((refused.status, refused.code.as_str()), (409, "erro_conta_antigravity_adicional"));
    }

    #[tokio::test]
    async fn a_kimi_transfer_without_a_model_opens_on_an_alias_of_the_chosen_provider() {
        let dir = tempfile::tempdir().unwrap();
        let kimi_dir = dir.path().join(".kimi-code");
        std::fs::create_dir_all(&kimi_dir).unwrap();
        std::fs::write(
            kimi_dir.join("config.toml"),
            concat!(
                "default_model = \"kimi-code/default\"\n",
                "[models.\"kimi-code/default\"]\n",
                "provider = \"managed:kimi-code\"\n",
                "[models.\"custom/alt\"]\n",
                "provider = \"custom:openrouter\"\n",
            ),
        )
        .unwrap();
        let service = service_at(dir.path());
        assert_eq!(
            kimi_transfer_model(&service, "kimi:custom:openrouter", None).await.unwrap(),
            "custom/alt",
            "o default_model é de outro provedor"
        );
        assert_eq!(
            kimi_transfer_model(&service, "kimi:managed:kimi-code", Some("custom/alt")).await.unwrap(),
            "custom/alt",
            "o modelo escolhido no seletor vale como veio"
        );
        let refused = kimi_transfer_model(&service, "kimi:managed:outro", None).await.unwrap_err();
        assert_eq!((refused.status, refused.code.as_str()), (400, "session_transfer_unknown_account"));
    }

    #[tokio::test]
    async fn a_machine_move_envelope_waits_in_a_marked_record_for_the_first_turn() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let runtime = super::super::tests::fixture_runtime(home);
        let note = "<hangar-handoff-context kind=\"machine_move\" move_id=\"m\">\nnota\n</hangar-handoff-context>";
        let id = runtime
            .deliver_machine_move_envelope("session", AgentProvider::Pi, "key-pi", note.into())
            .await
            .expect("sem fila esperando o envelope fica pendente");
        let record = super::super::store(home).load(&id).unwrap().expect("registro gravado");
        assert!(record.is_machine_move());
        assert_eq!(record.phase, TransferPhase::Complete);
        assert_eq!(record.inline_pending.as_deref(), Some(note));
        let meta = record.destination_meta.unwrap();
        assert_eq!((meta["provider"].as_str(), meta["key"].as_str()), (Some("pi"), Some("key-pi")));
        assert!(meta["lifecycle_id"].is_null(), "sem vida de destino a lista não o toma por troca de agente");
    }

    /// Sem a vigia do terminal a limpeza não comprova a saída: quando roda, falha; quando é pulada, passa.
    #[tokio::test]
    async fn a_destination_is_only_cleaned_after_the_source_stopped_and_an_unproved_exit_fails() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let runtime = super::super::tests::fixture_runtime(home);
        let key = "11111111111111111111111111111111";
        let origin = json!({"name":"session","provider":"claude","key":key,"cwd":home,"config_dir":home.join(".claude"),
            "session_id":"12345678-1234-4234-8234-123456789abc","jsonl":home.join("original.jsonl"),"headless":false,
            "permission_mode":"default"});
        let spec = crate::session_open::record::claude_from_meta(&origin, "session", 1.0).unwrap();
        let record = |provider: &str| TransferRecord {
            id: "61234567-89ab-4cde-8fab-0123456789ab".into(),
            name: "session".into(),
            source_life: format!("k:{key}"),
            phase: TransferPhase::Restoring,
            source: None,
            origin_meta: origin.clone(),
            destination_meta: Some(json!({"provider":provider,"key":key})),
            boundary: None,
            error_code: None,
            inline_pending: None,
        };
        let store = super::super::store(home);
        store.prepare_runtime(&record("claude").id, origin.clone(), json!({})).unwrap();
        for provider in ["claude", "kimi"] {
            assert!(
                runtime.cleanup_failed_destination(&record(provider), &spec).await.is_ok(),
                "{provider}: a origem com a mesma chave segue viva"
            );
        }
        let mut private = store.runtime(&record("claude").id).unwrap();
        private["source_stopped"] = json!(true);
        store.write_runtime(&record("claude").id, &private).unwrap();
        for provider in ["claude", "kimi"] {
            assert!(
                runtime.cleanup_failed_destination(&record(provider), &spec).await.is_err(),
                "{provider}: saída não comprovada mantém a recuperação pendente"
            );
        }
    }
}
