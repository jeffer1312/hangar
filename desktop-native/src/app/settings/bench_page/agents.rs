//! Os agentes da Nova comparação, do Novo duelo e do "Fazer um pedido" (lá em fichas): modelo, conta e quanto cada um pensa. Trocar um deles pede ao
//! servidor o competidor daquela combinação (`competitors/variant`), que acha o que já existe ou cria: ninguém escreve
//! nome nem id. As contas, os modelos e o saldo vêm das mesmas leituras da criação de sessão.
use super::*;
use super::new_run::{effort_label, short_date};
use super::result::{fill, short_name, strip_effort};
use crate::api::{bench::CompetitorEntry, bench_request};
use crate::app::controls::capitalized;
use crate::app::create::{menu_row_marked, wanted};
use crate::app::create::choices::{CLAUDE_EFFORTS, QuotaLine, catalog_models, exhausted, fixed_levels, quota_of};
use gpui_kit::component::popover::Popover;
use serde_json::{Value, json};

pub(super) const HARNESSES: [(&str, &str); 3] = [("claude", "Claude Code"), ("codex", "Codex"), ("antigravity", "Antigravity")];
pub(super) const MAX_AGENTS: usize = 4;
const CARD_WIDTH: f32 = 262.;
const CARD_MIN_WIDTH: f32 = 220.;
const CARD_GAP: f32 = 14.;
const MENU_WIDTH: f32 = 290.;

pub(super) fn harness_label(harness: &str) -> &str {
    HARNESSES.iter().find(|(id, _)| *id == harness).map_or(harness, |(_, label)| *label)
}

/// Uma conta do harness: o valor que vai no competidor, o campo do catálogo de modelos dela e o id dela no saldo.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AccountChoice { pub value: String, pub label: String, pub default: bool, pub query: (&'static str, String), pub quota: Option<String> }

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModelChoice { pub value: String, pub label: String, pub efforts: Vec<String> }

/// De qual escolha são os cartões: cada tela tem os seus agentes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentsFor { Run, Duel, Request }

impl AgentsFor {
    /// Quantos cabem; no pedido livre as respostas se comparam todas de uma vez, e cabem mais.
    fn max(self) -> usize { if self == AgentsFor::Request { bench_request::MAX_AGENTS } else { MAX_AGENTS } }
}

/// Um cartão de uma das telas; a posição seguinte à última é o "Adicionar agente".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot { who: AgentsFor, at: usize }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    /// Os três campos e o Tirar, no menu da ficha do pedido livre.
    All,
    Model, Account, Effort,
}

/// A mudança que a pessoa pediu num cartão.
#[derive(Clone, Debug)]
pub(super) enum Change { Model(String, ModelChoice), Account(AccountChoice), Effort(Option<String>) }

