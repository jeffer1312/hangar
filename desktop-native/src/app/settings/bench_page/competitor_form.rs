//! Novo competidor, abaixo da lista da Nova rodada: harness, conta, modelo, esforço e nome. As contas e os modelos vêm
//! das mesmas listas que a criação de sessão usa; o servidor grava no arquivo de competidores e recusa nome repetido.
//! Tirar só vale para quem nunca rodou, e pede confirmação.
use super::*;
use super::super::page_kit::{seg, seg_option};
use super::new_run::effort_label;
use crate::app::create::choices::{CLAUDE_EFFORTS, catalog_models, fixed_levels};
use serde_json::{Value, json};

pub(super) const HARNESSES: [(&str, &str); 3] = [("claude", "Claude Code"), ("codex", "Codex"), ("antigravity", "Antigravity")];

fn harness_label(harness: &str) -> &str {
    HARNESSES.iter().find(|(id, _)| *id == harness).map_or(harness, |(_, label)| *label)
}

/// Uma conta do harness: o valor que vai no competidor e o campo do catálogo de modelos dela.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AccountChoice { pub value: String, pub label: String, pub query: (&'static str, String) }

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModelChoice { pub value: String, pub label: String, pub efforts: Vec<String> }

/// As contas que a criação de sessão lista: `claude-configs`, `codex-contas` e `antigravity-contas` (a padrão do
/// Antigravity é a sem conta).
pub(super) fn accounts_from(harness: &str, value: &Value) -> Vec<AccountChoice> {
    let text = |item: &Value, key: &str| item[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    match harness {
        "claude" => value.as_array().into_iter().flatten().filter_map(|item| {
            let path = text(item, "path")?;
            Some(AccountChoice { label: text(item, "label").unwrap_or_else(|| path.clone()), query: ("config_dir", path.clone()), value: path })
        }).collect(),
        "codex" => value.as_array().into_iter().flatten().filter_map(|item| {
            let id = text(item, "id")?;
            Some(AccountChoice { label: text(item, "name").unwrap_or_else(|| id.clone()), query: ("codex_account", id.clone()), value: id })
        }).collect(),
        "antigravity" => value["accounts"].as_array().into_iter().flatten().filter(|item| item["padrao"] != true).filter_map(|item| {
            let (id, folder) = (text(item, "id")?, text(item, "pasta")?);
            Some(AccountChoice { label: id.clone(), query: ("conta", id), value: folder })
        }).collect(),
        _ => Vec::new(),
    }
}

fn accounts_path(harness: &str) -> &'static str {
    match harness { "codex" => "codex-contas", "antigravity" => "antigravity-contas", _ => "claude-configs" }
}

/// Os níveis que o servidor aceita, na ordem: os do modelo; sem eles, os fixos do harness.
pub(super) fn effort_options(harness: &str, model: Option<&ModelChoice>) -> Vec<String> {
    let from_model = model.map(|m| m.efforts.clone()).filter(|e| !e.is_empty());
    let levels: Vec<String> = from_model.unwrap_or_else(|| fixed_levels(harness).unwrap_or(&CLAUDE_EFFORTS[..]).iter().map(|s| (*s).to_owned()).collect());
    CLAUDE_EFFORTS.iter().filter(|level| levels.iter().any(|l| l == *level)).map(|s| (*s).to_owned()).collect()
}

pub(in crate::app) struct CompetitorInputs {
    model: Entity<InputState>,
    name: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// O formulário; o que vale está no arquivo do servidor, aqui fica a escolha até o Criar.
#[derive(Default)]
pub(in crate::app) struct CompetitorForm {
    pub open: bool,
    pub harness: String,
    pub account: Option<AccountChoice>,
    pub model: Option<ModelChoice>,
    pub effort: Option<String>,
    /// O que os campos de texto têm: modelo escrito (sem catálogo) e nome.
    pub model_text: String,
    pub name_text: String,
    accounts: Remote<Vec<AccountChoice>>,
    accounts_for: Option<(u64, String)>,
    models: Remote<Vec<ModelChoice>>,
    models_for: Option<(u64, String, Option<String>)>,
    saving: Remote<()>,
    removing: Remote<()>,
    pending_remove: Option<String>,
    inputs: Option<CompetitorInputs>,
    /// Os campos de texto se esvaziam no próximo desenho (só ele tem a janela).
    clear_inputs: bool,
    placeholder: String,
}

impl CompetitorForm {
    pub(super) fn show(&mut self) {
        self.open = true;
        if self.harness.is_empty() { self.harness = "claude".into(); }
        // Criar ainda em voo termina e entra na lista; só o erro de antes sai.
        if !self.saving.loading { self.saving.reset(); }
    }

