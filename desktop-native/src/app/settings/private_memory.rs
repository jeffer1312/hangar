//! A aba Beta e a página Memória leem o estado confirmado da máquina ativa.
pub(in crate::app::settings) mod notes;
mod scope;

use serde::Deserialize;

use self::notes::Notebook;
use self::scope::{Scope, private_scope};
use super::super::vault::muted;
use super::*;

#[derive(Clone, Deserialize)]
struct SummaryFallbackConfig {
    provider: String,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
struct Config {
    enabled: bool,
    summary: Value,
    #[serde(default)]
    summary_model: Option<String>,
    #[serde(default)]
    effective_summary_model: Option<String>,
    #[serde(default)]
    summary_fallback: Option<SummaryFallbackConfig>,
    #[serde(default)]
    effective_summary_fallback_model: Option<String>,
    #[serde(default)]
    summary_models: Value,
    #[serde(default)]
    dream_api_available: bool,
    #[serde(default)]
    openrouter_available: bool,
    #[serde(default)]
    claude_harness_available: Option<bool>,
    #[serde(default)]
    codex_harness_available: Option<bool>,
    #[serde(default)]
    api_available: bool,
    api_id: Option<String>,
    api_label: Option<String>,
    #[serde(default)]
    storage_dir: Option<String>,
    #[serde(default)]
    effective_storage_dir: Option<String>,
    #[serde(default)]
    semantic: bool,
    #[serde(default)]
    semantic_available: bool,
    #[serde(default)]
    first_prompt: bool,
}

struct NewsTarget {
    owner: WeakEntity<Hangar>,
    note: crate::tour::Note,
    scroll: ScrollHandle,
}

#[derive(Clone, Deserialize)]
struct ClaudeGlobalSource {
    source_id: String,
}

#[derive(Clone, Deserialize)]
struct ClaudeGlobalGroup {
    project_id: String,
    project_label: String,
    total_notes: usize,
    existing_notes: usize,
    sources: Vec<ClaudeGlobalSource>,
}

#[derive(Deserialize)]
struct ClaudeGlobalSourcesReply {
    groups: Vec<ClaudeGlobalGroup>,
}

#[derive(Deserialize)]
struct ClaudeGlobalProjectResult {
    project_label: String,
    imported: usize,
    #[serde(default)]
    failed_sources: Vec<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct ClaudeGlobalImportReply {
    imported_notes: usize,
    projects: Vec<ClaudeGlobalProjectResult>,
    #[serde(default)]
    missing_sources: Vec<String>,
}

pub(super) struct Panel {
    owner: WeakEntity<Hangar>,
    api: Api,
    runtime: Arc<Runtime>,
    beta: bool,
    label: String,
    scope: Option<Scope>,
    config: Option<Config>,
    error: Option<String>,
    storage_error: Option<String>,
    saving: bool,
    accounts: Vec<(String, Value)>,
    accounts_loading: bool,
    catalog_error: bool,
    storage_input: Entity<InputState>,
    claude_groups: Option<Vec<ClaudeGlobalGroup>>,
    claude_selected: HashSet<String>,
    claude_busy: bool,
    claude_status: Option<String>,
    // Muda com o acervo: a consulta feita no anterior não seleciona fontes para o novo.
    claude_epoch: u64,
    notes: Option<Entity<Notebook>>,
    news: Option<NewsTarget>,
}

impl Hangar {
    /// O painel da memória da máquina ativa; sem ele (sem conexão, convite, outra credencial), o que aparece no lugar.
    pub(super) fn private_memory_panel(
        &mut self,
        beta: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Entity<Panel>, AnyElement> {
        let news = self.settings_ui.memory_news.take();
        let Some(api) = self.api.clone() else {
            return Err(muted(tr("settings_offline")).into_any_element());
        };
        if self.servers.iter().any(|entry| {
            self.is_active_key(&servers::norm(&entry.address)) && (entry.invite || entry.ephemeral)
        }) {
            return Err(div().into_any_element());
        }
        let selected = self
            .selected
            .as_ref()
            .filter(|_| self.session_server() == self.server);
        let scope = selected
            .and_then(|s| {
                self.sessions
                    .iter()
                    .find(|row| row.name == s.name && row.lifecycle_id == s.lifecycle_id)
            })
            .and_then(|s| {
                private_scope(
                    &s.name,
                    s.lifecycle_id.as_deref(),
                    s.shared,
                    s.transfer_id.is_some() && s.transfer_phase.as_deref() != Some("complete"),
                )
            });
        // Troca de sessão, vida ou conexão descarta também os campos de edição.
        let key = SharedString::from(format!(
            "private-memory-{}-{beta}-{:?}",
            self.connection, scope
        ));
        let label = self.server_label(cx);
        let owner = cx.entity().downgrade();
        let panel = window.use_keyed_state(key, cx, |window, cx| {
            let mut panel = Panel {
                news: news.map(|note| NewsTarget {
                    owner: owner.clone(),
                    note,
                    scroll: self.settings_ui.scroll.clone(),
                }),
                owner,
                api: api.clone(),
                runtime: self.runtime.clone(),
                beta,
                label,
                scope,
                config: None,
                error: None,
                storage_error: None,
                saving: false,
                accounts: Vec::new(),
                accounts_loading: false,
                catalog_error: false,
                storage_input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(t("memory_beta_storage_dir_placeholder"))
                }),
                claude_groups: None,
                claude_selected: HashSet::new(),
                claude_busy: false,
                claude_status: None,
                claude_epoch: 0,
                notes: None,
            };
            panel.configure(None, window, cx);
            panel
        });
        if !panel.read(cx).api.same_credential(&api) {
            return Err(muted(t("memory_beta_failed")).into_any_element());
        }
        Ok(panel)
    }
}

impl Panel {
    /// Ligada em todas as máquinas, pelo que o servidor confirmou; `None` antes da leitura ou com ela falhando.
    pub(super) fn enabled(&self) -> Option<bool> { self.config.as_ref().map(|c| c.enabled) }