/// As contas que a criação de sessão lista: `claude-configs`, `codex-contas` e `antigravity-contas`.
pub(super) fn accounts_from(harness: &str, value: &Value) -> Vec<AccountChoice> {
    let text = |item: &Value, key: &str| item[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    match harness {
        "claude" => value.as_array().into_iter().flatten().filter_map(|item| {
            let path = text(item, "path")?;
            Some(AccountChoice { label: text(item, "label").unwrap_or_else(|| path.clone()), default: item["active"] == true,
                query: ("config_dir", path.clone()), quota: Some(format!("claude:{path}")), value: path })
        }).collect(),
        "codex" => value.as_array().into_iter().flatten().filter_map(|item| {
            let id = text(item, "id")?;
            Some(AccountChoice { label: text(item, "name").unwrap_or_else(|| id.clone()), default: item["is_default"] == true,
                query: ("codex_account", id.clone()), quota: text(item, "credential_id"), value: id })
        }).collect(),
        "antigravity" => value["contas"].as_array().into_iter().flatten().filter_map(|item| {
            let (id, folder) = (text(item, "id")?, text(item, "pasta")?);
            let default = item["padrao"] == true;
            Some(AccountChoice { label: if default { tr("bench_agent_default_account") } else { id.clone() }, default, query: ("conta", id),
                quota: text(item, "credencial"), value: folder })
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

/// "Opus 5.6" → ("opus", [5, 6]); "GPT-6.2-Sol" → ("gpt sol", [6, 2]).
fn family(label: &str) -> (String, Vec<u32>) {
    let (mut words, mut version) = (Vec::new(), Vec::new());
    for word in label.split([' ', '-']).filter(|w| !w.is_empty()) {
        if version.is_empty() && word.starts_with(|c: char| c.is_ascii_digit()) && word.chars().all(|c| c.is_ascii_digit() || c == '.') {
            version = word.split('.').filter_map(|part| part.parse().ok()).collect();
        } else {
            words.push(word.to_lowercase());
        }
    }
    (words.join(" "), version)
}

/// Os modelos de agora e os anteriores: de cada família fica a versão mais nova, mais os que já estão em uso na bancada.
pub(super) fn split_models(list: &[ModelChoice], used: &[String]) -> (Vec<ModelChoice>, Vec<ModelChoice>) {
    let families: Vec<(String, Vec<u32>)> = list.iter().map(|m| family(&m.label)).collect();
    let newest = |ix: usize| families.iter().all(|(name, version)| *name != families[ix].0 || *version <= families[ix].1);
    let (now, before): (Vec<_>, Vec<_>) = list.iter().enumerate().partition(|(ix, m)| used.contains(&m.value) || newest(*ix));
    (now.into_iter().map(|(_, m)| m.clone()).collect(), before.into_iter().map(|(_, m)| m.clone()).collect())
}

#[derive(Default)]
pub(in crate::app) struct AgentsUi {
    loaded_for: Option<u64>,
    accounts: HashMap<String, Remote<Vec<AccountChoice>>>,
    /// Por harness e conta: sem conta, o catálogo da padrão.
    models: HashMap<(String, Option<String>), Remote<Vec<ModelChoice>>>,
    /// Os catálogos já pedidos desde a última abertura: a leitura que falhou se repete na próxima.
    models_asked: HashSet<(String, Option<String>)>,
    quotas: Remote<Vec<QuotaLine>>,
    /// O menu aberto: de qual cartão e de qual campo.
    menu: Option<(Slot, Field)>,
    older_open: bool,
    search: Option<(Entity<InputState>, Subscription)>,
    query: String,
    saving: Remote<()>,
    /// De qual competidor é a troca em curso; `None` é o agente novo.
    saving_for: Option<String>,
    /// A mudança pedida com a escolha de antes ainda por gravar: o servidor apaga o competidor novo que o rascunho não
    /// cita, então ela só vai depois da gravação.
    pub(super) waiting: Option<(AgentsFor, Option<String>, Change)>,
}

impl AgentsUi {
    /// Voltar à aba relê contas, modelos e saldo; o que já veio fica na tela até a resposta.
    pub(super) fn opened(&mut self) { (self.loaded_for, self.menu) = (None, None); }

    /// Uma troca de agente ainda não chegou à escolha: os cartões e o Começar esperam por ela.
    pub(super) fn busy(&self) -> bool { self.saving.loading || self.waiting.is_some() }

    /// O campo aberto no menu de um cartão; o menu da ficha passa por todos os campos dela sem fechar.
    fn menu_in(&self, slot: Slot, field: Field) -> Option<Field> {
        self.menu.filter(|(at, now)| *at == slot && (field == Field::All || *now == field)).map(|(_, now)| now)
    }

    fn busy_with(&self, id: Option<&str>) -> bool {
        self.busy() && self.waiting.as_ref().map_or(self.saving_for.as_deref(), |(_, old, _)| old.as_deref()) == id
    }

    pub(super) fn account(&self, harness: &str, value: Option<&str>) -> Option<&AccountChoice> {
        let list = self.accounts.get(harness)?.ok()?;
        match value {
            Some(value) => list.iter().find(|a| a.value.trim_end_matches('/') == value.trim_end_matches('/')),
            None => list.iter().find(|a| a.default),
        }
    }

    /// As contas de um harness ainda sem lista: `Some(None)` lendo, `Some(Some(erro))` quando a leitura falhou.
    fn accounts_unread(&self, harness: &str) -> Option<Option<&String>> {
        let Some(read) = self.accounts.get(harness) else { return Some(None) };
        match &read.value {
            Some(Ok(_)) => None,
            Some(Err(error)) if !read.loading => Some(Some(error)),
            _ => Some(None),
        }
    }

    fn models(&self, harness: &str, account: Option<&str>) -> Option<&Vec<ModelChoice>> {
        let of = |account: Option<String>| self.models.get(&(harness.to_owned(), account)).and_then(Remote::ok).filter(|list| !list.is_empty());
        account.and_then(|account| of(Some(account.to_owned()))).or_else(|| of(None))
    }

    fn model(&self, entry: &CompetitorEntry) -> Option<&ModelChoice> {
        self.models(&entry.harness, entry.account.as_deref())?.iter().find(|m| m.value == entry.model)
    }

    pub(super) fn model_label(&self, entry: &CompetitorEntry) -> String {
        if let Some(model) = self.model(entry) { return model.label.clone(); }
        if entry.name.trim().is_empty() { entry.model.clone() } else { strip_effort(&short_name(entry.name.trim())) }
    }

    fn quota(&self, account: &AccountChoice) -> Option<&QuotaLine> { quota_of(self.quotas.ok()?, account.quota.as_deref()?) }

    /// Conta sem saldo agora: `Some` com a volta, quando ela é conhecida.
    fn empty(&self, account: &AccountChoice, now: f64) -> Option<Option<f64>> { exhausted(self.quota(account)?, now) }

    pub(super) fn entry_empty(&self, entry: &CompetitorEntry, now: f64) -> bool {
        entry.engine.is_none() && self.account(&entry.harness, entry.account.as_deref()).is_some_and(|a| self.empty(a, now).is_some())
    }

    /// O corpo do `competitors/variant`; `hint` é quanto os outros cartões pensam, para o agente novo nascer igual.
    pub(super) fn variant_body(&self, entry: Option<&CompetitorEntry>, change: &Change, hint: Option<&str>) -> Option<Value> {
        let (harness, model, model_label, account, effort, from) = match change {
            Change::Model(harness, model) => {
                // Motor de fora só vale com o modelo dele: trocar o modelo larga o motor.
                let same = entry.filter(|e| &e.harness == harness && e.engine.is_none());
                let levels = effort_options(harness, Some(model));
                let effort = entry.and_then(|e| e.effort.clone()).or_else(|| hint.map(str::to_owned)).filter(|e| levels.contains(e));
                (harness.clone(), model.value.clone(), model.label.clone(), same.and_then(|e| e.account.clone()), effort, same.map(|e| e.id.clone()))
            }
            Change::Account(account) => {
                let entry = entry?;
                // A padrão do Codex e do Antigravity é a sem conta.
                let value = (entry.harness == "claude" || !account.default).then(|| account.value.clone());
                (entry.harness.clone(), entry.model.clone(), self.model_label(entry), value, entry.effort.clone(), Some(entry.id.clone()))
            }
            Change::Effort(effort) => {
                let entry = entry?;
                (entry.harness.clone(), entry.model.clone(), self.model_label(entry), entry.account.clone(), effort.clone(), Some(entry.id.clone()))
            }
        };
        let account_label = account.as_deref().and_then(|value| self.account(&harness, Some(value))).map(|a| a.label.clone());
        Some(json!({"harness": harness, "model": model, "model_label": model_label, "effort": effort, "account": account,
            "account_label": account_label, "from": from}))
    }
}

/// O competidor que o servidor devolveu, montado do pedido: o cartão aparece sem esperar a lista ser relida. Com o
/// mesmo modelo, o motor de `old` segue, como no servidor.
fn entry_from(body: &Value, old: Option<&CompetitorEntry>, id: String, name: String) -> CompetitorEntry {
    let text = |key: &str| body[key].as_str().map(str::to_owned);
    let (harness, model) = (text("harness").unwrap_or_default(), text("model").unwrap_or_default());
    let engine = old.filter(|e| body["from"] == e.id.as_str() && e.harness == harness && e.model == model).and_then(|e| e.engine.clone());
    CompetitorEntry { id, name, harness, model, effort: text("effort"), account: text("account"), engine, ..Default::default() }
}

/// O servidor anterior à troca pelo cartão tem a bancada, mas recusa esta rota. O `bench_not_found` dele é outra coisa.
fn swap_failure(error: &crate::api::Failure) -> String {
    if crate::api::route_missing(error) || error.code.as_deref() == Some("not_found") { tr("bench_agent_old_server") } else { failure(error) }
}

fn group_title(text: String) -> Div { div().px(px(8.)).pt(px(8.)).pb(px(4.)).text_size(px(11.5)).text_color(theme::faint()).child(text) }

fn menu_note(text: String) -> Div { div().px(px(8.)).py(px(6.)).text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(text) }

impl Hangar {
    fn bench_agents(&mut self) -> &mut AgentsUi { &mut self.settings_ui.bench.new_run.agents }

    pub(super) fn ensure_bench_agents(&mut self, competitors: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let connection = self.connection;
        if self.bench_agents().search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("bench_agent_search")));
            let changed = cx.subscribe_in(&input, window, |this: &mut Self, input, event: &InputEvent, _, cx| if matches!(event, InputEvent::Change) {
                this.bench_agents().query = input.read(cx).value().trim().to_lowercase();
                cx.notify();
            });
            self.bench_agents().search = Some((input, changed));
        }
        if self.bench_agents().loaded_for != Some(connection) {
            self.bench_agents().loaded_for = Some(connection);
            self.bench_agents().models_asked.clear();
            for (harness, _) in HARNESSES {
                self.load_agent_accounts(harness, cx);
                self.load_agent_models(harness, None, cx);
            }
            self.load_agent_quotas(cx);
        }
        let page = &self.settings_ui.bench.new_run;
        let missing: Vec<(String, AccountChoice)> = competitors.iter().filter_map(|id| page.entry(id)).filter_map(|entry| {
            let account = page.agents.account(&entry.harness, Some(entry.account.as_deref()?))?;
            (!page.agents.models_asked.contains(&(entry.harness.clone(), entry.account.clone()))).then(|| (entry.harness.clone(), AccountChoice {
                value: entry.account.clone().unwrap_or_default(), ..account.clone() }))
        }).collect();
        for (harness, account) in missing { self.load_agent_models(&harness, Some(account), cx); }
    }

    fn load_agent_accounts(&mut self, harness: &'static str, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.bench_agents().accounts.entry(harness.to_owned()).or_default().start();
        self.server_get(vec![accounts_path(harness).into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e)).map(|v| accounts_from(harness, &v));
            this.bench_agents().accounts.entry(harness.to_owned()).or_default().finish(seq, result);
            cx.notify();
        });
    }

    fn load_agent_models(&mut self, harness: &str, account: Option<AccountChoice>, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let key = (harness.to_owned(), account.as_ref().map(|a| a.value.clone()));
        self.bench_agents().models_asked.insert(key.clone());
        let seq = self.bench_agents().models.entry(key.clone()).or_default().start();
        let mut query = vec![("provider".to_owned(), harness.to_owned())];
        if let Some(account) = account { query.push((account.query.0.to_owned(), account.query.1)); }
        self.server_get(vec!["model-options".into()], query, TIMEOUT * 2, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| catalog_models(&v)).map(|models| models.into_iter()
                .filter(|m| m.id != "default")
                .map(|m| ModelChoice { value: m.value(), label: m.label(), efforts: m.efforts.clone() }).collect());
            this.bench_agents().models.entry(key).or_default().finish(seq, result);
            cx.notify();
        });
    }

    fn load_agent_quotas(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.bench_agents().quotas.start();
        self.server_get(vec!["cotas".into()], Vec::new(), TIMEOUT * 2, cx, move |this, result, cx| {
            let result = result.map_err(|e| Hangar::fetch_failure(&e)).and_then(|v| serde_json::from_value(v).map_err(|_| tr("invalid_response")));
            this.bench_agents().quotas.finish(seq, result);
            cx.notify();
        });
    }

    fn toggle_agent_menu(&mut self, slot: Slot, field: Field, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let agents = self.bench_agents();
        if !open && agents.menu_in(slot, field).is_none() { return; }
        agents.menu = open.then_some((slot, field));
        (agents.older_open, agents.query) = (false, String::new());
        if open && field == Field::Model && let Some((input, _)) = &agents.search {
            let input = input.clone();
            input.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
        }
        cx.notify();
    }

    /// Os agentes na tela de uma das escolhas.
    fn bench_competitors(&self, who: AgentsFor) -> Option<Vec<String>> {
        let bench = &self.settings_ui.bench;
        match who {
            AgentsFor::Run => bench.new_run.current(bench.overview.ok()).map(|choice| choice.competitors),
            AgentsFor::Duel => Some(bench.duel_choice().competitors),
            AgentsFor::Request => Some(bench.new_run.current_request(bench.overview.ok()).competitors),
        }
    }

    fn edit_bench_agents(&mut self, who: AgentsFor, change: impl FnOnce(&mut Vec<String>), cx: &mut Context<Self>) {
        let bench = &mut self.settings_ui.bench;
        let Some(seq) = bench.new_run.edit_agents(who, bench.overview.ok(), bench.duel.ready_asks(), change) else { return };
        self.save_bench_choice_later(seq, cx);
    }

    fn change_bench_agent(&mut self, slot: Slot, change: Change, cx: &mut Context<Self>) {
        let page = &mut self.settings_ui.bench.new_run;
        page.agents.menu = None;
        cx.notify();
        if page.agents.busy() { return; }
        let Some(competitors) = self.bench_competitors(slot.who) else { return };
        self.swap_bench_agent(slot.who, competitors.get(slot.at).cloned(), change, cx);
    }

    /// Troca o competidor `old` pelo que a mudança pede; sem ele, acrescenta um agente.
    pub(super) fn swap_bench_agent(&mut self, who: AgentsFor, old: Option<String>, change: Change, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        if self.settings_ui.bench.new_run.unsaved() {
            self.bench_agents().waiting = Some((who, old, change));
            self.save_bench_draft(cx);
            cx.notify();
            return;
        }
        let Some(competitors) = self.bench_competitors(who) else { return };
        // Saiu da tela enquanto a gravação corria (outro aparelho ou a entrada de fora).
        if old.as_ref().is_some_and(|id| !competitors.contains(id)) { return; }
        let page = &mut self.settings_ui.bench.new_run;
        let entry = old.as_ref().and_then(|id| page.entry(id)).cloned();
        let hint = competitors.iter().filter_map(|id| page.entry(id)).find_map(|e| e.effort.clone());
        let Some(body) = page.agents.variant_body(entry.as_ref(), &change, hint.as_deref()) else { return };
        let seq = page.agents.saving.start();
        page.agents.saving_for = old.clone();
        let asked = body.clone();
        self.bench_send(reqwest::Method::POST, &["bench", "competitors", "variant"], Some(body), cx, move |this: &mut Self, result, cx| {
            let made = result.map_err(|e| swap_failure(&e)).and_then(|v| match v["id"].as_str() {
                Some(id) => Ok((id.to_owned(), v["name"].as_str().unwrap_or_default().to_owned())),
                None => Err(tr("invalid_response")),
            });
            let agents = this.bench_agents();
            if !agents.saving.finish(seq, made.as_ref().map(|_| ()).map_err(String::clone)) { return; }
            if let Ok((id, name)) = made {
                let page = &mut this.settings_ui.bench.new_run;
                page.learn(entry_from(&asked, entry.as_ref(), id.clone(), name));
                page.competitors_for = None;
                if this.bench_competitors(who).is_some_and(|shown| shown.contains(&id)) {
                    let text = match who { AgentsFor::Run => "bench_agent_repeated", AgentsFor::Duel => "bench_duel_agent_repeated", AgentsFor::Request => "bench_request_agent_repeated" };
                    if old.as_ref() != Some(&id) { this.settings_ui.bench.toast.show(tr(text), cx); }
                } else {
                    this.edit_bench_agents(who, move |shown| match old {
                        Some(old) => if let Some(known) = shown.iter_mut().find(|known| **known == old) { *known = id },
                        None => if shown.len() < who.max() { shown.push(id) },
                    }, cx);
                }
            }
            cx.notify();
        });
    }

    /// Os cartões e, com menos de quatro, o "Adicionar agente". `env`: o ambiente da comparação, que nem todo agente aceita.
    pub(super) fn bench_agent_cards(&self, who: AgentsFor, competitors: &[String], env: Option<&str>, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.new_run;
        let busy = page.agents.busy();
        let cards = competitors.iter().enumerate().map(|(at, id)| self.bench_agent_card(Slot { who, at }, id, env, cx)).collect::<Vec<_>>();
        let slot = Slot { who, at: competitors.len() };
        let adding = page.agents.busy_with(None);
        let add = (slot.at < who.max()).then(|| {
            let trigger = Button::new("bench-agent-add").ghost().w_full().h(px(254.)).rounded(px(14.)).border_1().border_dashed()
                .border_color(theme::border_strong()).disabled(busy).accessibility_label(tr("bench_agent_add"))
                .child(div().flex().flex_col().items_center().gap(px(8.)).text_size(px(13.5)).text_color(theme::muted())
                    .child(if adding { chrome::Spinner::new("bench-agent-adding", IconName::LoaderCircle, px(20.), theme::muted()).into_any_element() }
                        else { chrome::small_icon(IconName::Plus, 20., theme::muted()).into_any_element() })
                    .child(tr("bench_agent_add")));
            card_box().child(self.agent_popover("bench-agent-add-menu".into(), slot, Field::Model, trigger, cx))
        });
        let row = || div().flex().flex_wrap().items_stretch().gap(px(CARD_GAP));
        // No duelo são quatro vagas, em duplas: onde não cabem as quatro lado a lado, duas e duas, nunca três e uma.
        let cards = if who == AgentsFor::Duel {
            let mut cards = cards.into_iter().chain(add).map(|card| card.max_w_full());
            row().children(std::iter::from_fn(|| { let pair: Vec<Div> = cards.by_ref().take(2).collect(); (!pair.is_empty()).then_some(pair) })
                .map(|pair| {
                    // Sozinho na dupla, o cartão tomaria a largura dos dois.
                    let filler = (pair.len() == 1).then(|| card_box().max_w_full());
                    row().flex_basis(px(2. * CARD_MIN_WIDTH + CARD_GAP)).flex_grow(1.).min_w_0().children(pair).children(filler)
                }))
        } else { row().children(cards).children(add) };
        div().flex().flex_col().gap(px(10.))
            .child(cards)
            .children(self.bench_agent_troubles(competitors, cx))
    }

    /// Os agentes em fichas: o menu de cada uma troca o modelo, a conta e quanto ele pensa, e tira o agente.
    pub(super) fn bench_agent_chips(&self, competitors: &[String], cx: &mut Context<Self>) -> Div {
        let who = AgentsFor::Request;
        let agents = &self.settings_ui.bench.new_run.agents;
        let (busy, adding) = (agents.busy(), agents.busy_with(None));
        let chips = competitors.iter().enumerate().map(|(at, id)| self.bench_agent_chip(Slot { who, at }, id, cx)).collect::<Vec<_>>();
        let slot = Slot { who, at: competitors.len() };
        let add = (slot.at < who.max()).then(|| {
            let trigger = chip("bench-chip-add".into(), busy).border_dashed().px(px(13.)).accessibility_label(tr("bench_agent_add"))
                .child(div().flex().items_center().gap(px(8.)).text_size(px(14.)).text_color(theme::muted())
                    .child(if adding { chrome::Spinner::new("bench-chip-adding", IconName::LoaderCircle, px(15.), theme::muted()).into_any_element() }
                        else { chrome::small_icon(IconName::Plus, 15., theme::muted()).into_any_element() })
                    .child(tr("bench_request_agent")));
            self.agent_popover("bench-chip-add-menu".into(), slot, Field::Model, trigger, cx)
        });
        div().flex().flex_col().gap(px(10.))
            .child(div().flex().flex_wrap().gap(px(8.)).children(chips).children(add))
            .children(self.bench_agent_troubles(competitors, cx))
    }

    fn bench_agent_chip(&self, slot: Slot, id: &str, cx: &mut Context<Self>) -> Popover {
        let at = slot.at;
        let page = &self.settings_ui.bench.new_run;
        let agents = &page.agents;
        let entry = page.entry(id);
        let now = chrono::Utc::now().timestamp() as f64;
        let empty = entry.is_some_and(|entry| agents.entry_empty(entry, now));
        let name = entry.map_or_else(|| tr(if page.gone(id) { "bench_request_agent_gone" } else { "loading" }), |entry| agents.model_label(entry));
        let sub = match entry {
            Some(_) if empty => tr("bench_balance_empty"),
            Some(entry) => format!("{} · {}", self.agent_account_label(entry), agent_effort_text(entry)),
            None => String::new(),
        };
        let trigger = chip(SharedString::from(format!("bench-chip-{at}")), agents.busy()).pl(px(7.)).pr(px(11.)).accessibility_label(fill("bench_request_swap", &[("name", &name)]))
            .child(div().flex().items_center().gap(px(8.))
                .child(chrome::provider_glyph(entry.map_or("", |entry| entry.harness.as_str()), 22.))
                .child(div().min_w_0().max_w(px(230.)).flex().flex_col().items_start()
                    .child(div().max_w_full().truncate().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name))
                    .when(!sub.is_empty(), |el| el.child(div().max_w_full().truncate().text_size(px(11.5)).line_height(px(15.))
                        .text_color(if empty { theme::danger_text() } else { theme::faint() }).child(sub))))
                .child(if agents.busy_with(Some(id)) { chrome::Spinner::new(SharedString::from(format!("bench-chip-{at}-saving")), IconName::LoaderCircle, px(13.), theme::muted()).into_any_element() }
                    else { chrome::small_icon(IconName::ChevronDown, 13., theme::faint()).into_any_element() }));
        self.agent_popover(SharedString::from(format!("bench-chip-{at}-menu")), slot, Field::All, trigger, cx)
    }

    /// Sem a lista não dá para dizer qual conta é: nem o caminho dela nem "conta padrão".
    fn agent_account_label(&self, entry: &CompetitorEntry) -> String {
        let agents = &self.settings_ui.bench.new_run.agents;
        match agents.accounts_unread(&entry.harness) {
            Some(None) => tr("loading"),
            Some(Some(_)) => tr("bench_agent_account_unread"),
            None => agents.account(&entry.harness, entry.account.as_deref()).map(|a| a.label.clone()).or_else(|| entry.account.clone())
                .unwrap_or_else(|| tr("bench_agent_default_account")),
        }
    }

    /// A troca que falhou e as contas ou o saldo que não se leram.
    fn bench_agent_troubles(&self, competitors: &[String], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let page = &self.settings_ui.bench.new_run;
        let failed = page.agents.saving.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.agents.busy()).cloned();
        let quotas = page.agents.quotas.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.agents.quotas.loading).cloned();
        let mut unread: Vec<String> = HARNESSES.iter()
            .filter(|(harness, _)| competitors.iter().filter_map(|id| page.entry(id)).any(|entry| entry.harness == *harness))
            .filter_map(|(harness, _)| page.agents.accounts_unread(harness).flatten())
            .map(|e| tr("bench_agent_accounts_failed").replace("{erro}", e)).collect();
        unread.extend(quotas.map(|e| tr("bench_agent_quotas_failed").replace("{erro}", &e)));
        let retry = (!unread.is_empty()).then(|| div().flex().child(self.bench_retry("bench-retry-agents", cx)).into_any_element());
        failed.map(|e| settings_alert_banner(theme::Alert::Danger, tr("bench_agent_failed").replace("{erro}", &e)).into_any_element()).into_iter()
            .chain(unread.into_iter().map(|text| div().text_size(px(12.)).text_color(theme::warning_text()).whitespace_normal().child(text).into_any_element()))
            .chain(retry).collect()
    }

    fn agent_popover(&self, id: SharedString, slot: Slot, field: Field, trigger: Button, cx: &mut Context<Self>) -> Popover {
        let view = cx.entity();
        Popover::new(id).anchor(Anchor::TopLeft).open(self.settings_ui.bench.new_run.agents.menu_in(slot, field).is_some())
            .bg(transparent_black()).shadow(Vec::new()).p_0()
            .on_open_change({ let view = view.clone(); move |open, window, cx| view.update(cx, |this, cx| this.toggle_agent_menu(slot, field, *open, window, cx)) })
            .trigger(trigger)
            .content(move |_, _, cx| view.update(cx, |this, cx| {
                let shown = this.bench_agents().menu_in(slot, field).unwrap_or(field);
                this.render_agent_menu(slot, shown, cx)
            }))
    }

    fn agent_box(&self, slot: Slot, field: Field, title: String, value: String, side: Option<(String, Hsla)>, disabled: bool, cx: &mut Context<Self>) -> Popover {
        let key = match field { Field::All => "all", Field::Model => "model", Field::Account => "account", Field::Effort => "effort" };
        let at = slot.at;
        let trigger = Button::new(SharedString::from(format!("bench-agent-{at}-{key}"))).ghost().border_1().border_color(theme::border_strong()).bg(theme::inset()).w_full().h_auto().px(px(11.)).py(px(8.)).rounded(px(10.))
            .disabled(disabled).accessibility_label(format!("{title}: {value}"))
            .child(div().w_full().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(2.))
                    .child(div().text_size(px(11.5)).text_color(theme::faint()).child(title))
                    .child(div().w_full().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(value)))
                .children(side.map(|(text, color)| div().flex_shrink_0().text_size(px(12.)).text_color(color).child(text)))
                .child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())));
        self.agent_popover(SharedString::from(format!("bench-agent-{at}-{key}-menu")), slot, field, trigger, cx)
    }

    fn bench_agent_card(&self, slot: Slot, id: &str, env: Option<&str>, cx: &mut Context<Self>) -> Div {
        let Slot { who, at } = slot;
        let page = &self.settings_ui.bench.new_run;
        let agents = &page.agents;
        let busy = agents.busy();
        let own = agents.busy_with(Some(id));
        let entry = page.entry(id).cloned();
        let now = chrono::Utc::now().timestamp() as f64;
        let harness = entry.as_ref().map(|e| e.harness.clone()).unwrap_or_default();
        let sub = entry.as_ref().map(|e| [Some(harness_label(&e.harness).to_owned()), e.engine.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · "))
            .unwrap_or_else(|| tr(if page.gone(id) { "bench_agent_gone" } else { "loading" }));
        let gone = id.to_owned();
        let title = tr("bench_agent_title").replace("{n}", &(at + 1).to_string());
        let head = div().flex().items_center().gap(px(10.))
            .child(chrome::provider_glyph(&harness, 30.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title.clone()))
                .child(div().truncate().text_size(px(12.)).text_color(theme::muted()).child(sub)))
            .when(own, |el| el.child(chrome::Spinner::new(SharedString::from(format!("bench-agent-{at}-saving")), IconName::LoaderCircle, px(15.), theme::muted())))
            // No duelo são sempre quatro: o agente se troca, não sai.
            .when(who == AgentsFor::Run, |el| el.child(Button::new(SharedString::from(format!("bench-agent-{at}-remove"))).ghost().size(px(26.)).disabled(busy)
                .icon(chrome::small_icon(IconName::X, 14., theme::muted())).accessibility_label(tr("bench_agent_remove").replace("{nome}", &title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let gone = gone.clone();
                    this.edit_bench_agents(who, move |shown| shown.retain(|known| *known != gone), cx);
                }))));
        let card = card_box().gap(px(8.)).p(px(14.)).rounded(px(14.)).border_1().border_color(theme::settings_card_border())
            .bg(theme::settings_card()).child(head.mb(px(4.)));
        let Some(entry) = entry else { return card };
        let account = agents.account(&entry.harness, entry.account.as_deref());
        let empty = agents.entry_empty(&entry, now);
        let account_label = self.agent_account_label(&entry);
        let side = if empty { Some((tr("bench_balance_empty"), theme::danger_text())) } else {
            account.and_then(|a| agents.quota(a)).and_then(|q| q.week(now).map(|(pct, _)| pct).or_else(|| q.used(now)))
                .map(|pct| (tr("bench_agent_used").replace("{n}", &pct.round().to_string()), theme::muted()))
        };
        let levels = effort_options(&entry.harness, agents.model(&entry));
        let effort = agent_effort_text(&entry);
        let fits = entry.envs.is_empty() || env.is_none_or(|env| entry.envs.iter().any(|known| known == env));
        card.child(self.agent_box(slot, Field::Model, tr("bench_agent_model"), agents.model_label(&entry), None, busy, cx))
            .child(self.agent_box(slot, Field::Account, tr("bench_agent_account"), account_label, side, busy, cx))
            .when(!levels.is_empty() || entry.effort.is_some(), |el| el.child(self.agent_box(slot, Field::Effort, tr("bench_agent_effort"), effort, None, busy, cx)))
            .when(empty, |el| el.child(div().text_size(px(12.)).text_color(theme::danger_text()).whitespace_normal().child(tr("bench_agent_empty"))))
            .when(!fits, |el| el.child(div().text_size(px(12.)).text_color(theme::warning_text()).whitespace_normal().child(tr("bench_agent_env"))))
    }

    fn render_agent_menu(&mut self, slot: Slot, field: Field, cx: &mut Context<Self>) -> AnyElement {
        let id = self.bench_competitors(slot.who).and_then(|shown| shown.get(slot.at).cloned());
        let entry = id.as_ref().and_then(|id| self.settings_ui.bench.new_run.entry(id).cloned());
        let list = div().id("bench-agent-menu").w(px(MENU_WIDTH)).max_h(px(380.)).overflow_y_scroll().p(px(6.)).flex().flex_col().gap(px(1.));
        let list = match (field, entry) {
            (Field::All, entry) => self.agent_field_rows(list, slot, id.as_deref(), entry.as_ref(), cx),
            (Field::Model, entry) => self.agent_model_rows(list, slot, entry.as_ref(), cx),
            (Field::Account, Some(entry)) => self.agent_account_rows(list, slot, &entry, cx),
            (Field::Effort, Some(entry)) => self.agent_effort_rows(list, slot, &entry, cx),
            _ => list,
        };
        chrome::popover(list.into_any_element(), false)
    }

    /// O que dá para trocar num agente; cada linha abre a lista dela no lugar desta.
    fn agent_field_rows(&self, list: Stateful<Div>, slot: Slot, id: Option<&str>, entry: Option<&CompetitorEntry>, cx: &mut Context<Self>) -> Stateful<Div> {
        let agents = &self.settings_ui.bench.new_run.agents;
        let mut fields = vec![(Field::Model, "bench-chip-model", "bench_agent_model", entry.map(|e| agents.model_label(e)).unwrap_or_default())];
        if let Some(entry) = entry {
            fields.push((Field::Account, "bench-chip-account", "bench_agent_account", self.agent_account_label(entry)));
            if entry.effort.is_some() || !effort_options(&entry.harness, agents.model(entry)).is_empty() { fields.push((Field::Effort, "bench-chip-effort", "bench_agent_effort", agent_effort_text(entry))); }
        }
        let count = self.bench_competitors(slot.who).map_or(0, |shown| shown.len());
        let remove = id.filter(|_| count > bench_request::MIN_AGENTS).map(|id| {
            let gone = id.to_owned();
            menu_row_marked("bench-chip-remove", false, Some(chrome::small_icon(IconName::X, 14., theme::danger_text()).into_any_element()), tr("bench_request_remove"), String::new(), None)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let gone = gone.clone();
                    this.bench_agents().menu = None;
                    this.edit_bench_agents(slot.who, move |shown| shown.retain(|known| *known != gone), cx);
                }))
        });
        let rows: Vec<Button> = fields.into_iter().map(|(field, id, title, value)| menu_row_marked(id, false, None, tr(title), value, None)
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_agent_menu(slot, field, true, window, cx)))).collect();
        list.children(rows).children(remove)
    }

    fn agent_model_rows(&self, mut list: Stateful<Div>, slot: Slot, entry: Option<&CompetitorEntry>, cx: &mut Context<Self>) -> Stateful<Div> {
        let page = &self.settings_ui.bench.new_run;
        let agents = &page.agents;
        list = list.children(agents.search.as_ref().map(|(input, _)| div().pb(px(4.)).child(Input::new(input).aria_label(tr("bench_agent_search")))));
        let used: Vec<String> = page.competitors.ok().map(|l| l.competitors.iter().map(|c| c.model.clone()).collect()).unwrap_or_default();
        let (mut found, mut told) = (false, false);
        for (harness, name) in HARNESSES {
            let account = entry.filter(|e| e.harness == harness).and_then(|e| e.account.as_deref());
            let read = agents.models.get(&(harness.to_owned(), None));
            let Some(models) = agents.models(harness, account) else {
                // Harness que não está na máquina não traz modelos: só aparece quando a leitura falhou ou ainda corre.
                let text = match read.map(|r| (&r.value, r.loading)) {
                    Some((_, true)) | None => tr("loading"),
                    Some((Some(Err(error)), _)) => tr("bench_agent_models_failed").replace("{erro}", error),
                    _ => continue,
                };
                told = true;
                if agents.query.is_empty() { list = list.child(group_title(tr("bench_agent_runs_on").replace("{nome}", name))).child(menu_note(text)); }
                continue;
            };
            let (now, before) = if agents.query.is_empty() { split_models(models, &used) } else {
                (models.iter().filter(|m| wanted(&agents.query, &m.label, name)).cloned().collect(), Vec::new())
            };
            if now.is_empty() && before.is_empty() { continue; }
            found = true;
            list = list.child(group_title(tr("bench_agent_runs_on").replace("{nome}", name)));
            let row = |model: ModelChoice, cx: &mut Context<Self>| {
                let on = entry.is_some_and(|e| e.harness == harness && e.model == model.value);
                menu_row_marked(SharedString::from(format!("bench-model-{harness}-{}", model.value)), on, Some(chrome::provider_glyph(harness, 20.).into_any_element()),
                    model.label.clone(), String::new(), None)
                    .on_click(cx.listener(move |this, _, _, cx| this.change_bench_agent(slot, Change::Model(harness.to_owned(), model.clone()), cx)))
            };
            for model in now { list = list.child(row(model, cx)); }
            if before.is_empty() { continue; }
            let open = agents.older_open;
            list = list.child(Press::new(SharedString::from(format!("bench-models-older-{harness}"))).w_full().flex().items_center().gap(px(8.)).px(px(8.)).py(px(7.))
                .rounded(px(7.)).cursor_pointer().text_size(px(13.)).text_color(theme::muted()).hover(|s| s.bg(theme::hover())).focus_visible(|s| s.bg(theme::hover()))
                .child(div().flex_1().child(tr("bench_agent_models_older").replace("{n}", &before.len().to_string())))
                .child(chrome::small_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }, 14., theme::muted()))
                .on_click(cx.listener(|this, _, _, cx| { let agents = this.bench_agents(); agents.older_open = !agents.older_open; cx.notify(); })));
            if open { for model in before { list = list.child(row(model, cx)); } }
        }
        list.when(!found && !agents.query.is_empty(), |el| el.child(menu_note(tr("bench_agent_models_none"))))
            .when(!found && !told && agents.query.is_empty(), |el| el.child(menu_note(tr("claude_provider_no_models"))))
    }

    fn agent_account_rows(&self, list: Stateful<Div>, slot: Slot, entry: &CompetitorEntry, cx: &mut Context<Self>) -> Stateful<Div> {
        let agents = &self.settings_ui.bench.new_run.agents;
        let now = chrono::Utc::now().timestamp() as f64;
        let list = list.child(group_title(tr("bench_agent_accounts_of").replace("{nome}", harness_label(&entry.harness))));
        let accounts = match agents.accounts.get(&entry.harness).map(|r| (&r.value, r.loading)) {
            Some((Some(Ok(accounts)), _)) => accounts,
            Some((Some(Err(error)), false)) => return list.child(menu_note(tr("bench_agent_accounts_failed").replace("{erro}", error))),
            _ => return list.child(menu_note(tr("loading"))),
        };
        if accounts.is_empty() { return list.child(menu_note(tr("new_chat_no_accounts"))); }
        let current = agents.account(&entry.harness, entry.account.as_deref()).map(|a| a.value.clone());
        list.children(accounts.iter().map(|account| {
            let (text, pct, empty) = match (agents.empty(account, now), agents.quota(account).and_then(|q| q.week(now))) {
                (Some(back), _) => (match back {
                    Some(ts) => fill("bench_agent_account_back", &[("quando", &short_date(ts, now))]),
                    None => tr("bench_balance_empty"),
                }, 100., true),
                (None, Some((pct, reset))) => {
                    let used = tr("bench_agent_week_used").replace("{n}", &pct.round().to_string());
                    (match reset { Some(ts) => format!("{used} · {}", tr("bench_week_renews").replace("{quando}", &short_date(ts, now))), None => used }, pct, false)
                }
                _ => (tr("bench_week_unread"), 0., false),
            };
            let color = if empty { theme::danger_text() } else { theme::accent() };
            let below = div().w_full().flex().flex_col().gap(px(4.))
                .child(div().text_size(px(11.5)).text_color(if empty { theme::danger_text() } else { theme::muted() }).child(text))
                .child(thin_bar(pct, None, color).h(px(4.)));
            let chosen = account.clone();
            menu_row_marked(SharedString::from(format!("bench-account-{}", account.value)), current.as_ref() == Some(&account.value),
                Some(chrome::provider_glyph(&entry.harness, 20.).into_any_element()), account.label.clone(), String::new(), Some(below.into_any_element()))
                .on_click(cx.listener(move |this, _, _, cx| this.change_bench_agent(slot, Change::Account(chosen.clone()), cx)))
        }))
    }

    fn agent_effort_rows(&self, list: Stateful<Div>, slot: Slot, entry: &CompetitorEntry, cx: &mut Context<Self>) -> Stateful<Div> {
        let levels = effort_options(&entry.harness, self.settings_ui.bench.new_run.agents.model(entry));
        let options = std::iter::once(None).chain(levels.into_iter().map(Some));
        list.children(options.map(|level| {
            let label = level.as_deref().map_or_else(|| tr("bench_agent_effort_default"), |l| capitalized(&effort_label(l)));
            let hint = level.as_deref().map(|l| div().text_size(px(11.5)).text_color(theme::muted()).child(tr(&format!("bench_effort_hint_{l}"))).into_any_element());
            menu_row_marked(SharedString::from(format!("bench-effort-{}", level.as_deref().unwrap_or("default"))), entry.effort == level, None, label, String::new(), hint)
                .on_click(cx.listener(move |this, _, _, cx| this.change_bench_agent(slot, Change::Effort(level.clone()), cx)))
        }))
    }
}

