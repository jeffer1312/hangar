//! Página Troca automática: interruptor geral, troca entre agentes, ordem dos quatro harnesses e contas habilitadas.
//! Lê e grava em `GET`/`PUT /api/limit-switch/config` no servidor selecionado, junto de `GET /api/credenciais`.
use std::collections::BTreeSet;

use gpui_kit::component::switch::Switch;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::settings::{
    Page, PageHeader, SettingsPage, section_head, setting_row_plain, settings_alert_banner, settings_box, settings_footer,
};
use super::*;

const HARNESSES: [&str; 4] = ["claude", "antigravity", "codex", "kimi"];

fn default_true() -> bool { true }

fn default_harness_order() -> Vec<String> {
    HARNESSES.iter().map(|h| (*h).to_owned()).collect()
}

/// Garante que os quatro harnesses apareçam exatamente uma vez na ordem exibida.
fn normalize_harness_order(order: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(HARNESSES.len());
    for item in order {
        let lower = item.trim().to_ascii_lowercase();
        if HARNESSES.contains(&lower.as_str()) && !out.contains(&lower) {
            out.push(lower);
        }
    }
    for h in HARNESSES {
        if !out.iter().any(|item| item == h) {
            out.push(h.to_owned());
        }
    }
    out
}

/// Contrato de `GET`/`PUT /api/limit-switch/config`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct LimitSwitchConfig {
    #[serde(default = "default_true")]
    pub(super) enabled: bool,
    #[serde(default = "default_true")]
    pub(super) allow_cross_harness: bool,
    #[serde(default = "default_harness_order")]
    pub(super) harness_order: Vec<String>,
    #[serde(default)]
    pub(super) disabled_accounts: Vec<String>,
}

impl Default for LimitSwitchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            allow_cross_harness: true,
            harness_order: default_harness_order(),
            disabled_accounts: Vec::new(),
        }
    }
}

impl LimitSwitchConfig {
    fn normalized(mut self) -> Self {
        self.harness_order = normalize_harness_order(self.harness_order);
        self.disabled_accounts.retain(|id| !id.trim().is_empty());
        self
    }

    fn same_meaning(&self, other: &Self) -> bool {
        let left: BTreeSet<&str> = self.disabled_accounts.iter().map(String::as_str).collect();
        let right: BTreeSet<&str> = other.disabled_accounts.iter().map(String::as_str).collect();
        self.enabled == other.enabled
            && self.allow_cross_harness == other.allow_cross_harness
            && self.harness_order == other.harness_order
            && left == right
    }
}