    /// Uma leitura ou gravação no ar: o interruptor espera a resposta.
    pub(super) fn busy(&self) -> bool { self.saving }

    /// O erro da última leitura ou gravação, como o painel mostra.
    pub(super) fn failure(&self) -> Option<&str> { self.error.as_deref() }

    /// Liga ou desliga em todas as máquinas, pelo mesmo `configure` do painel.
    pub(super) fn set_enabled(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.configure(Some(json!({"enabled": on})), window, cx);
    }

    fn open_notes(
        &mut self,
        news: Option<NewsTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        self.notes = Some(cx.new(|cx| {
            Notebook::new(
                self.api.clone(),
                self.runtime.clone(),
                scope,
                news,
                window,
                cx,
            )
        }));
        cx.notify();
    }

    fn configure(&mut self, body: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        self.storage_error = None;
        let api = self.api.clone();
        let load_accounts = !self.beta && body.is_none();
        let storage_update = body
            .as_ref()
            .and_then(|v| v.get("storage_dir"))
            .is_some();
        // Trocar modelo ou plano B não apaga a pasta digitada e ainda não salva.
        let refresh_storage = body.is_none() || storage_update;
        let news = self.news.take();
        run(
            &self.runtime,
            async move {
                let path = &["memory", "config"];
                let raw = match body {
                    Some(body) => {
                        api.server_send(reqwest::Method::PUT, path, Some(body), 15)
                            .await?
                    }
                    None => api.server_read(path, &[], 15).await?,
                };
                serde_json::from_value::<Config>(raw)
                    .map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.saving = false;
                match result {
                    Ok(config) => {
                        let moved = this.config.as_ref().is_some_and(|old| {
                            old.effective_storage_dir != config.effective_storage_dir
                        });
                        // O rascunho aberto na pasta anterior não pode gravar na nova.
                        if !config.enabled || moved {
                            this.notes = None;
                            this.claude_groups = None;
                            this.claude_selected.clear();
                            this.claude_epoch = this.claude_epoch.wrapping_add(1);
                        } else if news.is_some() && !this.beta {
                            this.open_notes(news, window, cx);
                        }
                        if !this.beta
                            && (moved
                                || this
                                    .config
                                    .as_ref()
                                    .is_some_and(|old| old.enabled != config.enabled))
                        {
                            // O Sonho troca de acervo assim que o servidor confirma a mudança.
                            let _ = this.owner.update(cx, |app, cx| {
                                app.settings_ui.memory_epoch =
                                    app.settings_ui.memory_epoch.wrapping_add(1);
                                cx.notify();
                            });
                        }
                        if refresh_storage {
                            let next_storage = config.storage_dir.clone().unwrap_or_default();
                            this.storage_input
                                .update(cx, |input, cx| input.set_value(next_storage, window, cx));
                        }
                        this.config = Some(config);
                        if load_accounts {
                            this.load_accounts(window, cx);
                        }
                    }
                    Err(failure)
                        if storage_update && this.config.is_some() && failure.status == Some(400) =>
                    {
                        this.storage_error = Some(t("memory_beta_storage_dir_invalid"));
                    }
                    Err(failure) => {
                        this.config = None;
                        this.notes = None;
                        this.error = Some(t(if matches!(failure.status, Some(404 | 405)) {
                            "memory_beta_old"
                        } else {
                            "memory_beta_failed"
                        }));
                    }
                }
            },
        );
        cx.notify();
    }

