//! A aba Beta e a página Memória leem o estado confirmado da máquina ativa.
mod notes;
mod scope;

use serde::Deserialize;

use self::notes::Notebook;
use self::scope::{Scope, private_scope};
use super::super::vault::muted;
use super::*;

#[derive(Deserialize)]
struct Config {
    enabled: bool,
    summary: Value,
    #[serde(default)]
    api_available: bool,
    api_id: Option<String>,
    api_label: Option<String>,
}

struct NewsTarget {
    owner: WeakEntity<Hangar>,
    note: crate::tour::Note,
    scroll: ScrollHandle,
}

struct Panel {
    owner: WeakEntity<Hangar>,
    api: Api,
    runtime: Arc<Runtime>,
    beta: bool,
    label: String,
    scope: Option<Scope>,
    config: Option<Config>,
    error: Option<String>,
    saving: bool,
    accounts: Vec<(String, Value)>,
    accounts_loading: bool,
    catalog_error: bool,
    notes: Option<Entity<Notebook>>,
    news: Option<NewsTarget>,
}

impl Hangar {
    pub(super) fn private_memory(
        &mut self,
        beta: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let news = self.settings_ui.memory_news.take();
        let Some(api) = self.api.clone() else {
            return muted(tr("settings_offline")).into_any_element();
        };
        if self.servers.iter().any(|entry| {
            self.is_active_key(&servers::norm(&entry.address)) && (entry.invite || entry.ephemeral)
        }) {
            return div().into_any_element();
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
                saving: false,
                accounts: Vec::new(),
                accounts_loading: false,
                catalog_error: false,
                notes: None,
            };
            panel.configure(None, window, cx);
            panel
        });
        if !panel.read(cx).api.same_credential(&api) {
            return muted(t("memory_beta_failed")).into_any_element();
        }
        panel.into_any_element()
    }
}

impl Panel {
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
                self.owner.clone(),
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
        let api = self.api.clone();
        let load_accounts = !self.beta && body.is_none();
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
                        if !config.enabled {
                            this.notes = None;
                        } else if news.is_some() && !this.beta {
                            this.open_notes(news, window, cx);
                        }
                        if !this.beta
                            && this
                                .config
                                .as_ref()
                                .is_some_and(|old| old.enabled != config.enabled)
                        {
                            // O Sonho troca de acervo assim que o servidor confirma a mudança.
                            let _ = this.owner.update(cx, |app, cx| {
                                app.settings_ui.memory_epoch =
                                    app.settings_ui.memory_epoch.wrapping_add(1);
                                cx.notify();
                            });
                        }
                        this.config = Some(config);
                        if load_accounts {
                            this.load_accounts(window, cx);
                        }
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
        let mut options = vec![
            (t("memory_beta_manual"), json!("manual")),
            (t("memory_beta_session"), json!("session")),
        ];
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
        options.extend(self.accounts.iter().cloned());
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
        if !config.enabled {
            return panel;
        }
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