fn agent_effort_text(entry: &CompetitorEntry) -> String { entry.effort.as_deref().map_or_else(|| tr("bench_agent_effort_default"), |e| capitalized(&effort_label(e))) }

/// A ficha de um agente, sem o conteúdo.
fn chip(id: SharedString, disabled: bool) -> Button {
    Button::new(id).ghost().h_auto().min_h(px(40.)).py(px(6.)).rounded(px(11.)).border_1().border_color(theme::border_strong()).bg(theme::settings_card()).disabled(disabled)
}

/// A caixa de um cartão: encolhe até caberem três lado a lado antes de passar para a linha de baixo.
fn card_box() -> Div { div().flex_1().min_w(px(CARD_MIN_WIDTH)).max_w(px(CARD_WIDTH)).flex().flex_col() }

#[cfg(test)]
mod tests {
    use super::{AccountChoice, AgentsUi, Change, ModelChoice, accounts_from, effort_options, entry_from, split_models, swap_failure};
    use crate::api::bench::CompetitorEntry;
    use serde_json::json;

    fn model(value: &str, label: &str, efforts: &[&str]) -> ModelChoice {
        ModelChoice { value: value.into(), label: label.into(), efforts: efforts.iter().map(|e| (*e).to_owned()).collect() }
    }

    #[test]
    fn the_accounts_come_from_the_lists_the_new_session_uses() {
        let claude = accounts_from("claude", &json!([{"path": "/h/.claude-b", "label": "trabalho", "active": false}, {"path": ""}]));
        assert_eq!(claude, [AccountChoice { value: "/h/.claude-b".into(), label: "trabalho".into(), default: false, query: ("config_dir", "/h/.claude-b".into()),
            quota: Some("claude:/h/.claude-b".into()) }]);
        let codex = accounts_from("codex", &json!([{"id": "outra", "name": "Outra", "is_default": false, "credential_id": "codex:/h/x"}]));
        assert_eq!((codex[0].value.as_str(), codex[0].query.0, codex[0].quota.as_deref()), ("outra", "codex_account", Some("codex:/h/x")));
        let agy = accounts_from("antigravity", &json!({"instalado": true, "contas": [{"id": "default", "padrao": true, "pasta": "/h/.gemini", "credencial": "antigravity:/h/.gemini"},
            {"id": "extra", "padrao": false, "pasta": "/h/.gemini-extra", "credencial": "antigravity:/h/.gemini-extra"}]}));
        assert_eq!((agy[0].default, agy[1].default, agy[1].value.as_str(), agy[1].quota.as_deref()), (true, false, "/h/.gemini-extra", Some("antigravity:/h/.gemini-extra")));
    }