    fn load_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts_loading {
            return;
        }
        self.accounts_loading = true;
        self.catalog_error = false;
        let api = self.api.clone();
        run(
            &self.runtime,
            async move {
                Ok(futures::join!(
                    api.server_read(&["claude-configs"], &[], 10),
                    api.server_read(&["codex-contas"], &[], 10)
                ))
            },
            window,
            cx,
            |this, result, _, _| {
                this.accounts_loading = false;
                this.accounts.clear();
                let Ok((claude, codex)) = result else {
                    this.catalog_error = true;
                    return;
                };
                this.catalog_error = claude.is_err() || codex.is_err();
                for (provider, name, rows) in
                    [("claude", "Claude", claude), ("codex", "Codex", codex)]
                {
                    let Ok(Value::Array(rows)) = rows else {
                        continue;
                    };
                    for row in rows {
                        let id = if provider == "claude" {
                            row["path"]
                                .as_str()
                                .and_then(|p| p.rsplit(['/', '\\']).next())
                                .and_then(|p| p.strip_prefix(".claude-"))
                        } else {
                            row["id"].as_str()
                        };
                        let Some(id) = id.filter(|s| !s.is_empty()) else {
                            continue;
                        };
                        let label = row["label"].as_str().unwrap_or(id);
                        this.accounts.push((
                            format!("{name} · {label}"),
                            json!({"account":{"provider":provider,"account":id}}),
                        ));
                    }
                }
            },
        );
    }