    /// Outro harness: as contas e os modelos do anterior saem já, para nenhuma escolha cair no catálogo errado.
    pub(super) fn pick_harness(&mut self, harness: &str) {
        if self.harness == harness { return; }
        self.harness = harness.to_owned();
        (self.account, self.model, self.effort) = (None, None, None);
        self.accounts.reset();
        self.models.reset();
    }

    pub(super) fn pick_account(&mut self, account: Option<AccountChoice>) {
        if self.account == account { return; }
        self.account = account;
        (self.model, self.effort) = (None, None);
        self.models.reset();
    }

    /// A leitura dos modelos falhou: outra tentativa no próximo desenho.
    pub(super) fn retry_models(&mut self) { self.models_for = None; }

    pub(super) fn pick_model(&mut self, model: ModelChoice) {
        let levels = effort_options(&self.harness, Some(&model));
        if self.effort.as_ref().is_some_and(|e| !levels.contains(e)) { self.effort = None; }
        self.model = Some(model);
    }

    /// O catálogo da conta de agora; vazio = o servidor não listou, e o modelo vai escrito.
    fn catalog(&self) -> Option<&Vec<ModelChoice>> { self.models.ok().filter(|list| !list.is_empty()) }

    fn model_value(&self) -> Option<(String, String)> {
        if let Some(catalog) = self.catalog() {
            return self.model.as_ref().filter(|m| catalog.iter().any(|known| known.value == m.value)).map(|m| (m.value.clone(), m.label.clone()));
        }
        let text = self.model_text.trim();
        (!text.is_empty()).then(|| (text.to_owned(), text.to_owned()))
    }

    /// "<harness> · <modelo>", o nome que vale com o campo vazio.
    pub(super) fn suggested_name(&self) -> String {
        match self.model_value() {
            Some((_, label)) => format!("{} · {label}", harness_label(&self.harness)),
            None => harness_label(&self.harness).to_owned(),
        }
    }

    /// O corpo do `POST competitors`; sem modelo, nada.
    pub(super) fn body(&self) -> Option<Value> {
        // A conta escolhida tem de estar na lista do harness de agora.
        if let Some(account) = &self.account && !self.accounts.ok().is_some_and(|list| list.contains(account)) { return None; }
        let (model, _) = self.model_value()?;
        let name = Some(self.name_text.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| self.suggested_name());
        Some(json!({"harness": self.harness, "model": model, "effort": self.effort, "account": self.account.as_ref().map(|a| a.value.clone()), "name": name}))
    }

    /// Criou: o formulário fecha e volta limpo para o próximo.
    pub(super) fn created(&mut self) {
        let inputs = self.inputs.take();
        *self = Self { clear_inputs: inputs.is_some(), inputs, ..Self::default() };
    }

    pub(super) fn busy(&self) -> bool { self.removing.loading }

    pub(super) fn ask_remove(&mut self, id: String) { self.pending_remove = Some(id); }

    /// O diálogo confirmou: devolve quem tirar, uma vez.
    pub(super) fn confirm_remove(&mut self) -> Option<String> { self.pending_remove.take() }
}

fn label(text: String) -> Div {
    div().mt(px(12.)).mb(px(6.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text)
}

fn note(text: String) -> Div {
    div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(text)
}

impl Hangar {
    fn bench_form(&mut self) -> &mut CompetitorForm { &mut self.settings_ui.bench.new_run.form }

    fn load_competitor_accounts(&mut self, harness: String, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let connection = self.connection;
        let form = self.bench_form();
        form.accounts_for = Some((connection, harness.clone()));
        let seq = form.accounts.start();
        self.server_get(vec![accounts_path(&harness).into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e)).map(|v| accounts_from(&harness, &v));
            this.bench_form().accounts.finish(seq, result);
            cx.notify();
        });
    }