    /// "Sem saldo" vale só pela cota lida da conta em que o agente vai abrir.
    #[test]
    fn only_a_read_quota_says_the_account_is_empty() {
        let mut agents = AgentsUi::default();
        let entry = CompetitorEntry { harness: "claude".into(), account: Some("/h/.claude-b".into()), ..Default::default() };
        assert!(!agents.entry_empty(&entry, 0.));
        agents.accounts.entry("claude".into()).or_default().set(Ok(accounts_from("claude", &json!([{"path": "/h/.claude-b", "label": "b"}]))));
        for (state, pct, empty) in [("lida", 100., true), ("lida", 40., false), ("expirada", 100., false)] {
            agents.quotas.set(Ok(serde_json::from_value(json!([{"id": "claude:/h/.claude-b", "estado": state, "janelas": [{"rotulo": "7d", "pct": pct, "reset_ts": 900.}]}])).unwrap()));
            assert_eq!(agents.entry_empty(&entry, 0.), empty, "{state} {pct}");
        }
    }

    #[test]
    fn a_server_without_the_swap_route_asks_for_the_update() {
        let refused = |status: u16, code: &str| crate::api::Failure { status: Some(status), code: Some(code.into()), ..crate::api::Failure::local("método não aceito nesta rota") };
        let old = crate::i18n::tr("bench_agent_old_server");
        assert_eq!((swap_failure(&refused(405, "method_not_allowed")), swap_failure(&refused(404, "not_found"))), (old.clone(), old.clone()));
        assert_ne!(swap_failure(&refused(409, "bench_competitor_exists")), old);
    }