    fn summaries(&self, config: &Config, cx: &mut Context<Self>) -> AnyElement {
        if self.accounts_loading {
            return Button::new("private-memory-summary")
                .small()
                .outline()
                .disabled(true)
                .label(tr("loading"))
                .into_any_element();
        }
        let mut options = Vec::new();
        if config.dream_api_available {
            options.push((t("memory_beta_dream_api"), json!("dream_api")));
        }
        if config.openrouter_available {
            options.push((t("memory_beta_openrouter"), json!("openrouter")));
        }
        let api_id = config.api_id.clone();
        if config.api_available
            && api_id.as_ref().is_some_and(|id| !id.is_empty())
            && let Some(label) = config
                .api_label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
        {
            options.push((format!("{} · {label}", t("memory_beta_api")), json!("api")));
        }
        if config.claude_harness_available != Some(false) {
            options.push((
                t("memory_beta_harness_claude"),
                json!({"harness": {"provider": "claude"}}),
            ));
        }
        if config.codex_harness_available != Some(false) {
            options.push((
                t("memory_beta_harness_codex"),
                json!({"harness": {"provider": "codex"}}),
            ));
        }
        options.push((t("memory_beta_session"), json!("session")));
        // Mantém conta fixa só se já estiver selecionada em configuração antiga.
        if config.summary.get("account").is_some() {
            options.extend(
                self.accounts
                    .iter()
                    .filter(|(_, mode)| mode == &config.summary)
                    .cloned(),
            );
        }
        options.push((t("memory_beta_manual"), json!("manual")));
        let current = config.summary.clone();
        let label = options
            .iter()
            .find(|(_, mode)| mode == &current)
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| tr("claude_provider_unavailable"));
        let weak = cx.entity().downgrade();
        let enabled = config.enabled;
        Button::new("private-memory-summary")
            .small()
            .outline()
            .disabled(self.saving)
            .max_w(px(340.))
            .accessibility_label(label.clone())
            .child(div().min_w_0().truncate().child(label))
            .icon(IconName::ChevronDown)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu);
                for (label, mode) in options.clone() {
                    let weak = weak.clone();
                    let mut change = json!({"enabled":enabled,"summary":mode});
                    if mode == "api" {
                        change["api_id"] = json!(api_id);
                    }
                    menu = menu.item(PopupMenuItem::new(label).checked(mode == current).on_click(
                        move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.configure(Some(change.clone()), window, cx)
                            });
                        },
                    ));
                }
                menu
            })
            .into_any_element()
    }

    fn summary_models(&self, config: &Config, cx: &mut Context<Self>) -> Option<AnyElement> {
        if config.summary == "manual" {
            return None;
        }
        let bucket = if config.summary == "dream_api" {
            "dream_api"
        } else if config.summary == "openrouter" {
            "openrouter"
        } else if config.summary == "api" {
            "api"
        } else if config
            .summary
            .pointer("/harness/provider")
            .or_else(|| config.summary.pointer("/account/provider"))
            .and_then(Value::as_str)
            == Some("codex")
        {
            "codex"
        } else {
            "claude"
        };
        let mut options: Vec<(String, String)> = config
            .summary_models
            .get(bucket)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let id = item.get("id").and_then(Value::as_str)?;
                        let label = item
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or(id);
                        Some((id.to_owned(), label.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let active_id = config
            .effective_summary_model
            .clone()
            .or_else(|| config.summary_model.clone())
            .unwrap_or_default();
        if !active_id.is_empty() && !options.iter().any(|(id, _)| id == &active_id) {
            options.insert(0, (active_id.clone(), active_id.clone()));
        }
        if options.is_empty() {
            return None;
        }
        let label = options
            .iter()
            .find(|(id, _)| id == &active_id)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| options[0].1.clone());
        let weak = cx.entity().downgrade();
        let enabled = config.enabled;
        let current_mode = config.summary.clone();
        let api_id = config.api_id.clone();
        Some(
            Button::new("private-memory-summary-model")
                .small()
                .outline()
                .disabled(self.saving)
                .max_w(px(340.))
                .accessibility_label(label.clone())
                .child(div().min_w_0().truncate().child(label))
                .icon(IconName::ChevronDown)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let mut menu = sidebar::menu_style(menu);
                    for (id, item_label) in options.clone() {
                        let weak = weak.clone();
                        let mut change = json!({
                            "enabled": enabled,
                            "summary": current_mode,
                            "summary_model": id
                        });
                        if current_mode == "api" {
                            change["api_id"] = json!(api_id);
                        }
                        menu = menu.item(
                            PopupMenuItem::new(item_label)
                                .checked(id == active_id)
                                .on_click(move |_, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.configure(Some(change.clone()), window, cx)
                                    });
                                }),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }

    fn summary_fallback_controls(
        &self,
        config: &Config,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !matches!(
            config.summary.as_str(),
            Some("dream_api" | "openrouter" | "api")
        ) {
            return None;
        }
        let enabled = config.enabled;
        let current_provider = config
            .summary_fallback
            .as_ref()
            .map(|fb| fb.provider.clone())
            .unwrap_or_default();
        let mut harness_options = vec![(String::new(), t("memory_beta_summary_fallback_none"))];
        if config.claude_harness_available != Some(false) {
            harness_options.push(("claude".to_owned(), t("memory_beta_harness_claude")));
        }
        if config.codex_harness_available != Some(false) {
            harness_options.push(("codex".to_owned(), t("memory_beta_harness_codex")));
        }
        let harness_label = harness_options
            .iter()
            .find(|(id, _)| id == &current_provider)
            .map(|(_, label)| label.clone())
            // O plano B salvo continua valendo com o harness fora do ar; "Nenhum" o esconderia.
            .unwrap_or_else(|| {
                if current_provider.is_empty() {
                    t("memory_beta_summary_fallback_none")
                } else {
                    tr("claude_provider_unavailable")
                }
            });
        let weak = cx.entity().downgrade();
        let provider_btn = Button::new("private-memory-summary-fallback")
            .small()
            .outline()
            .disabled(self.saving)
            .max_w(px(280.))
            .accessibility_label(harness_label.clone())
            .child(div().min_w_0().truncate().child(harness_label))
            .icon(IconName::ChevronDown)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu);
                for (id, item_label) in harness_options.clone() {
                    let weak = weak.clone();
                    let change = json!({
                        "enabled": enabled,
                        "summary_fallback": {"provider": id}
                    });
                    menu = menu.item(
                        PopupMenuItem::new(item_label)
                            .checked(id == current_provider)
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.configure(Some(change.clone()), window, cx)
                                });
                            }),
                    );
                }
                menu
            });

        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(provider_btn);

        if let Some(fb) = &config.summary_fallback {
            let bucket = if fb.provider == "codex" {
                "codex"
            } else {
                "claude"
            };
            let mut model_opts: Vec<(String, String)> = config
                .summary_models
                .get(bucket)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let id = item.get("id").and_then(Value::as_str)?;
                            let label = item.get("label").and_then(Value::as_str).unwrap_or(id);
                            Some((id.to_owned(), label.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let active_model = config
                .effective_summary_fallback_model
                .clone()
                .or_else(|| fb.model.clone())
                .unwrap_or_default();
            if !active_model.is_empty() && !model_opts.iter().any(|(id, _)| id == &active_model) {
                model_opts.insert(0, (active_model.clone(), active_model.clone()));
            }
            if !model_opts.is_empty() {
                let model_label = model_opts
                    .iter()
                    .find(|(id, _)| id == &active_model)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_else(|| model_opts[0].1.clone());
                let weak = cx.entity().downgrade();
                let fb_provider = fb.provider.clone();
                let model_btn = Button::new("private-memory-summary-fallback-model")
                    .small()
                    .outline()
                    .disabled(self.saving)
                    .max_w(px(260.))
                    .accessibility_label(model_label.clone())
                    .child(div().min_w_0().truncate().child(model_label))
                    .icon(IconName::ChevronDown)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        let mut menu = sidebar::menu_style(menu);
                        for (id, item_label) in model_opts.clone() {
                            let weak = weak.clone();
                            let change = json!({
                                "enabled": enabled,
                                "summary_fallback": {
                                    "provider": fb_provider,
                                    "model": id
                                }
                            });
                            menu = menu.item(
                                PopupMenuItem::new(item_label)
                                    .checked(id == active_model)
                                    .on_click(move |_, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            this.configure(Some(change.clone()), window, cx)
                                        });
                                    }),
                            );
                        }
                        menu
                    });
                row = row.child(model_btn);
            }
        }
        Some(row.into_any_element())
    }

    /// Uma escolha só, para todos os projetos, que vai junto para as outras máquinas.
    fn search_rows(&self, config: &Config, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let selector = segments_where(
            "private-memory-search",
            &[t("memory_search_text"), t("memory_search_meaning")],
            &[],
            config.semantic as usize,
            &[true, config.semantic_available || config.semantic],
            self.saving,
            t("memory_search_needs_key"),
            |this: &mut Self, index, window, cx| {
                this.configure(Some(json!({"enabled":true,"semantic":index==1})), window, cx)
            },
            cx,
        );
        let missing_key = config.semantic && !config.semantic_available;
        let hint = div()
            .flex()
            .flex_col()
            .gap_1()
            .whitespace_normal()
            .child(t("memory_search_hint"))
            .child(muted(t("memory_semantic_policy")))
            .when(missing_key, |el| {
                el.child(div().text_color(theme::danger_text()).child(t("memory_search_key_missing")))
            });
        let mut rows = vec![
            setting_row_plain(false, t("memory_search_title"), hint, true, selector).into_any_element(),
        ];
        let weak = cx.entity().downgrade();
        let reload: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            let _ = weak.update(cx, |this, cx| this.configure(None, window, cx));
        });
        let picker = self.owner.update(cx, |h, cx| {
            h.render_api_key_picker(
                "private-memory-semantic-key",
                super::super::api_keys::Feature::MemorySemantic,
                tr_shared("api_keys_semantic_disabled", &[]),
                Some(reload),
                cx,
            )
        });
        if let Ok(picker) = picker {
            rows.push(
                setting_row_plain(
                    false,
                    tr_shared("api_keys_semantic_key_label", &[]),
                    div().child(tr_shared("api_keys_semantic_key_hint", &[])),
                    true,
                    picker,
                )
                .into_any_element(),
            );
        }
        if config.semantic {
            let first_prompt = config.first_prompt;
            let checkbox = Checkbox::new("private-memory-first-prompt")
                .label(t("memory_first_prompt_title"))
                .checked(first_prompt)
                .disabled(self.saving)
                .on_click(cx.listener(|this, checked: &bool, window, cx| {
                    this.configure(Some(json!({"enabled":true,"first_prompt":*checked})), window, cx)
                }));
            let consent = div()
                .relative()
                .flex()
                .flex_col()
                .gap_1()
                .whitespace_normal()
                .child(checkbox)
                .child(muted(t("memory_first_prompt_hint")))
                .child(muted(t("memory_first_prompt_local")));
            rows.push(
                div()
                    .px_4()
                    .pb_3()
                    .child(popup::anchor(consent, crate::tour::anchors::MEMORY_FIRST_PROMPT))
                    .into_any_element(),
            );
        }
        rows
    }

    fn scan_claude_global(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.claude_busy {
            return;
        }
        self.claude_busy = true;
        self.claude_status = None;
        let api = self.api.clone();
        let epoch = self.claude_epoch;
        run(
            &self.runtime,
            async move {
                let raw = api.server_read(&["memory", "claude", "sources"], &[], 30).await?;
                serde_json::from_value::<ClaudeGlobalSourcesReply>(raw)
                    .map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, _, cx| {
                this.claude_busy = false;
                if this.claude_epoch != epoch {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(reply) => {
                        this.claude_selected = reply
                            .groups
                            .iter()
                            .map(|g| g.project_id.clone())
                            .collect();
                        this.claude_groups = Some(reply.groups);
                    }
                    Err(_) => {
                        this.claude_status = Some(t("memory_beta_failed"));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn import_claude_global(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Com a troca de acervo pendente, a seleção ainda pode ser a do anterior.
        if self.claude_busy || self.saving {
            return;
        }
        let Some(groups) = &self.claude_groups else {
            return;
        };
        let sources: Vec<String> = groups
            .iter()
            .filter(|g| self.claude_selected.contains(&g.project_id))
            .flat_map(|g| g.sources.iter().map(|s| s.source_id.clone()))
            .collect();
        if sources.is_empty() {
            return;
        }
        let expected = groups
            .iter()
            .filter(|g| self.claude_selected.contains(&g.project_id))
            .count();
        self.claude_busy = true;
        self.claude_status = None;
        let api = self.api.clone();
        run(
            &self.runtime,
            async move {
                let raw = api
                    .server_send(
                        reqwest::Method::POST,
                        &["memory", "claude", "import"],
                        Some(json!({ "sources": sources })),
                        120,
                    )
                    .await?;
                serde_json::from_value::<ClaudeGlobalImportReply>(raw)
                    .map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, _, cx| {
                this.claude_busy = false;
                match result {
                    Ok(reply) => {
                        let unread: Vec<&ClaudeGlobalProjectResult> = reply
                            .projects
                            .iter()
                            .filter(|p| !p.failed_sources.is_empty())
                            .collect();
                        let failed: Vec<&str> = reply
                            .projects
                            .iter()
                            .filter(|p| p.error.is_some())
                            .map(|p| p.project_label.as_str())
                            .collect();
                        let mut parts = Vec::new();
                        if reply.imported_notes > 0 {
                            let touched = reply.projects.iter().filter(|p| p.imported > 0).count();
                            parts.push(tr_shared(
                                "memory_beta_claude_global_done",
                                &[
                                    ("notes", &reply.imported_notes.to_string()),
                                    ("projects", &touched.to_string()),
                                ],
                            ));
                        } else if unread.is_empty()
                            && failed.is_empty()
                            // Com pasta sumida fica só o aviso dela: a seleção não veio inteira.
                            && reply.missing_sources.is_empty()
                        {
                            // Servidor anterior omite o projeto que falhou na leitura: não é duplicata.
                            parts.push(if reply.projects.len() < expected {
                                t("memory_beta_claude_global_unreadable")
                            } else {
                                t("memory_beta_claude_global_none_new")
                            });
                        }
                        if !unread.is_empty() {
                            let count: usize = unread.iter().map(|p| p.failed_sources.len()).sum();
                            let labels: Vec<&str> =
                                unread.iter().map(|p| p.project_label.as_str()).collect();
                            parts.push(tr_shared(
                                "memory_beta_claude_global_failed_sources",
                                &[
                                    ("count", &count.to_string()),
                                    ("projects", &labels.join(", ")),
                                ],
                            ));
                        }
                        if !reply.missing_sources.is_empty() {
                            parts.push(tr_shared(
                                "memory_beta_claude_global_missing_sources",
                                &[("count", &reply.missing_sources.len().to_string())],
                            ));
                        }
                        if !failed.is_empty() {
                            parts.push(tr_shared(
                                "memory_beta_claude_global_failed_projects",
                                &[("projects", &failed.join(", "))],
                            ));
                        }
                        this.claude_status = Some(parts.join(" "));
                        this.claude_groups = None;
                        this.claude_selected.clear();
                    }
                    Err(_) => {
                        this.claude_status = Some(t("memory_beta_failed"));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn claude_global_section(&self, cx: &mut Context<Self>) -> Div {
        let mut block = div().flex().flex_col().gap_2();
        let scan_btn = Button::new("memory-claude-global-scan")
            .small()
            .outline()
            .disabled(self.saving || self.claude_busy)
            .label(t("memory_beta_claude_global_scan"))
            .on_click(cx.listener(|this, _, window, cx| this.scan_claude_global(window, cx)));
        let hint = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(t("memory_beta_claude_global_hint"))
            .when(self.claude_busy, |el| el.child(muted(tr("loading"))))
            .when_some(self.claude_status.clone(), |el, msg| el.child(muted(msg)));
        block = block.child(setting_row_plain(
            false,
            t("memory_beta_claude_global_title"),
            hint,
            true,
            scan_btn.into_any_element(),
        ));
        if let Some(groups) = &self.claude_groups {
            let mut list = div().flex().flex_col().gap_2().pl_3();
            if groups.is_empty() {
                list = list.child(muted(t("memory_beta_claude_global_empty")));
            } else {
                let all_ids: Vec<String> = groups.iter().map(|g| g.project_id.clone()).collect();
                list = list.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("memory-claude-global-all")
                                .small()
                                .outline()
                                .disabled(self.claude_busy)
                                .label(t("memory_beta_select_all"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.claude_selected = all_ids.iter().cloned().collect();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("memory-claude-global-none")
                                .small()
                                .outline()
                                .disabled(self.claude_busy)
                                .label(t("memory_beta_select_none"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.claude_selected.clear();
                                    cx.notify();
                                })),
                        ),
                );
                for group in groups {
                    let pid = group.project_id.clone();
                    let label = if group.existing_notes > 0 {
                        tr_shared(
                            "memory_beta_claude_global_item_existing",
                            &[
                                ("label", &group.project_label),
                                ("count", &group.total_notes.to_string()),
                                ("existing", &group.existing_notes.to_string()),
                            ],
                        )
                    } else {
                        tr_shared(
                            "memory_beta_claude_global_item",
                            &[
                                ("label", &group.project_label),
                                ("count", &group.total_notes.to_string()),
                            ],
                        )
                    };
                    list = list.child(
                        Checkbox::new(SharedString::from(format!("memory-claude-group-{pid}")))
                            .label(label)
                            .checked(self.claude_selected.contains(&pid))
                            .disabled(self.claude_busy)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if *checked {
                                    this.claude_selected.insert(pid.clone());
                                } else {
                                    this.claude_selected.remove(&pid);
                                }
                                cx.notify();
                            })),
                    );
                }
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("memory-claude-global-import")
                                .small()
                                .primary()
                                .disabled(
                                    self.claude_busy
                                        || self.saving
                                        || self.claude_selected.is_empty(),
                                )
                                .label(t("memory_beta_claude_global_import"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.import_claude_global(window, cx)
                                })),
                        )
                        .child(
                            Button::new("memory-claude-global-cancel")
                                .small()
                                .outline()
                                .disabled(self.claude_busy)
                                .label(t("memory_beta_cancel"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.claude_groups = None;
                                    this.claude_selected.clear();
                                    cx.notify();
                                })),
                        ),
                );
            }
            block = block.child(list);
        }
        block
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = settings_box();
        let title = t("memory_beta_title");
        if let Some(error) = &self.error {
            return panel.child(setting_row_plain(
                false,
                title,
                div().child(error.clone()),
                true,
                Button::new("private-memory-retry")
                    .small()
                    .outline()
                    .label(tr("retry"))
                    .on_click(cx.listener(|this, _, window, cx| this.configure(None, window, cx)))
                    .into_any_element(),
            ));
        }
        let Some(config) = self.config.as_ref() else {
            return panel.child(setting_row_plain(
                false,
                title,
                div().child(tr("loading")),
                false,
                div().into_any_element(),
            ));
        };
        let toggle = segments_where(
            "private-memory",
            &[t("memory_beta_off"), t("memory_beta_on")],
            &[],
            config.enabled as usize,
            &[true, true],
            self.saving,
            String::new(),
            |this: &mut Self, index, window, cx| {
                this.configure(Some(json!({"enabled":index==1})), window, cx)
            },
            cx,
        );
        let info = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(t("memory_beta_intro"))
            .child(tr_shared("memory_beta_server", &[("server", &self.label)]));
        panel = panel.child(setting_row_plain(false, title, info, true, toggle));
        let owner = self.owner.clone();
        let open = Button::new("open-private-memory")
            .small()
            .ghost()
            .label(t("memory_beta_open"))
            .icon(IconName::ChevronRight)
            .on_click(move |_, window, cx| {
                let _ = owner.update(cx, |app, cx| app.open_settings(Page::Memory, window, cx));
            });
        panel = panel.child(setting_row_plain(
            false,
            t("memory_beta_impact"),
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(t("memory_beta_hint"))
                .when(self.beta, |el| el.child(open)),
            true,
            div().into_any_element(),
        ));
        if self.beta {
            return panel;
        }
        let explanation = div()
            .flex()
            .flex_col()
            .child(t("memory_beta_cost"))
            .when(self.catalog_error, |el| {
                el.child(t("memory_beta_catalog_error"))
            });
        panel = panel.child(setting_row_plain(
            false,
            t("memory_beta_summary"),
            explanation,
            true,
            self.summaries(config, cx),
        ));
        if let Some(model_picker) = self.summary_models(config, cx) {
            panel = panel.child(setting_row_plain(
                false,
                t("memory_beta_summary_model"),
                div().child(t("memory_beta_summary_model_hint")),
                true,
                model_picker,
            ));
        }
        if let Some(fallback_picker) = self.summary_fallback_controls(config, cx) {
            panel = panel.child(setting_row_plain(
                false,
                t("memory_beta_summary_fallback"),
                div().child(t("memory_beta_summary_fallback_hint")),
                true,
                fallback_picker,
            ));
        }
        if config.enabled {
            panel = panel.children(self.search_rows(config, cx));
        }
        let enabled = config.enabled;
        let has_custom_storage = config
            .storage_dir
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let storage_hint = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(t("memory_beta_storage_dir_hint"))
            .when_some(config.effective_storage_dir.as_deref(), |el, active| {
                el.child(muted(tr_shared(
                    "memory_beta_storage_dir_active",
                    &[("path", active)],
                )))
            })
            .when_some(self.storage_error.clone(), |el, err| {
                el.child(div().text_color(theme::danger_text()).child(err))
            });
        let storage_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div().w(px(280.)).child(
                    Input::new(&self.storage_input)
                        .disabled(self.saving)
                        .aria_label(t("memory_beta_storage_dir")),
                ),
            )
            .child(
                Button::new("private-memory-storage-save")
                    .small()
                    .outline()
                    .disabled(self.saving)
                    .label(t("memory_beta_storage_dir_save"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let raw = this.storage_input.read(cx).value().to_string();
                        this.configure(
                            Some(json!({"enabled": enabled, "storage_dir": raw})),
                            window,
                            cx,
                        );
                    })),
            )
            .when(has_custom_storage, |el| {
                el.child(
                    Button::new("private-memory-storage-default")
                        .small()
                        .ghost()
                        .disabled(self.saving)
                        .label(t("memory_beta_storage_dir_default"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.configure(
                                Some(json!({"enabled": enabled, "storage_dir": ""})),
                                window,
                                cx,
                            );
                        })),
                )
            });
        panel = panel.child(setting_row_plain(
            false,
            t("memory_beta_storage_dir"),
            storage_hint,
            true,
            storage_controls.into_any_element(),
        ));
        if !config.enabled {
            return panel;
        }
        panel = panel.child(self.claude_global_section(cx));
        let Some(scope) = &self.scope else {
            return panel.child(setting_row_plain(
                false,
                t("memory_beta_notes"),
                div().child(t("memory_beta_no_session")),
                false,
                div().into_any_element(),
            ));
        };
        let open = Button::new("memory-project-notes")
            .small()
            .outline()
            .label(t(if self.notes.is_none() {
                "memory_beta_review"
            } else {
                "memory_beta_reload"
            }))
            .disabled(self.saving)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_notes(None, window, cx);
            }));
        panel
            .child(setting_row_plain(
                false,
                t("memory_beta_notes"),
                div().child(scope.name.clone()),
                true,
                open.into_any_element(),
            ))
            .children(self.notes.clone())
    }
}

fn t(key: &str) -> String {
    tr_shared(key, &[])
}