    fn load_competitor_models(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let connection = self.connection;
        let form = self.bench_form();
        let harness = form.harness.clone();
        let account = form.account.clone();
        form.models_for = Some((connection, harness.clone(), account.as_ref().map(|a| a.value.clone())));
        let seq = form.models.start();
        let mut query = vec![("provider".to_owned(), harness)];
        if let Some(account) = account { query.push((account.query.0.to_owned(), account.query.1)); }
        self.server_get(vec!["model-options".into()], query, TIMEOUT * 2, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| catalog_models(&v)).map(|models| models.into_iter()
                .filter(|m| m.id != "default")
                .map(|m| ModelChoice { value: m.value(), label: m.label(), efforts: m.efforts.clone() }).collect());
            this.bench_form().models.finish(seq, result);
            cx.notify();
        });
    }

    fn ensure_competitor_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connection = self.connection;
        let form = &self.settings_ui.bench.new_run.form;
        if !form.open { return; }
        let harness = form.harness.clone();
        if form.accounts_for.as_ref() != Some(&(connection, harness.clone())) { self.load_competitor_accounts(harness.clone(), cx); }
        let form = &self.settings_ui.bench.new_run.form;
        let account = form.account.as_ref().map(|a| a.value.clone());
        if form.models_for.as_ref() != Some(&(connection, harness, account)) { self.load_competitor_models(cx); }
        if self.settings_ui.bench.new_run.form.inputs.is_none() {
            let model = cx.new(|cx| InputState::new(window, cx).placeholder(tr("bench_comp_model_placeholder")));
            let name = cx.new(|cx| InputState::new(window, cx));
            let changed = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| if matches!(event, InputEvent::Change) {
                let Some(inputs) = this.settings_ui.bench.new_run.form.inputs.as_ref() else { return };
                let (model, name) = (inputs.model.read(cx).value().to_string(), inputs.name.read(cx).value().to_string());
                let form = this.bench_form();
                (form.model_text, form.name_text) = (model, name);
                cx.notify();
            };
            let subscriptions = vec![
                cx.subscribe_in(&model, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
                cx.subscribe_in(&name, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
            ];
            self.bench_form().inputs = Some(CompetitorInputs { model, name, _subscriptions: subscriptions });
        }
        let form = self.bench_form();
        let suggestion = form.suggested_name();
        let clear = std::mem::take(&mut form.clear_inputs);
        let stale = form.placeholder != suggestion;
        form.placeholder.clone_from(&suggestion);
        let Some(inputs) = form.inputs.as_ref() else { return };
        let (model, name) = (inputs.model.clone(), inputs.name.clone());
        if clear {
            model.update(cx, |input, cx| input.set_value("", window, cx));
            name.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if stale { name.update(cx, |input, cx| input.set_placeholder(suggestion, window, cx)); }
    }

    fn create_competitor(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let form = self.bench_form();
        if form.saving.loading { return; }
        let Some(body) = form.body() else { return };
        let seq = form.saving.start();
        self.bench_send(reqwest::Method::POST, &["bench", "competitors"], Some(body), cx, move |this: &mut Self, result, cx| {
            let id = result.as_ref().ok().and_then(|v| v["id"].as_str()).map(str::to_owned);
            if !this.bench_form().saving.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if let Some(id) = id {
                let name = this.bench_form().body().and_then(|b| b["name"].as_str().map(str::to_owned)).unwrap_or_else(|| id.clone());
                this.bench_form().created();
                this.settings_ui.bench.toast.show(tr("bench_comp_created").replace("{nome}", &name), cx);
                this.settings_ui.bench.new_run.competitors_for = None;
                this.edit_bench_choice(move |c| { c.competitors.retain(|known| known != &id); c.competitors.push(id); }, cx);
            }
            cx.notify();
        });
    }

    pub(super) fn ask_remove_competitor(&mut self, id: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.bench_form().ask_remove(id);
        let weak = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("bench_comp_remove_title").replace("{nome}", &name), tr("bench_comp_remove_body"), tr("bench_comp_remove_ok"),
            ButtonVariant::Danger, move |_, cx| {
                let _ = weak.update(cx, |this, cx| if let Some(id) = this.bench_form().confirm_remove() { this.remove_competitor(id, cx) });
                true
            });
    }

    fn remove_competitor(&mut self, id: String, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.bench_form().removing.start();
        let path_id = id.clone();
        self.bench_send(reqwest::Method::DELETE, &["bench", "competitors", &path_id], None, cx, move |this: &mut Self, result, cx| {
            let ok = result.is_ok();
            if !this.bench_form().removing.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if ok {
                this.settings_ui.bench.toast.show(tr("bench_comp_removed"), cx);
                this.settings_ui.bench.new_run.competitors_for = None;
                if this.settings_ui.bench.new_run.current(this.settings_ui.bench.overview.ok()).is_some_and(|c| c.competitors.contains(&id)) {
                    this.edit_bench_choice(move |c| c.competitors.retain(|known| known != &id), cx);
                }
            }
            cx.notify();
        });
    }

    /// O botão "Novo competidor" ou o formulário aberto, abaixo da lista.
    pub(super) fn bench_competitor_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_competitor_form(window, cx);
        let form = &self.settings_ui.bench.new_run.form;
        let remove_error = form.removing.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !form.removing.loading).cloned();
        if !form.open {
            return div().flex().flex_col().gap(px(8.))
                .children(remove_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
                .child(div().flex().child(Button::new("bench-comp-new").ghost().small().icon(IconName::Plus).label(tr("bench_comp_new"))
                    .on_click(cx.listener(|this, _, _, cx| { this.bench_form().show(); cx.notify(); }))))
                .into_any_element();
        }
        let harness = seg(HARNESSES.iter().map(|(id, text)| {
            let id = *id;
            seg_option(SharedString::from(format!("bench-comp-harness-{id}")), (*text).to_owned(), form.harness == id, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| { this.bench_form().pick_harness(id); cx.notify(); }))
                .into_any_element()
        }).collect());
        let accounts: AnyElement = match &form.accounts.value {
            Some(Ok(list)) => {
                let mut options = vec![seg_option("bench-comp-account-default".into(), tr("bench_comp_account_default"), form.account.is_none(), false, window, cx)
                    .on_click(cx.listener(|this, _, _, cx| { this.bench_form().pick_account(None); cx.notify(); })).into_any_element()];
                options.extend(list.iter().enumerate().map(|(ix, account)| {
                    let chosen = account.clone();
                    seg_option(SharedString::from(format!("bench-comp-account-{ix}")), account.label.clone(), form.account.as_ref() == Some(account), false, window, cx)
                        .on_click(cx.listener(move |this, _, _, cx| { this.bench_form().pick_account(Some(chosen.clone())); cx.notify(); }))
                        .into_any_element()
                }));
                div().flex().child(seg(options).flex_wrap()).into_any_element()
            }
            Some(Err(error)) if !form.accounts.loading => note(tr("bench_comp_accounts_failed").replace("{erro}", error)).into_any_element(),
            _ => note(tr("loading")).into_any_element(),
        };
        let catalog = form.catalog().cloned();
        let models_error = form.models.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !form.models.loading).cloned();
        let models: AnyElement = match (&catalog, form.models.loading && form.models.value.is_none(), models_error) {
            (_, true, _) => note(tr("loading")).into_any_element(),
            // Sem a lista, o modelo vai escrito; a falha aparece com outra tentativa.
            (None, _, Some(error)) => div().flex().flex_col().gap(px(4.))
                .children(form.inputs.as_ref().map(|inputs| Input::new(&inputs.model).small().aria_label(tr("bench_comp_model"))))
                .child(note(tr("bench_comp_models_failed").replace("{erro}", &error)))
                .child(div().flex().child(press("bench-comp-models-retry", Look::Plain).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| { this.bench_form().retry_models(); cx.notify(); }))))
                .into_any_element(),
            (Some(list), _, _) => div().flex().child(seg(list.iter().enumerate().map(|(ix, model)| {
                let chosen = model.clone();
                seg_option(SharedString::from(format!("bench-comp-model-{ix}")), model.label.clone(), form.model.as_ref().is_some_and(|m| m.value == model.value), false, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| { this.bench_form().pick_model(chosen.clone()); cx.notify(); }))
                    .into_any_element()
            }).collect()).flex_wrap()).into_any_element(),
            (None, _, None) => div().flex().flex_col().gap(px(4.))
                .children(form.inputs.as_ref().map(|inputs| Input::new(&inputs.model).small().aria_label(tr("bench_comp_model"))))
                .child(note(tr("bench_comp_model_free")))
                .into_any_element(),
        };
        let levels = effort_options(&form.harness, form.model.as_ref());
        let effort = (!levels.is_empty()).then(|| {
            let mut options = vec![seg_option("bench-comp-effort-default".into(), tr("bench_comp_effort_default"), form.effort.is_none(), false, window, cx)
                .on_click(cx.listener(|this, _, _, cx| { this.bench_form().effort = None; cx.notify(); })).into_any_element()];
            options.extend(levels.into_iter().map(|level| {
                let value = level.clone();
                seg_option(SharedString::from(format!("bench-comp-effort-{level}")), effort_label(&level), form.effort.as_deref() == Some(level.as_str()), false, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| { this.bench_form().effort = Some(value.clone()); cx.notify(); }))
                    .into_any_element()
            }));
            div().flex().child(seg(options).flex_wrap())
        });
        let error = form.saving.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !form.saving.loading).cloned();
        let ready = form.body().is_some() && !form.saving.loading;
        div().flex().flex_col().p(px(14.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(theme::settings_panel())
            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_comp_title")))
            .child(label(tr("bench_comp_harness"))).child(div().flex().child(harness))
            .child(label(tr("bench_comp_account"))).child(accounts)
            .child(label(tr("bench_comp_model"))).child(models)
            .when_some(effort, |el, effort| el.child(label(tr("bench_comp_effort"))).child(effort))
            .child(label(tr("bench_comp_name")))
            .children(form.inputs.as_ref().map(|inputs| Input::new(&inputs.name).small().aria_label(tr("bench_comp_name"))))
            .child(div().mt(px(4.)).child(note(tr("bench_comp_name_hint"))))
            .children(error.map(|e| div().mt(px(10.)).child(settings_alert_banner(theme::Alert::Danger, e))))
            .child(div().mt(px(14.)).flex().gap(px(8.))
                .child(Button::new("bench-comp-create").primary().small().label(tr("bench_comp_create")).disabled(!ready)
                    .on_click(cx.listener(|this, _, _, cx| this.create_competitor(cx))))
                .child(Button::new("bench-comp-cancel").ghost().small().label(tr("cancel"))
                    .on_click(cx.listener(|this, _, _, cx| { this.bench_form().open = false; cx.notify(); }))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{AccountChoice, CompetitorForm, ModelChoice, accounts_from, effort_options};
    use serde_json::json;

    #[test]
    fn the_accounts_come_from_the_lists_the_new_session_uses() {
        let claude = accounts_from("claude", &json!([{"path": "/h/.claude-b", "label": "trabalho", "active": false}, {"path": ""}]));
        assert_eq!(claude, [AccountChoice { value: "/h/.claude-b".into(), label: "trabalho".into(), query: ("config_dir", "/h/.claude-b".into()) }]);
        let codex = accounts_from("codex", &json!([{"id": "outra", "name": "Outra", "is_default": false}]));
        assert_eq!((codex[0].value.as_str(), codex[0].query.0), ("outra", "codex_account"));
        let agy = accounts_from("antigravity", &json!({"accounts": [{"id": "default", "padrao": true, "pasta": "/h/.gemini"}, {"id": "extra", "pasta": "/h/.gemini-extra"}]}));
        assert_eq!(agy, [AccountChoice { value: "/h/.gemini-extra".into(), label: "extra".into(), query: ("conta", "extra".into()) }], "a padrão é a sem conta");
    }

    #[test]
    fn the_efforts_are_the_model_ones_the_server_accepts() {
        let model = ModelChoice { value: "m".into(), label: "M".into(), efforts: vec!["minimal".into(), "high".into(), "low".into()] };
        assert_eq!(effort_options("codex", Some(&model)), ["low", "high"]);
        assert_eq!(effort_options("claude", None), ["low", "medium", "high", "xhigh", "max"]);
        assert!(effort_options("antigravity", None).is_empty(), "o esforço do Antigravity mora no modelo");
    }

    /// O nome sugerido é "<harness> · <modelo>"; sem catálogo o modelo vai escrito; sem modelo, nada a criar.
    #[test]
    fn the_body_suggests_the_name_and_needs_a_model() {
        let mut form = CompetitorForm::default();
        form.show();
        form.pick_harness("codex");
        assert_eq!(form.body(), None);
        form.model_text = " gpt-teste ".into();
        let body = form.body().unwrap();
        assert_eq!(body, json!({"harness": "codex", "model": "gpt-teste", "effort": null, "account": null, "name": "Codex · gpt-teste"}));
        form.models.set(Ok(vec![ModelChoice { value: "modelo-x".into(), label: "Modelo X".into(), efforts: vec!["high".into()] }]));
        assert_eq!(form.body(), None, "com catálogo, o modelo sai dele");
        form.pick_model(ModelChoice { value: "modelo-x".into(), label: "Modelo X".into(), efforts: vec!["high".into()] });
        form.effort = Some("high".into());
        let account = AccountChoice { value: "conta-b".into(), label: "B".into(), query: ("codex_account", "conta-b".into()) };
        form.accounts.set(Ok(vec![account.clone()]));
        form.pick_account(Some(account));
        assert_eq!((form.model.clone(), form.effort.clone()), (None, None), "outra conta, outro catálogo");
        form.models.set(Ok(vec![ModelChoice { value: "modelo-x".into(), label: "Modelo X".into(), efforts: vec!["high".into()] }]));
        form.pick_model(ModelChoice { value: "modelo-x".into(), label: "Modelo X".into(), efforts: vec!["high".into()] });
        form.name_text = "Meu nome".into();
        let body = form.body().unwrap();
        assert_eq!((&body["model"], &body["account"], &body["name"]), (&json!("modelo-x"), &json!("conta-b"), &json!("Meu nome")));
        form.created();
        assert!(!form.open && form.harness.is_empty() && form.body().is_none(), "criou: fecha limpo");
    }

    /// Trocar de harness tira as contas e os modelos do anterior: nada escolhido lá vai no competidor de agora.
    #[test]
    fn another_harness_drops_the_catalogs_of_the_previous() {
        let mut form = CompetitorForm::default();
        form.show();
        let claude = AccountChoice { value: "/h/.claude-b".into(), label: "B".into(), query: ("config_dir", "/h/.claude-b".into()) };
        form.accounts.set(Ok(vec![claude.clone()]));
        form.models.set(Ok(vec![ModelChoice { value: "opus".into(), label: "Opus".into(), efforts: Vec::new() }]));
        form.pick_harness("codex");
        assert!(form.accounts.value.is_none() && form.models.value.is_none(), "a lista do Claude não aparece no Codex");
        (form.account, form.model) = (Some(claude), Some(ModelChoice { value: "opus".into(), label: "Opus".into(), efforts: Vec::new() }));
        form.accounts.set(Ok(Vec::new()));
        form.models.set(Ok(vec![ModelChoice { value: "gpt".into(), label: "GPT".into(), efforts: Vec::new() }]));
        assert_eq!(form.body(), None, "conta e modelo fora das listas de agora não criam");
    }

    /// Cancelar e abrir de novo com o Criar em voo: a resposta ainda vale.
    #[test]
    fn reopening_keeps_a_create_in_flight() {
        let mut form = CompetitorForm::default();
        form.show();
        let seq = form.saving.start();
        form.open = false;
        form.show();
        assert!(form.saving.finish(seq, Ok(())), "a criação em voo termina");
        form.saving.finish(seq, Err("x".into()));
        form.show();
        assert!(form.saving.value.is_none(), "o erro de antes sai ao abrir");
    }

    #[test]
    fn removing_needs_the_confirmation() {
        let mut form = CompetitorForm::default();
        assert_eq!(form.confirm_remove(), None);
        form.ask_remove("novo".into());
        assert_eq!(form.confirm_remove().as_deref(), Some("novo"));
        assert_eq!(form.confirm_remove(), None);
    }
}