    #[test]
    fn the_efforts_are_the_model_ones_the_server_accepts() {
        assert_eq!(effort_options("codex", Some(&model("m", "M", &["minimal", "high", "low"]))), ["low", "high"]);
        assert_eq!(effort_options("claude", None), ["low", "medium", "high", "xhigh", "max"]);
        assert!(effort_options("antigravity", None).is_empty(), "o esforço do Antigravity mora no modelo");
    }

    #[test]
    fn older_versions_go_apart_unless_the_bench_already_uses_them() {
        let list = [model("o6", "Opus 5.6", &[]), model("o5", "Opus 5.5", &[]), model("o4", "Opus 4.10", &[]), model("s", "Sonnet 5.6", &[]), model("g", "GPT-6.2-Sol", &[])];
        let (now, before) = split_models(&list, &["o5".to_owned()]);
        let values = |list: &[ModelChoice]| list.iter().map(|m| m.value.clone()).collect::<Vec<_>>();
        assert_eq!((values(&now), values(&before)), (vec!["o6".to_owned(), "o5".into(), "s".into(), "g".into()], vec!["o4".to_owned()]));
    }

    /// Trocar o modelo no mesmo harness mantém a conta; noutro harness a conta e o competidor de origem não vão.
    #[test]
    fn another_model_keeps_what_still_applies() {
        let agents = AgentsUi::default();
        let entry = CompetitorEntry { id: "c1".into(), harness: "claude".into(), model: "o6".into(), effort: Some("max".into()), account: Some("/h/b".into()), ..Default::default() };
        let same = agents.variant_body(Some(&entry), &Change::Model("claude".into(), model("s", "Sonnet 5.6", &["high"])), None).unwrap();
        assert_eq!((&same["account"], &same["effort"], &same["from"]), (&json!("/h/b"), &json!(null), &json!("c1")), "nível que o modelo não tem cai");
        let other = agents.variant_body(Some(&entry), &Change::Model("codex".into(), model("g", "GPT", &["max"])), None).unwrap();
        assert_eq!((&other["account"], &other["effort"], &other["from"]), (&json!(null), &json!("max"), &json!(null)));
        let new = agents.variant_body(None, &Change::Model("codex".into(), model("g", "GPT", &["high"])), Some("high")).unwrap();
        assert_eq!((&new["effort"], &new["model_label"]), (&json!("high"), &json!("GPT")), "o novo nasce pensando como os outros");
        assert!(agents.variant_body(None, &Change::Effort(None), None).is_none());
    }

    /// O motor segue na troca de esforço, como o servidor grava, e cai com outro modelo.
    #[test]
    fn the_new_card_keeps_the_engine_only_with_the_same_model() {
        let agents = AgentsUi::default();
        let old = CompetitorEntry { id: "c1".into(), harness: "claude".into(), model: "o6".into(), engine: Some("motor".into()), ..Default::default() };
        let made = |change: Change| entry_from(&agents.variant_body(Some(&old), &change, None).unwrap(), Some(&old), "c2".into(), "C2".into()).engine;
        assert_eq!(made(Change::Effort(Some("high".into()))).as_deref(), Some("motor"));
        assert_eq!(made(Change::Model("claude".into(), model("s", "Sonnet 5.6", &["high"]))), None);
    }
}