/// Conta exibida na lista "Contas habilitadas" de `GET /api/credenciais`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AccountItem {
    pub(super) id: String,
    pub(super) harness: String,
    pub(super) label: String,
    pub(super) logged_in: Option<bool>,
    pub(super) max_pct: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReadFailure {
    Old,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ReadState {
    #[default]
    Loading,
    Old,
    Failed(String),
    Ready(LimitSwitchConfig),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum SaveState {
    #[default]
    Idle,
    Saving,
    Saved,
    Failed(String),
}

#[derive(Default)]
pub(in crate::app) struct LimitSwitchSettings {
    generation: u64,
    connection: u64,
    opened: bool,
    read: ReadState,
    draft: Option<LimitSwitchConfig>,
    accounts: Vec<AccountItem>,
    accounts_error: Option<String>,
    /// Releitura só das contas, que não toca no rascunho; `accounts_read` descarta a resposta de uma ida anterior.
    accounts_read: u64,
    accounts_loading: bool,
    save: SaveState,
}

impl LimitSwitchSettings {
    pub(super) fn is_dirty(&self) -> bool {
        match (&self.read, &self.draft) {
            (ReadState::Ready(saved), Some(draft)) => !draft.same_meaning(saved),
            _ => false,
        }
    }

    pub(super) fn set_enabled(&mut self, enabled: bool) {
        if let Some(draft) = &mut self.draft {
            draft.enabled = enabled;
            self.save = SaveState::Idle;
        }
    }

    pub(super) fn set_allow_cross_harness(&mut self, allow: bool) {
        if let Some(draft) = &mut self.draft {
            draft.allow_cross_harness = allow;
            self.save = SaveState::Idle;
        }
    }

    pub(super) fn move_harness(&mut self, index: usize, delta: isize) -> bool {
        let Some(draft) = &mut self.draft else { return false };
        let len = draft.harness_order.len();
        if index >= len { return false; }
        let target = index as isize + delta;
        if target < 0 || target as usize >= len { return false; }
        let target = target as usize;
        if target == index { return false; }
        draft.harness_order.swap(index, target);
        self.save = SaveState::Idle;
        true
    }

    pub(super) fn toggle_account(&mut self, credential_id: &str, enabled: bool) {
        let Some(draft) = &mut self.draft else { return };
        if enabled {
            draft.disabled_accounts.retain(|id| id != credential_id);
        } else if !draft.disabled_accounts.iter().any(|id| id == credential_id) {
            draft.disabled_accounts.push(credential_id.to_owned());
        }
        self.save = SaveState::Idle;
    }

    pub(super) fn is_account_enabled(&self, credential_id: &str) -> bool {
        self.draft.as_ref().is_none_or(|draft| !draft.disabled_accounts.iter().any(|id| id == credential_id))
    }

    pub(super) fn apply_read(&mut self, config: Result<LimitSwitchConfig, ReadFailure>, accounts: Result<Vec<AccountItem>, String>) {
        match config {
            Ok(cfg) => {
                let cfg = cfg.normalized();
                self.read = ReadState::Ready(cfg.clone());
                self.draft = Some(cfg);
            }
            Err(ReadFailure::Old) => {
                self.read = ReadState::Old;
                self.draft = None;
            }
            Err(ReadFailure::Failed(message)) => {
                self.read = ReadState::Failed(message);
                self.draft = None;
            }
        }
        self.apply_accounts(accounts);
        self.save = SaveState::Idle;
    }

    pub(super) fn apply_accounts(&mut self, accounts: Result<Vec<AccountItem>, String>) {
        match accounts {
            Ok(list) => {
                self.accounts = list;
                self.accounts_error = None;
            }
            Err(message) => {
                self.accounts.clear();
                self.accounts_error = Some(message);
            }
        }
    }

    /// A configuração chegou e só a lista de contas falhou: dá para reler só ela, sem perder o rascunho.
    pub(super) fn wants_accounts_retry(&self) -> bool {
        self.accounts_error.is_some() && !self.accounts_loading && matches!(self.read, ReadState::Ready(_))
    }

    pub(super) fn apply_save(&mut self, result: Result<LimitSwitchConfig, String>) {
        match result {
            Ok(saved) => {
                let saved = saved.normalized();
                self.read = ReadState::Ready(saved.clone());
                self.draft = Some(saved);
                self.save = SaveState::Saved;
            }
            Err(message) => {
                self.save = SaveState::Failed(message);
            }
        }
    }
}

pub(super) fn classify_read_error(error: &Failure) -> ReadFailure {
    if error.status == Some(404) && error.code.is_none() {
        ReadFailure::Old
    } else {
        ReadFailure::Failed(Hangar::fetch_failure(error))
    }
}

pub(super) fn parse_accounts(value: &Value) -> Vec<AccountItem> {
    let Some(rows) = value.as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for row in rows {
        let Some(id) = row.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
        let kind = row.get("tipo").and_then(Value::as_str).unwrap_or("");
        let harness = if kind == "claude" && id.starts_with("claude:") {
            "claude"
        } else if kind == "antigravity" && id.starts_with("antigravity:") {
            "antigravity"
        } else if kind == "codex" && id.starts_with("codex:") {
            "codex"
        } else if id.starts_with("kimi:") {
            "kimi"
        } else {
            continue;
        };
        let label = row.get("apelido").and_then(Value::as_str).filter(|s| !s.is_empty())
            .or_else(|| row.get("nome").and_then(Value::as_str).filter(|s| !s.is_empty()))
            .unwrap_or(id)
            .to_owned();
        let logged_in = if harness == "kimi" {
            // Conta Kimi configurada no config.toml participa mesmo sem campo login.
            Some(true)
        } else {
            row.get("login").and_then(|login| {
                let state = login.get("estado").and_then(Value::as_str);
                if state == Some("ok") || (harness == "antigravity" && state.is_none()) {
                    login.get("loggedIn").and_then(Value::as_bool)
                } else {
                    None
                }
            })
        };
        let max_pct = parse_quota_pct(row.get("cota"));
        out.push(AccountItem {
            id: id.to_owned(),
            harness: harness.to_owned(),
            label,
            logged_in,
            max_pct,
        });
    }
    out
}

fn parse_quota_pct(quota: Option<&Value>) -> Option<f64> {
    let quota = quota?;
    if quota.get("estado").and_then(Value::as_str) != Some("lida") {
        return None;
    }
    let windows = quota.get("janelas").and_then(Value::as_array)?;
    let global = windows.iter()
        .filter(|w| w.get("por_modelo").and_then(Value::as_bool) != Some(true))
        .filter_map(|w| w.get("pct").and_then(Value::as_f64).filter(|p| p.is_finite()))
        .reduce(f64::max);
    global.or_else(|| {
        windows.iter()
            .filter_map(|w| w.get("pct").and_then(Value::as_f64).filter(|p| p.is_finite()))
            .reduce(f64::max)
    })
}

fn account_status_text(account: &AccountItem) -> String {
    if account.logged_in == Some(false) {
        tr_shared("limit_switch_account_logged_out", &[])
    } else if let Some(pct) = account.max_pct {
        let rounded = format!("{}", pct.round() as i64);
        tr_shared("limit_switch_account_quota_pct", &[("pct", &rounded)])
    } else {
        tr_shared("limit_switch_account_no_quota", &[])
    }
}

async fn fetch_accounts(api: Api) -> Result<Vec<AccountItem>, String> {
    match api.server_read(&["credenciais"], &[], 30).await {
        Ok(value) => Ok(parse_accounts(&value)),
        Err(error) => Err(Hangar::fetch_failure(&error)),
    }
}

async fn fetch_limit_switch(api: Api) -> (Result<LimitSwitchConfig, ReadFailure>, Result<Vec<AccountItem>, String>) {
    let (config, accounts) = tokio::join!(
        api.server_read(&["limit-switch", "config"], &[], 15),
        fetch_accounts(api.clone()),
    );
    let config = match config {
        Ok(value) => serde_json::from_value(value).map_err(|_| ReadFailure::Failed(tr("invalid_response"))),
        Err(error) => Err(classify_read_error(&error)),
    };
    (config, accounts)
}

impl Hangar {
    pub(in crate::app) fn limit_switch_opened(&mut self, cx: &mut Context<Self>) {
        if self.limit_switch.opened && self.limit_switch.connection == self.connection {
            // Contas que falharam não ficam presas até reconectar: reabrir a página relê só elas.
            self.reload_limit_switch_accounts(cx);
            return;
        }
        self.load_limit_switch(cx);
    }

    fn reload_limit_switch_accounts(&mut self, cx: &mut Context<Self>) {
        if !self.limit_switch.wants_accounts_retry() {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        let generation = self.limit_switch.generation;
        let read = self.limit_switch.accounts_read + 1;
        self.limit_switch.accounts_read = read;
        self.limit_switch.accounts_loading = true;
        let task = self.runtime.spawn(fetch_accounts(api));
        cx.spawn(async move |this, cx| {
            let answer = task.await.unwrap_or_else(|_| Err(tr("invalid_response")));
            let _ = this.update(cx, |this, cx| {
                if this.limit_switch.generation != generation || this.limit_switch.accounts_read != read {
                    return;
                }
                this.limit_switch.accounts_loading = false;
                this.limit_switch.apply_accounts(answer);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn load_limit_switch(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let generation = self.limit_switch.generation + 1;
        self.limit_switch = LimitSwitchSettings {
            generation,
            connection: self.connection,
            opened: true,
            read: ReadState::Loading,
            ..Default::default()
        };
        let task = self.runtime.spawn(fetch_limit_switch(api));
        cx.spawn(async move |this, cx| {
            let answer = task.await.ok();
            let _ = this.update(cx, |this, cx| {
                if this.limit_switch.generation != generation {
                    return;
                }
                match answer {
                    Some((config, accounts)) => this.limit_switch.apply_read(config, accounts),
                    None => this.limit_switch.apply_read(
                        Err(ReadFailure::Failed(tr("invalid_response"))),
                        Ok(Vec::new()),
                    ),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save_limit_switch(&mut self, cx: &mut Context<Self>) {
        if self.limit_switch.save == SaveState::Saving || !self.limit_switch.is_dirty() {
            return;
        }
        let (Some(api), Some(draft)) = (self.api.clone(), self.limit_switch.draft.clone()) else { return };
        let generation = self.limit_switch.generation;
        self.limit_switch.save = SaveState::Saving;
        let sent = draft.clone();
        let body = json!(draft);
        let task = self.runtime.spawn(async move {
            api.server_send(reqwest::Method::PUT, &["limit-switch", "config"], Some(body), 15).await
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(Failure::local(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if this.limit_switch.generation != generation {
                    return;
                }
                let outcome = match result {
                    Ok(value) => Ok(serde_json::from_value(value).unwrap_or(sent)),
                    Err(error) => Err(Hangar::fetch_failure(&error)),
                };
                this.limit_switch.apply_save(outcome);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(in crate::app) fn render_limit_switch(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        let header = PageHeader::new(Page::LimitSwitch.title()).lead(tr_shared("limit_switch_intro", &[]));
        let page = div().flex().flex_col().gap_4();
        if self.api.is_none() {
            return SettingsPage::new(header, page.child(div().text_sm().text_color(theme::muted()).child(tr("settings_offline"))));
        }
        let retry = |cx: &mut Context<Self>| Button::new("limit-switch-retry").outline().small().label(tr("server_retry"))
            .on_click(cx.listener(|this, _, _, cx| this.load_limit_switch(cx)));
        match &self.limit_switch.read {
            ReadState::Loading => {
                return SettingsPage::new(header, page.child(
                    div().id("limit-switch-loading").role(Role::Status).aria_label(tr("loading"))
                        .text_sm().text_color(theme::muted()).child(tr("loading")),
                ));
            }
            ReadState::Old => {
                return SettingsPage::new(header, page.items_start()
                    .child(settings_alert_banner(theme::Alert::Warning, tr_shared("limit_switch_server_old", &[]))
                        .id("limit-switch-old").role(Role::Alert))
                    .child(retry(cx)));
            }
            ReadState::Failed(error) => {
                let message = tr_shared("limit_switch_load_failed", &[("error", error)]);
                return SettingsPage::new(header, page.items_start()
                    .child(settings_alert_banner(theme::Alert::Danger, message)
                        .id("limit-switch-error").role(Role::Alert))
                    .child(retry(cx)));
            }
            ReadState::Ready(_) => {}
        }

        let Some(draft) = self.limit_switch.draft.clone() else {
            return SettingsPage::new(header, page);
        };
        let live = self.settings_ui.live;
        let saving = self.limit_switch.save == SaveState::Saving;
        let dirty = self.limit_switch.is_dirty();

        let enabled_toggle = Switch::new("limit-switch-enabled")
            .checked(draft.enabled)
            .disabled(saving)
            .accessibility_label(tr_shared("limit_switch_enabled", &[]))
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.limit_switch.set_enabled(*checked);
                cx.notify();
            }));
        let cross_toggle = Switch::new("limit-switch-cross-harness")
            .checked(draft.allow_cross_harness)
            .disabled(saving || !draft.enabled)
            .accessibility_label(tr_shared("limit_switch_cross_harness", &[]))
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.limit_switch.set_allow_cross_harness(*checked);
                cx.notify();
            }));
        let switches_card = settings_box()
            .child(section_head(IconName::RefreshCw, Page::LimitSwitch.title(), None, None, px(16.)))
            .child(self.mark(
                setting_row_plain(
                    live,
                    tr_shared("limit_switch_enabled", &[]),
                    div().child(tr_shared("limit_switch_enabled_desc", &[])),
                    true,
                    enabled_toggle.into_any_element(),
                ),
                "limit_switch_enabled",
            ))
            .child(self.mark(
                setting_row_plain(
                    live,
                    tr_shared("limit_switch_cross_harness", &[]),
                    div().child(tr_shared("limit_switch_cross_harness_desc", &[])),
                    draft.enabled,
                    cross_toggle.into_any_element(),
                ),
                "limit_switch_cross_harness",
            ));

        let order_len = draft.harness_order.len();
        let move_up_label = tr_shared("limit_switch_move_up", &[]);
        let move_down_label = tr_shared("limit_switch_move_down", &[]);
        let order_rows: Vec<Div> = draft.harness_order.iter().enumerate().map(|(index, harness)| {
            let name = super::orchestration::provider_name(harness).to_owned();
            let title = div().flex().items_center().gap(px(10.))
                .child(div().w(px(20.)).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted())
                    .child(format!("{}.", index + 1)))
                .child(chrome::provider_glyph(harness, 18.))
                .child(name.clone());
            let controls = div().flex().items_center().gap_1()
                .child(Button::new(SharedString::from(format!("limit-switch-up-{harness}")))
                    .ghost().xsmall().icon(IconName::ChevronUp)
                    .disabled(saving || index == 0)
                    .tooltip(move_up_label.clone())
                    .accessibility_label(format!("{move_up_label}: {name}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.limit_switch.move_harness(index, -1) { cx.notify(); }
                    })))
                .child(Button::new(SharedString::from(format!("limit-switch-down-{harness}")))
                    .ghost().xsmall().icon(IconName::ChevronDown)
                    .disabled(saving || index + 1 >= order_len)
                    .tooltip(move_down_label.clone())
                    .accessibility_label(format!("{move_down_label}: {name}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.limit_switch.move_harness(index, 1) { cx.notify(); }
                    })));
            setting_row_plain(live, title, div(), draft.enabled && draft.allow_cross_harness, controls.into_any_element())
        }).collect();
        let order_card = settings_box()
            .child(self.mark(
                section_head(
                    IconName::Layers,
                    tr_shared("limit_switch_order_title", &[]),
                    Some(tr_shared("limit_switch_order_desc", &[])),
                    None,
                    px(16.),
                ),
                "limit_switch_order_title",
            ))
            .children(order_rows);

        let mut accounts_card = settings_box()
            .child(self.mark(
                section_head(
                    IconName::User,
                    tr_shared("limit_switch_accounts_title", &[]),
                    Some(tr_shared("limit_switch_accounts_desc", &[])),
                    None,
                    px(16.),
                ),
                "limit_switch_accounts_title",
            ));
        if let Some(error) = &self.limit_switch.accounts_error {
            let reloading = self.limit_switch.accounts_loading;
            accounts_card = accounts_card.child(
                div().border_t_1().border_color(theme::border()).px_4().py_3()
                    .flex().flex_col().items_start().gap_2()
                    .child(settings_alert_banner(theme::Alert::Warning, error.clone()))
                    .child(Button::new("limit-switch-accounts-retry").outline().small().label(tr("server_retry"))
                        .loading(reloading)
                        .disabled(reloading)
                        .on_click(cx.listener(|this, _, _, cx| this.reload_limit_switch_accounts(cx)))),
            );
        } else if self.limit_switch.accounts.is_empty() {
            accounts_card = accounts_card.child(
                div().border_t_1().border_color(theme::border()).px_4().py(px(14.))
                    .text_sm().text_color(theme::muted()).whitespace_normal()
                    .child(tr_shared("limit_switch_accounts_empty", &[])),
            );
        } else {
            let mut row_index = 0usize;
            for harness in &draft.harness_order {
                let items: Vec<AccountItem> = self.limit_switch.accounts.iter()
                    .filter(|account| account.harness == *harness)
                    .cloned()
                    .collect();
                if items.is_empty() { continue; }
                accounts_card = accounts_card.child(
                    div().border_t_1().border_color(theme::border()).px_4().pt(px(10.)).pb(px(6.))
                        .bg(theme::inset().opacity(0.45))
                        .flex().items_center().gap(px(8.))
                        .child(chrome::provider_glyph(harness, 14.))
                        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::muted())
                            .child(super::orchestration::provider_name(harness).to_owned())),
                );
                for account in items {
                    let id = account.id.clone();
                    let enabled = self.limit_switch.is_account_enabled(&id);
                    let status = account_status_text(&account);
                    let toggle_id = SharedString::from(format!("limit-switch-account-{row_index}"));
                    row_index += 1;
                    let toggle = Switch::new(toggle_id)
                        .checked(enabled)
                        .disabled(saving)
                        .accessibility_label(account.label.clone())
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.limit_switch.toggle_account(&id, *checked);
                            cx.notify();
                        }));
                    accounts_card = accounts_card.child(setting_row_plain(
                        live,
                        account.label,
                        div().child(status),
                        draft.enabled && account.logged_in != Some(false),
                        toggle.into_any_element(),
                    ));
                }
            }
        }

        let mut footer = settings_footer();
        match &self.limit_switch.save {
            SaveState::Saved => {
                footer = footer.child(
                    div().id("limit-switch-saved").role(Role::Status).text_sm().text_color(theme::success())
                        .child(tr_shared("limit_switch_saved", &[])),
                );
            }
            SaveState::Failed(error) => {
                let message = tr_shared("limit_switch_save_failed", &[("error", error)]);
                footer = footer.child(
                    settings_alert_banner(theme::Alert::Danger, message)
                        .flex_1().min_w_0().id("limit-switch-save-failed").role(Role::Alert),
                );
            }
            SaveState::Idle | SaveState::Saving => {}
        }
        footer = footer.child(
            Button::new("limit-switch-save").primary().small()
                .label(tr(if saving { "server_saving" } else { "server_save" }))
                .loading(saving)
                .disabled(saving || !dirty)
                .on_click(cx.listener(|this, _, _, cx| this.save_limit_switch(cx))),
        );

        let body = page.child(switches_card).child(order_card).child(accounts_card);
        SettingsPage::new(header, body).footer(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AccountItem, LimitSwitchConfig, LimitSwitchSettings, ReadFailure, ReadState, SaveState,
        classify_read_error, parse_accounts,
    };
    use crate::api::Failure;
    use serde_json::json;

    #[test]
    fn harness_reorder_moves_up_and_down_within_bounds_and_marks_dirty() {
        let mut settings = LimitSwitchSettings::default();
        settings.apply_read(Ok(LimitSwitchConfig::default()), Ok(Vec::new()));
        assert!(!settings.is_dirty());
        assert!(!settings.move_harness(0, -1), "primeiro item não sobe");
        assert!(!settings.move_harness(3, 1), "último item não desce");
        assert!(!settings.is_dirty());

        assert!(settings.move_harness(2, -1), "codex sobe para posição 1");
        assert_eq!(
            settings.draft.as_ref().expect("draft").harness_order,
            vec!["claude", "codex", "antigravity", "kimi"]
        );
        assert!(settings.is_dirty());

        assert!(settings.move_harness(1, 1), "voltar para ordem original limpa dirty");
        assert_eq!(
            settings.draft.as_ref().expect("draft").harness_order,
            vec!["claude", "antigravity", "codex", "kimi"]
        );
        assert!(!settings.is_dirty());
    }

    #[test]
    fn account_toggle_updates_disabled_accounts_and_keeps_new_accounts_enabled_by_default() {
        let mut settings = LimitSwitchSettings::default();
        settings.apply_read(Ok(LimitSwitchConfig::default()), Ok(vec![
            AccountItem { id: "claude:/a".into(), harness: "claude".into(), label: "A".into(), logged_in: Some(true), max_pct: Some(40.0) },
            AccountItem { id: "kimi:managed:kimi-code".into(), harness: "kimi".into(), label: "Kimi".into(), logged_in: Some(true), max_pct: None },
        ]));
        assert!(settings.is_account_enabled("claude:/a"));
        assert!(settings.is_account_enabled("claude:/nova-conta"));
        assert!(!settings.is_dirty());

        settings.toggle_account("claude:/a", false);
        assert!(!settings.is_account_enabled("claude:/a"));
        assert_eq!(settings.draft.as_ref().expect("draft").disabled_accounts, vec!["claude:/a"]);
        assert!(settings.is_dirty());

        settings.toggle_account("claude:/a", true);
        assert!(settings.is_account_enabled("claude:/a"));
        assert!(settings.draft.as_ref().expect("draft").disabled_accounts.is_empty());
        assert!(!settings.is_dirty());
    }

    #[test]
    fn dirty_state_tracks_switches_and_resets_on_save() {
        let mut settings = LimitSwitchSettings::default();
        settings.apply_read(Ok(LimitSwitchConfig::default()), Ok(Vec::new()));
        settings.set_allow_cross_harness(false);
        assert!(settings.is_dirty());
        let saved = settings.draft.clone().expect("draft");
        settings.apply_save(Ok(saved));
        assert!(!settings.is_dirty());
        assert_eq!(settings.save, SaveState::Saved);

        settings.set_enabled(false);
        assert!(settings.is_dirty());
        assert_eq!(settings.save, SaveState::Idle);
    }

    #[test]
    fn accounts_retry_keeps_the_draft_and_only_replaces_the_account_list() {
        let mut settings = LimitSwitchSettings::default();
        settings.apply_read(Ok(LimitSwitchConfig::default()), Err("credenciais fora".into()));
        assert!(settings.wants_accounts_retry());
        settings.set_allow_cross_harness(false);
        assert!(settings.is_dirty());

        settings.accounts_loading = true;
        assert!(!settings.wants_accounts_retry(), "uma releitura por vez");
        settings.accounts_loading = false;
        settings.apply_accounts(Ok(vec![
            AccountItem { id: "codex:/x".into(), harness: "codex".into(), label: "Codex".into(), logged_in: Some(true), max_pct: None },
        ]));
        assert_eq!(settings.accounts.len(), 1);
        assert!(settings.accounts_error.is_none());
        assert!(!settings.wants_accounts_retry());
        assert!(!settings.draft.as_ref().expect("draft").allow_cross_harness, "rascunho continua");
        assert!(settings.is_dirty());

        // Configuração que falhou tem a própria nova tentativa, a da página inteira.
        let mut failed = LimitSwitchSettings::default();
        failed.apply_read(Err(ReadFailure::Failed("x".into())), Err("y".into()));
        assert!(!failed.wants_accounts_retry());
    }

    #[test]
    fn old_server_404_without_code_becomes_read_state_old() {
        let old = Failure { status: Some(404), code: None, detail: "Not Found".into(), uncertain: false, retry_after: None };
        assert_eq!(classify_read_error(&old), ReadFailure::Old);
        let mut settings = LimitSwitchSettings::default();
        settings.apply_read(Err(classify_read_error(&old)), Ok(Vec::new()));
        assert_eq!(settings.read, ReadState::Old);

        let coded = Failure { status: Some(404), code: Some("not_found".into()), detail: "not_found".into(), uncertain: false, retry_after: None };
        assert!(matches!(classify_read_error(&coded), ReadFailure::Failed(_)));
    }

    #[test]
    fn parse_accounts_recognizes_all_four_harnesses_including_kimi_without_login() {
        let payload = json!([
            {"id": "claude:/h/.claude", "tipo": "claude", "nome": "Padrão", "apelido": "Principal",
             "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 32.4}]}},
            {"id": "antigravity:/h/.gemini", "tipo": "antigravity", "nome": "Google",
             "login": {"estado": "ok", "loggedIn": false}},
            {"id": "codex:/h/.codex", "tipo": "codex", "nome": "Codex", "codex_account": "default",
             "login": {"estado": "ok", "loggedIn": true}, "cota": {"estado": "lida", "janelas": [{"rotulo": "5h", "pct": 12.0}, {"rotulo": "7d", "pct": 55.0}]}},
            {"id": "kimi:managed:kimi-code", "tipo": "chave", "nome": "Kimi Code", "usos": ["kimi_cli"]},
            {"id": "chave:outro", "tipo": "chave", "nome": "Outro", "usos": ["claude_code"]}
        ]);
        let items = parse_accounts(&payload);
        assert_eq!(items.len(), 4);
        assert_eq!((items[0].harness.as_str(), items[0].label.as_str(), items[0].max_pct), ("claude", "Principal", Some(32.4)));
        assert_eq!((items[1].harness.as_str(), items[1].logged_in), ("antigravity", Some(false)));
        assert_eq!((items[2].harness.as_str(), items[2].max_pct), ("codex", Some(55.0)));
        assert_eq!((items[3].harness.as_str(), items[3].id.as_str(), items[3].logged_in, items[3].max_pct), ("kimi", "kimi:managed:kimi-code", Some(true), None));
    }
}
