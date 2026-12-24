//! Aba Nova comparação: quem compete, em quais tarefas e, recolhido, o resto. Ao lado, quanto demora e se o saldo das
//! contas dá. As escolhas moram no rascunho do servidor, gravado pouco depois de cada mudança e relido ao abrir; o
//! Começar manda o `request_id` desse rascunho, e dois cliques ou dois aparelhos dão uma comparação só.
use super::*;
use super::super::page_kit::{seg, seg_option};
use super::agents::{AgentsFor, AgentsUi, MAX_AGENTS, harness_label};
use super::result::{bench_card, fill, tasks, usd};
use crate::api::bench::{CompetitorEntry, CompetitorList, Draft, Estimate, EstimateAccount, EstimateCompetitor, NewRunChoice, Overview, Suite};
use crate::api::bench_duel::{Ask, DuelChoice};
use crate::api::bench_request::{self, RequestChoice};
use gpui_kit::component::checkbox::Checkbox;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

const SAVE_AFTER: Duration = Duration::from_millis(600);
const ESTIMATE_AFTER: Duration = Duration::from_millis(400);
const ENVS: [&str; 3] = ["clean", "user_no_memory", "user"];
pub(super) const DEFAULT_ENV: &str = "user_no_memory";
/// Cada competidor trabalha ao mesmo tempo, até este limite de sessões abertas na máquina.
const MAX_PARALLEL: usize = 4;
/// Previsão de uso da conta a partir da qual o saldo pode acabar no meio.
const TIGHT: f64 = 95.;
pub(super) const ASIDE_WIDTH: f32 = 312.;
/// Quantos pedidos prontos o Novo duelo traz marcados.
const DEFAULT_ASKS: usize = 5;

/// Uma das escolhas do rascunho: a da tela (sem mudança daqui, a do servidor) e se falta gravá-la.
#[derive(Default)]
struct Pending<T> { value: Option<T>, dirty: bool }

impl<T: Clone + Serialize> Pending<T> {
    fn receive(&mut self, stored: &Option<T>) { if !self.dirty { self.value = stored.clone(); } }

    fn set(&mut self, value: T) { *self = Self { value: Some(value), dirty: true }; }

    fn write(&self, key: &str, body: &mut Value) { if self.dirty { body[key] = json!(self.value); } }
}

/// O estado da aba; o que vale está no servidor, aqui fica a cópia da tela e as esperas.
#[derive(Default)]
pub(in crate::app) struct NewRunUi {
    pub(super) draft: Remote<Draft>,
    draft_for: Option<u64>,
    choice: Pending<NewRunChoice>,
    /// A escolha do Novo duelo mora no mesmo rascunho: uma gravação só, sem uma aba dar conflito na outra.
    duel: Pending<DuelChoice>,
    /// E a do "Fazer um pedido" também.
    request: Pending<RequestChoice>,
    save_seq: u64,
    saving: bool,
    /// A última gravação falhou; a escolha continua na tela e vai na próxima mudança.
    save_error: Option<String>,
    pub(super) competitors: Remote<CompetitorList>,
    pub(super) competitors_for: Option<(u64, String)>,
    estimate: Remote<Estimate>,
    estimate_for: Option<(u64, Value)>,
    /// O corpo da escolha que a estimativa mostrada respondeu: só com ele o Começar copia o teto.
    estimated: Option<Value>,
    estimate_wait: u64,
    start: Remote<()>,
    pub(super) agents: AgentsUi,
    /// Os competidores que o servidor acabou de criar, até a lista dele ser relida.
    learned: Vec<CompetitorEntry>,
    more_open: bool,
    cost_open: bool,
    /// A pasta escrita para cada repositório que o servidor não achou, e o campo dela.
    clones: BTreeMap<String, String>,
    clone_inputs: BTreeMap<String, (Entity<InputState>, Subscription)>,
}

/// A última rodada da suíte, a mais nova primeiro na lista.
fn last_run<'a>(overview: Option<&'a Overview>, suite: &str) -> Option<&'a crate::api::bench::RunSummary> {
    overview?.runs.iter().find(|run| run.suite_path == suite)
}

/// O ambiente da última comparação do conjunto.
pub(super) fn last_env(overview: Option<&Overview>, suite: &str) -> Option<String> {
    last_run(overview, suite).map(|run| run.env.clone()).filter(|env| ENVS.contains(&env.as_str()))
}

/// Sem rascunho: a suíte da última rodada (ou a primeira), com os competidores e o ambiente dela.
fn default_choice(overview: &Overview) -> Option<NewRunChoice> {
    let suite = overview.runs.first().map(|run| run.suite_path.clone()).filter(|path| overview.suites.iter().any(|s| &s.path == path))
        .or_else(|| overview.suites.first().map(|s| s.path.clone()))?;
    let competitors = last_run(Some(overview), &suite).map(|run| run.competitors.iter().map(|c| c.id.clone()).collect()).unwrap_or_default();
    Some(NewRunChoice { suite, category: "all".into(), competitors, env: String::new(), repeat: 1, holdout: false, cases: Vec::new() })
}

fn complete(mut choice: NewRunChoice, overview: Option<&Overview>) -> NewRunChoice {
    if !ENVS.contains(&choice.env.as_str()) { choice.env = last_env(overview, &choice.suite).unwrap_or_else(|| DEFAULT_ENV.to_owned()); }
    if !matches!(choice.category.as_str(), "all" | "back" | "front") { choice.category = "all".into(); }
    if choice.repeat == 0 { choice.repeat = 1; }
    choice
}

fn parallel(choice: &NewRunChoice) -> usize { choice.competitors.len().clamp(1, MAX_PARALLEL) }

/// O corpo da estimativa; o do começo é ele mais o `request_id`, o teto e a licença para o que não tem base.
pub(super) fn estimate_body(choice: &NewRunChoice) -> Option<Value> {
    if choice.suite.is_empty() || choice.competitors.is_empty() { return None; }
    let mut body = json!({"suite": choice.suite, "competitors": choice.competitors, "env": choice.env, "repeat": choice.repeat.max(1),
        "parallel": parallel(choice), "holdout": choice.holdout});
    if choice.category != "all" { body["category"] = json!(choice.category); }
    if !choice.cases.is_empty() { body["cases"] = json!(choice.cases); }
    Some(body)
}

/// O que uma entrada de fora da aba (detalhe, Resultado, Casos, Escrever caso) põe na Nova rodada. Só preenche: quem
/// começa é a pessoa, no Começar.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Prefill {
    pub suite: String,
    pub cases: Vec<String>,
    /// Sem lista, ficam os competidores já marcados.
    pub competitors: Option<Vec<String>>,
    /// O ambiente da rodada de origem, para repetir nas mesmas condições.
    pub env: Option<String>,
}

impl NewRunUi {
    /// Voltar à aba relê o rascunho, os competidores e a estimativa do servidor.
    pub(super) fn opened(&mut self) {
        (self.draft_for, self.competitors_for, self.estimate_for) = (None, None, None);
        self.agents.opened();
    }

    /// O competidor pelo id: o da lista do servidor ou, até ela ser relida, o que acabou de ser criado.
    pub(super) fn entry(&self, id: &str) -> Option<&CompetitorEntry> {
        self.competitors.ok().and_then(|list| list.competitors.iter().find(|c| c.id == id)).or_else(|| self.learned.iter().find(|c| c.id == id))
    }

    pub(super) fn learn(&mut self, entry: CompetitorEntry) {
        self.learned.retain(|known| known.id != entry.id);
        self.learned.push(entry);
    }

    /// A lista do servidor já veio e não tem este competidor.
    pub(super) fn gone(&self, id: &str) -> bool { self.competitors.ok().is_some() && !self.competitors.loading && self.entry(id).is_none() }

    /// O rascunho chegou. A escolha do servidor vale, salvo mudança daqui ainda não gravada: `true` = gravar de novo
    /// sobre a versão que chegou.
    pub(super) fn receive_draft(&mut self, seq: u64, result: Result<Draft, String>) -> bool {
        if older_draft(&mut self.draft, seq, &result) { return false; }
        if !self.draft.finish(seq, result) { return false; }
        let Some(draft) = self.draft.ok() else { return false };
        self.choice.receive(&draft.new_run);
        self.duel.receive(&draft.new_duel);
        self.request.receive(&draft.new_request);
        self.changed()
    }

    /// A escolha mostrada: a da tela, a do rascunho ou a padrão.
    pub(super) fn current(&self, overview: Option<&Overview>) -> Option<NewRunChoice> {
        let base = self.choice.value.clone().or_else(|| default_choice(overview?))?;
        Some(complete(base, overview))
    }

    /// Muda a escolha e marca para gravar; devolve o número da gravação que a espera vai conferir.
    pub(super) fn edit(&mut self, overview: Option<&Overview>, change: impl FnOnce(&mut NewRunChoice)) -> Option<u64> {
        let mut choice = self.current(overview)?;
        change(&mut choice);
        self.choice.set(choice);
        self.save_seq += 1;
        Some(self.save_seq)
    }

    /// A escolha do Novo duelo; sem rascunho dela, os agentes da Nova comparação, completados até quatro com os outros da
    /// bancada, e os primeiros pedidos.
    pub(super) fn current_duel(&self, overview: Option<&Overview>, asks: &[Ask]) -> DuelChoice {
        if let Some(choice) = &self.duel.value {
            let mut choice = choice.clone();
            // O agente apagado da bancada deixa a vaga aberta: no duelo não há como tirar o cartão dele.
            choice.competitors.retain(|id| !self.gone(id));
            choice.competitors.truncate(MAX_AGENTS);
            return choice;
        }
        DuelChoice { competitors: self.default_agents(overview), asks: asks.iter().take(DEFAULT_ASKS).map(|ask| ask.id.clone()).collect(), own: String::new() }
    }

    /// Os agentes da Nova comparação, completados até quatro com os outros da bancada.
    fn default_agents(&self, overview: Option<&Overview>) -> Vec<String> {
        let mut competitors: Vec<String> = Vec::new();
        let known = self.competitors.ok().into_iter().flat_map(|list| list.competitors.iter().map(|c| c.id.clone()));
        for id in self.current(overview).map(|c| c.competitors).unwrap_or_default().into_iter().chain(known) {
            if competitors.len() < MAX_AGENTS && !competitors.contains(&id) { competitors.push(id); }
        }
        competitors
    }

    /// A escolha do "Fazer um pedido"; sem agentes no rascunho dela, os mesmos do Novo duelo de fábrica.
    pub(super) fn current_request(&self, overview: Option<&Overview>) -> RequestChoice {
        let mut choice = self.request.value.clone().unwrap_or_default();
        choice.competitors.retain(|id| !self.gone(id));
        choice.competitors.truncate(bench_request::MAX_AGENTS);
        if choice.competitors.is_empty() { choice.competitors = self.default_agents(overview); }
        choice
    }

    /// Muda a escolha do pedido e marca para gravar, como o `edit`.
    pub(super) fn edit_request(&mut self, overview: Option<&Overview>, change: impl FnOnce(&mut RequestChoice)) -> u64 {
        let mut choice = self.current_request(overview);
        change(&mut choice);
        self.request.set(choice);
        self.save_seq += 1;
        self.save_seq
    }

    /// Muda a escolha do duelo e marca para gravar, como o `edit`.
    pub(super) fn edit_duel(&mut self, overview: Option<&Overview>, asks: &[Ask], change: impl FnOnce(&mut DuelChoice)) -> u64 {
        let mut choice = self.current_duel(overview, asks);
        change(&mut choice);
        self.duel.set(choice);
        self.save_seq += 1;
        self.save_seq
    }

    /// Os agentes de uma das telas; as outras ficam como estão.
    pub(super) fn edit_agents(&mut self, who: AgentsFor, overview: Option<&Overview>, asks: &[Ask], change: impl FnOnce(&mut Vec<String>)) -> Option<u64> {
        match who {
            AgentsFor::Run => self.edit(overview, |choice| change(&mut choice.competitors)),
            AgentsFor::Duel => Some(self.edit_duel(overview, asks, |choice| change(&mut choice.competitors))),
            AgentsFor::Request => Some(self.edit_request(overview, |choice| change(&mut choice.competitors))),
        }
    }

    /// O `request_id` do próximo duelo, já lido do servidor.
    pub(super) fn duel_request(&self) -> Option<&str> { self.draft.ok().map(|draft| draft.duel_request_id.as_str()).filter(|id| !id.is_empty()) }

    /// O `request_id` do próximo pedido livre, já lido do servidor.
    pub(super) fn ask_request(&self) -> Option<&str> { self.draft.ok().map(|draft| draft.ask_request_id.as_str()).filter(|id| !id.is_empty()) }

    /// A última gravação falhou, em palavras.
    pub(super) fn save_failure(&self) -> Option<String> { self.save_error.clone().map(|e| tr("bench_new_save_failed").replace("{erro}", &e)) }

    fn changed(&self) -> bool { self.choice.dirty || self.duel.dirty || self.request.dirty }

    /// A escolha da tela ainda não está no servidor.
    pub(super) fn unsaved(&self) -> bool { self.changed() || self.saving }

    /// O corpo do `PUT draft`, sobre a versão lida; sem rascunho lido ou sem mudança, nada.
    pub(super) fn save_body(&self) -> Option<Value> {
        let draft = self.draft.ok().filter(|_| self.changed())?;
        let mut body = json!({"expected_revision": draft.revision});
        self.choice.write("new_run", &mut body);
        self.duel.write("new_duel", &mut body);
        self.request.write("new_request", &mut body);
        Some(body)
    }

    /// A gravação `seq` voltou com o rascunho novo; mudança feita depois continua pendente.
    pub(super) fn saved(&mut self, seq: u64, draft: Draft) {
        install_draft(&mut self.draft, draft);
        self.save_error = None;
        if seq == self.save_seq { (self.choice.dirty, self.duel.dirty, self.request.dirty) = (false, false, false); }
    }

    /// Troca a escolha pelo que a entrada de fora pediu e marca para gravar; nunca começa nada.
    pub(super) fn prefill(&mut self, overview: Option<&Overview>, fill: Prefill) -> u64 {
        let mut choice = self.current(overview).unwrap_or_default();
        choice.suite = fill.suite;
        choice.cases = fill.cases;
        (choice.category, choice.repeat, choice.holdout) = ("all".into(), 1, false);
        if let Some(competitors) = fill.competitors { choice.competitors = competitors; }
        if let Some(env) = fill.env.filter(|env| ENVS.contains(&env.as_str())) { choice.env = env; }
        self.choice.set(complete(choice, overview));
        self.save_seq += 1;
        self.save_seq
    }

    /// O Escrever caso gravou o mesmo rascunho: a versão nova vale aqui também, sem mexer na escolha.
    pub(super) fn draft_moved(&mut self, draft: Draft) { install_draft(&mut self.draft, draft); }

    /// Outra escolha vai pedir a estimativa: a resposta da anterior, ainda em voo, não vale para ela.
    pub(super) fn estimate_scheduled(&mut self) -> u64 {
        self.estimate.start();
        self.estimate_wait += 1;
        self.estimate_wait
    }

    pub(super) fn receive_estimate(&mut self, seq: u64, body: Value, result: Result<Estimate, String>) {
        if self.estimate.finish(seq, result) { self.estimated = Some(body); }
    }

    /// O corpo do `POST runs`: o `request_id` é sempre o do rascunho, o mesmo a cada clique até a rodada começar.
    pub(super) fn start_body(&self, choice: &NewRunChoice) -> Option<Value> {
        let mut body = estimate_body(choice)?;
        let draft = self.draft.ok().filter(|draft| !draft.request_id.is_empty())?;
        let estimate = self.estimate.ok().filter(|_| !self.estimate.loading && self.estimated.as_ref() == Some(&body))?;
        body["request_id"] = json!(draft.request_id);
        body["max_usd"] = json!(estimate.max_usd);
        body["allow_unestimated"] = json!(estimate.unestimated > 0);
        let clones = self.typed_clones(estimate)?;
        if !clones.is_empty() { body["repos"] = clones.into(); }
        Some(body)
    }

    /// A pasta escrita para cada repositório que o servidor não achou; `None` enquanto falta alguma.
    fn typed_clones(&self, estimate: &Estimate) -> Option<serde_json::Map<String, Value>> {
        estimate.missing_repos.iter().map(|repo| {
            let path = self.clones.get(repo).map(|path| path.trim()).filter(|path| !path.is_empty())?;
            Some((repo.clone(), json!(path)))
        }).collect()
    }

    /// Algum desses agentes abre numa conta sem saldo: vale para prender o Começar e para a linha do saldo dizer "sem
    /// saldo". O uso da estimativa não entra: pode ser de outra conta ou de antes da renovação.
    pub(super) fn no_balance(&self, competitors: &[String], now: f64) -> bool {
        competitors.iter().filter_map(|id| self.entry(id)).any(|entry| self.agents.entry_empty(entry, now))
    }
}

impl PageUi {
    /// Preenche a Nova rodada e vai para ela.
    pub(super) fn prefill_new_run(&mut self, fill: Prefill) -> u64 {
        let overview = self.overview.ok().cloned();
        self.tab = Tab::NewRun;
        self.open_case = None;
        self.new_run.prefill(overview.as_ref(), fill)
    }

    /// O Começar respondeu, com o id da comparação ou o código da recusa. Começou, ou já havia uma andando neste
    /// servidor (`409 bench_run_active`): a tela vai para ela, com o aviso devolvido.
    pub(super) fn start_answered(&mut self, answer: Result<Option<String>, Option<&str>>) -> Option<String> {
        match answer {
            Ok(id) => { self.show_live(id); Some(tr("bench_new_started")) }
            Err(Some("bench_run_active")) => { self.show_live(None); Some(tr("bench_new_already_running")) }
            Err(_) => None,
        }
    }
}

/// "1 tarefa escolhida: A" ou "3 tarefas escolhidas: A, B, C"; muitos, os primeiros e quantos faltam.
pub(super) fn chosen_cases(cases: &[String]) -> String {
    const SHOWN: usize = 4;
    let mut names = cases.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if cases.len() > SHOWN { names.push_str(&tr("bench_new_cases_more").replace("{n}", &(cases.len() - SHOWN).to_string())); }
    let key = if cases.len() == 1 { "bench_new_cases_one" } else { "bench_new_cases_many" };
    tr(key).replace("{n}", &cases.len().to_string()).replace("{casos}", &names)
}

/// "55 min" ou "1h40".
pub(super) fn span(seconds: f64) -> String {
    let minutes = (seconds.max(0.) / 60.).round() as u64;
    if minutes < 60 { tr("bench_minutes").replace("{n}", &minutes.max(1).to_string()) }
    else { tr("bench_span_hours").replace("{h}", &(minutes / 60).to_string()).replace("{m}", &format!("{:02}", minutes % 60)) }
}

/// "~55 min" ou "~1h40".
pub(super) fn duration(seconds: f64) -> String { format!("~{}", span(seconds)) }

/// Quanto a comparação demora; com tarefa que nenhuma comparação anterior mediu, é o mínimo.
pub(super) fn time_ahead(estimate: &Estimate) -> String {
    match estimate.time_s.filter(|s| *s > 0.) {
        Some(s) => fill(if estimate.time_unestimated > 0 { "bench_new_time_over" } else { "bench_new_time_about" }, &[("tempo", &span(s))]),
        None => tr("bench_new_time_unknown"),
    }
}

/// Hoje, a hora; noutro dia, dia e mês.
pub(super) fn short_date(ts: f64, now: f64) -> String {
    let local = |ts: f64| chrono::DateTime::from_timestamp(ts as i64, 0).map(|at| at.with_timezone(&chrono::Local));
    let (Some(at), Some(now)) = (local(ts), local(now)) else { return String::new() };
    if at.date_naive() == now.date_naive() { tr("bench_today_at").replace("{hora}", &at.format("%H:%M").to_string()) } else { at.format("%d/%m").to_string() }
}

pub(super) fn effort_label(effort: &str) -> String {
    match effort {
        "low" => tr("bench_effort_low"),
        "medium" => tr("bench_effort_medium"),
        "high" => tr("bench_effort_high"),
        "xhigh" => tr("bench_effort_xhigh"),
        "max" => tr("bench_effort_max"),
        other => other.to_owned(),
    }
}

/// Competidor = harness + modelo + esforço.
pub(super) fn competitor_label(c: &CompetitorEntry) -> String {
    if !c.name.trim().is_empty() {
        return [Some(c.name.trim().to_owned()), c.effort.as_deref().map(effort_label)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    }
    [Some(harness_label(&c.harness).to_owned()), c.engine.clone(), Some(c.model.clone()), c.effort.as_deref().map(effort_label)]
        .into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// A última parte do caminho da conta (`claude:/home/x/.claude-y` → `.claude-y`).
fn short_account(account: &str) -> String {
    let path = account.split_once(':').map_or(account, |(_, path)| path).trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().filter(|part| !part.is_empty()).unwrap_or(path).to_owned()
}

/// O preço de tabela de um agente; o que não tem comparação anterior para medir fica dito.
pub(super) fn cost_line(c: &EstimateCompetitor) -> String {
    match (c.usd > 0. || c.unestimated == 0, c.unestimated) {
        (false, _) => tr("bench_new_cost_unknown"),
        (true, 0) => usd(c.usd),
        (true, _) => fill("bench_new_time_over", &[("tempo", &usd(c.usd))]),
    }
}

/// Se o saldo de uma conta dá para a comparação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Balance { Empty, Tight, Fits, Unread }

pub(super) fn balance(account: &EstimateAccount, empty: bool) -> Balance {
    if empty { return Balance::Empty; }
    match (account.pct_now, account.pct_after) {
        (_, Some(after)) if after >= TIGHT => Balance::Tight,
        (Some(now), None) if now >= TIGHT => Balance::Tight,
        (_, Some(_)) => Balance::Fits,
        _ => Balance::Unread,
    }
}

/// "12 tarefas · 8 de tela, 4 de servidor".
fn suite_counts(suite: &Suite) -> String {
    let kinds = [(suite.front, "bench_count_front"), (suite.back, "bench_count_back")].into_iter().filter(|(n, _)| *n > 0)
        .map(|(n, key)| tr(key).replace("{n}", &n.to_string())).collect::<Vec<_>>().join(", ");
    [tasks(suite.cases), kinds].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn label(text: String) -> Div {
    div().mt(px(16.)).mb(px(8.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text)
}

fn hint(text: String) -> Div {
    div().mt(px(6.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(text)
}

/// Uma opção de marcar: a caixa, o título e a linha de baixo.
pub(super) fn option_row(check: Checkbox, title: impl IntoElement, sub: Option<String>, warn: bool) -> Div {
    div().flex().items_start().gap(px(10.)).px(px(12.)).py(px(9.)).mb(px(6.)).rounded(px(10.)).border_1().border_color(theme::border())
        .child(div().mt(px(2.)).child(check))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).whitespace_normal().child(title))
            .children(sub.map(|s| div().text_size(px(12.)).text_color(if warn { theme::warning_text() } else { theme::muted() }).whitespace_normal().child(s))))
}

impl Hangar {
    pub(super) fn bench_overview(&self) -> Option<&Overview> { self.settings_ui.bench.overview.ok() }

    /// O rascunho deste servidor, lido uma vez a cada abertura da página.
    pub(super) fn ensure_bench_draft(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.bench.new_run.draft_for != Some(self.connection) { self.load_bench_draft(cx); }
    }

    pub(super) fn load_bench_draft(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.new_run;
        page.draft_for = Some(self.connection);
        let seq = page.draft.start();
        self.server_get(vec!["bench".into(), "draft".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Draft>(v).map_err(|_| tr("invalid_response")));
            let failed = result.as_ref().err().cloned();
            if this.settings_ui.bench.new_run.receive_draft(seq, result) { this.save_bench_draft(cx); }
            // Sem o rascunho relido não há versão sobre a qual gravar: a troca de agente que esperava não vai.
            let page = &mut this.settings_ui.bench.new_run;
            if let Some(error) = failed && !page.saving && page.agents.waiting.take().is_some() { page.save_error = Some(error); }
            cx.notify();
        });
    }

    /// Grava a escolha; uma gravação por vez, e a que chega depois de outra parte da versão que ela devolveu.
    pub(super) fn save_bench_draft(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.new_run;
        if page.saving { return; }
        let Some(body) = page.save_body() else { return };
        let seq = page.save_seq;
        page.saving = true;
        self.bench_send(reqwest::Method::PUT, &["bench", "draft"], Some(body), cx, move |this: &mut Self, result, cx| {
            let page = &mut this.settings_ui.bench.new_run;
            page.saving = false;
            match result {
                Ok(value) => match serde_json::from_value::<Draft>(value) {
                    Ok(draft) => {
                        page.saved(seq, draft.clone());
                        let again = page.changed();
                        let waiting = if again { None } else { page.agents.waiting.take() };
                        this.settings_ui.bench.cases.draft_moved(draft);
                        if again { this.save_bench_draft(cx); }
                        if let Some((who, old, change)) = waiting { this.swap_bench_agent(who, old, change, cx); }
                    }
                    Err(_) => (page.save_error, page.agents.waiting) = (Some(tr("invalid_response")), None),
                },
                // Outro aparelho gravou antes: relê e grava esta escolha por cima da versão nova.
                Err(error) if error.code.as_deref() == Some("bench_draft_conflict") => this.load_bench_draft(cx),
                Err(error) => (page.save_error, page.agents.waiting) = (Some(failure(&error)), None),
            }
            cx.notify();
        });
    }

    pub(super) fn edit_bench_choice(&mut self, change: impl FnOnce(&mut NewRunChoice), cx: &mut Context<Self>) {
        let overview = self.settings_ui.bench.overview.ok().cloned();
        let Some(seq) = self.settings_ui.bench.new_run.edit(overview.as_ref(), change) else { return };
        self.save_bench_choice_later(seq, cx);
    }

    /// A entrada de fora preenche a Nova rodada e troca para ela; a rodada só começa no Começar.
    pub(super) fn bench_prefill(&mut self, fill: Prefill, cx: &mut Context<Self>) {
        let seq = self.settings_ui.bench.prefill_new_run(fill);
        self.save_bench_choice_later(seq, cx);
    }

    pub(super) fn save_bench_choice_later(&mut self, seq: u64, cx: &mut Context<Self>) {
        let connection = self.connection;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| if this.connection == connection && this.settings_ui.bench.new_run.save_seq == seq { this.save_bench_draft(cx) });
        }).detach();
        cx.notify();
    }

    pub(super) fn load_bench_competitors(&mut self, suite: String, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.new_run;
        page.competitors_for = Some((self.connection, suite.clone()));
        let seq = page.competitors.start();
        self.server_get(vec!["bench".into(), "competitors".into()], vec![("suite".into(), suite)], TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<CompetitorList>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.new_run.competitors.finish(seq, result);
            cx.notify();
        });
    }

    /// A estimativa da escolha de agora, depois de uma espera curta: várias marcações seguidas pedem uma só.
    fn schedule_bench_estimate(&mut self, body: Value, cx: &mut Context<Self>) {
        let connection = self.connection;
        let page = &mut self.settings_ui.bench.new_run;
        page.estimate_for = Some((connection, body.clone()));
        let wait = page.estimate_scheduled();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ESTIMATE_AFTER).await;
            let _ = this.update(cx, |this, cx| if this.connection == connection && this.settings_ui.bench.new_run.estimate_wait == wait { this.load_bench_estimate(body, cx) });
        }).detach();
    }

    fn load_bench_estimate(&mut self, body: Value, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.settings_ui.bench.new_run.estimate.start();
        let asked = body.clone();
        self.bench_send(reqwest::Method::POST, &["bench", "estimate"], Some(body), cx, move |this: &mut Self, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Estimate>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.new_run.receive_estimate(seq, asked, result);
            cx.notify();
        });
    }

    /// Começar: o `request_id` do rascunho. Já há rodada (aqui ou noutro aparelho): a tela vai para ela.
    fn start_bench_run(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let overview = self.settings_ui.bench.overview.ok().cloned();
        let page = &mut self.settings_ui.bench.new_run;
        if page.start.loading || page.agents.busy() { return; }
        let Some(body) = page.current(overview.as_ref()).and_then(|choice| page.start_body(&choice)) else { return };
        let seq = page.start.start();
        self.bench_send(reqwest::Method::POST, &["bench", "runs"], Some(body), cx, move |this: &mut Self, result, cx| {
            let page = &mut this.settings_ui.bench;
            let code = result.as_ref().err().and_then(|error| error.code.clone());
            let id = result.as_ref().ok().and_then(|run| run["run_id"].as_str().map(str::to_owned));
            let ok = result.is_ok();
            if !page.new_run.start.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            // A pasta sumiu depois da estimativa: a próxima diz qual falta e a tela pede.
            if code.as_deref() == Some("bench_clone_missing") { page.new_run.estimate_for = None; }
            if let Some(text) = page.start_answered(if ok { Ok(id) } else { Err(code.as_deref()) }) {
                page.toast.show(text, cx);
                // O rascunho girou o `request_id` para a próxima rodada.
                this.load_bench_draft(cx);
                this.load_bench_overview(cx);
            }
            cx.notify();
        });
    }

    pub(super) fn render_bench_new_run(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let connection = self.connection;
        self.ensure_bench_draft(cx);
        let top = div().mt(px(22.)).flex().flex_col().gap(px(16.));
        let overview = self.bench_overview().cloned();
        let page = &self.settings_ui.bench.new_run;
        if let Some(error) = page.draft.failed() {
            return top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry("bench-retry-draft", cx))).into_any_element();
        }
        // Antes da escolha salva: sem a visão geral, ela apareceria sem nome nem contagens.
        let overview_error = self.settings_ui.bench.overview.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !self.settings_ui.bench.overview.loading).cloned();
        if let Some(error) = overview_error.filter(|_| overview.is_none()) {
            return top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry("bench-retry-new-overview", cx))).into_any_element();
        }
        let Some(choice) = page.current(overview.as_ref()) else {
            let text = if overview.is_none() || page.draft.ok().is_none() { tr("loading") } else { tr("bench_new_no_suite") };
            return top.child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text)).into_any_element();
        };
        if page.competitors_for != Some((connection, choice.suite.clone())) { self.load_bench_competitors(choice.suite.clone(), cx); }
        self.ensure_bench_agents(&choice.competitors, window, cx);
        if let Some(body) = estimate_body(&choice) && self.settings_ui.bench.new_run.estimate_for != Some((connection, body.clone())) {
            self.schedule_bench_estimate(body, cx);
        }
        self.ensure_bench_clone_inputs(window, cx);
        let left = self.bench_new_choices(&choice, overview.as_ref(), window, cx);
        let right = self.bench_new_summary(server, &choice, cx);
        top.child(div().flex().flex_wrap().items_start().gap(px(32.))
            .child(left.flex_1().min_w(px(420.))).child(right.w(px(ASIDE_WIDTH)).flex_shrink_0())).into_any_element()
    }

    fn bench_new_choices(&self, choice: &NewRunChoice, overview: Option<&Overview>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.new_run;
        let list_error = page.competitors.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.competitors.loading).cloned();
        let list_retry = list_error.is_some().then(|| div().flex().child(self.bench_retry("bench-retry-competitors", cx)).into_any_element());
        let save_error = page.save_failure();
        div().flex().flex_col().gap(px(30.))
            .children(save_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .child(div().flex().flex_col().gap(px(12.))
                .child(section(tr("bench_new_who"), Some(tr("bench_new_who_sub"))))
                .children(list_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
                .children(list_retry)
                .child(self.bench_agent_cards(AgentsFor::Run, &choice.competitors, Some(&choice.env), cx)))
            .child(div().flex().flex_col().gap(px(12.)).child(self.bench_new_tasks(choice, overview, window, cx)).children(self.bench_new_clones()))
            .child(self.bench_new_more(choice, window, cx))
    }

    fn ensure_bench_clone_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = &self.settings_ui.bench.new_run;
        let new = page.estimate.ok().map(|e| e.missing_repos.clone()).unwrap_or_default().into_iter().filter(|repo| !page.clone_inputs.contains_key(repo)).collect::<Vec<_>>();
        for repo in new {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("bench_write_clone_placeholder")));
            let name = repo.clone();
            let changed = cx.subscribe_in(&input, window, move |this: &mut Self, input, event: &InputEvent, _, cx| if matches!(event, InputEvent::Change) {
                let path = input.read(cx).value().to_string();
                this.settings_ui.bench.new_run.clones.insert(name.clone(), path);
                cx.notify();
            });
            self.settings_ui.bench.new_run.clone_inputs.insert(repo, (input, changed));
        }
    }

    /// Um campo por repositório cuja pasta o servidor não achou.
    fn bench_new_clones(&self) -> Option<Div> {
        let page = &self.settings_ui.bench.new_run;
        let missing = page.estimate.ok().map(|e| e.missing_repos.as_slice()).filter(|repos| !repos.is_empty())?;
        Some(div().flex().flex_col().gap(px(12.)).children(missing.iter().filter_map(|repo| {
            let (input, _) = page.clone_inputs.get(repo)?;
            let title = tr("bench_new_clone_missing").replace("{repo}", repo);
            Some(div().flex().flex_col().gap(px(8.))
                .child(settings_alert_banner(theme::Alert::Warning, title.clone()))
                .child(Input::new(input).aria_label(title))
                .child(hint(tr("bench_write_clone_hint"))))
        })))
    }

    /// O conjunto de tarefas, com o menu dos outros, e o recorte.
    fn bench_new_tasks(&self, choice: &NewRunChoice, overview: Option<&Overview>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let suites = overview.map(|o| o.suites.clone()).unwrap_or_default();
        let current = suites.iter().find(|s| s.path == choice.suite).cloned().unwrap_or_default();
        let many = suites.len() > 1;
        let suite = Button::new("bench-new-suite").ghost().border_1().border_color(theme::border_strong()).bg(theme::settings_card()).w_full().h_auto().px(px(16.)).py(px(13.)).rounded(px(12.))
            .accessibility_label(format!("{}: {}", tr("bench_new_tasks"), current.name))
            .child(div().w_full().flex().items_center().gap(px(14.))
                .child(chrome::small_icon(IconName::ListChecks, 18., theme::text()))
                .child(div().flex_1().min_w_0().flex().flex_col().items_start().gap(px(3.))
                    .child(div().w_full().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(current.name.clone()))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).child(suite_counts(&current))))
                .when(many, |el| el.child(chrome::small_icon(IconName::ChevronDown, 15., theme::muted()))));
        let suite = if many {
            let (weak, picked) = (cx.entity().downgrade(), choice.suite.clone());
            suite.dropdown_menu(move |menu, _, _| suites.iter().fold(menu, |menu, suite| {
                let (weak, path) = (weak.clone(), suite.path.clone());
                menu.item(PopupMenuItem::new(format!("{} · {}", suite.name, tasks(suite.cases))).checked(suite.path == picked).on_click(move |_, _, cx| {
                    let path = path.clone();
                    let _ = weak.update(cx, |this, cx| this.edit_bench_choice(move |c| { c.suite = path; c.category = "all".into(); c.cases.clear(); }, cx));
                }))
            })).into_any_element()
        } else {
            suite.into_any_element()
        };
        let category = seg([("all", "bench-new-cat-all", tr("bench_cat_all"), current.cases), ("front", "bench-new-cat-front", tr("bench_cat_front"), current.front),
            ("back", "bench-new-cat-back", tr("bench_cat_back"), current.back)].into_iter().map(|(value, id, text, n)| {
            seg_option(SharedString::from(id), format!("{text} ({n})"), choice.category == value, n == 0 && value != "all", window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_choice(move |c| c.category = value.into(), cx)))
                .into_any_element()
        }).collect());
        let chosen = (!choice.cases.is_empty()).then(|| div().flex().flex_wrap().items_center().gap(px(8.)).text_size(px(12.5))
            .child(chrome::small_icon(IconName::ListChecks, 14., theme::accent_text()))
            .child(div().text_color(theme::text()).whitespace_normal().child(chosen_cases(&choice.cases)))
            .child(Press::new("bench-new-cases-clear").text_color(theme::accent_text()).cursor_pointer()
                .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
                .child(tr("bench_new_cases_clear"))
                .on_click(cx.listener(|this, _, _, cx| this.edit_bench_choice(|c| c.cases.clear(), cx)))));
        div().flex().flex_col().gap(px(12.))
            .child(section(tr("bench_new_tasks"), Some(tr("bench_new_tasks_sub"))))
            .child(suite)
            .map(|el| match chosen { Some(chosen) => el.child(chosen), None => el.child(div().flex().child(category)) })
    }

    /// Ambiente, repetições e a prova final escondida: quase ninguém mexe, então nasce recolhido com o resumo ao lado.
    fn bench_new_more(&self, choice: &NewRunChoice, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.settings_ui.bench.new_run.more_open;
        let mut sum = vec![tr(&format!("bench_new_env_sum_{}", choice.env)), if choice.repeat == 1 { tr("bench_new_repeat_sum_one") } else { tr("bench_new_repeat_sum_many").replace("{n}", &choice.repeat.to_string()) }];
        if choice.holdout { sum.push(tr("bench_new_holdout_sum")); }
        let fold = fold_row("bench-new-more", tr("bench_new_more"), (!open).then(|| sum.join(" · ")), open)
            .on_click(cx.listener(|this, _, _, cx| { let page = &mut this.settings_ui.bench.new_run; page.more_open = !page.more_open; cx.notify(); }));
        let card = div().w_full().flex().flex_col().px(px(16.)).py(px(4.)).rounded(px(12.)).border_1().border_color(theme::border()).child(fold);
        if !open { return card; }
        let env = seg(ENVS.iter().map(|value| {
            let value = *value;
            seg_option(SharedString::from(format!("bench-new-env-{value}")), tr(&format!("bench_new_env_{value}")), choice.env == value, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_choice(move |c| c.env = value.into(), cx)))
                .into_any_element()
        }).collect()).flex_wrap().flex_shrink(1.).min_w_0();
        let repeat = seg([(1, "bench-new-repeat-1", tr("bench_new_repeat_one")), (3, "bench-new-repeat-3", tr("bench_new_repeat_three"))].into_iter().map(|(n, id, text)| {
            seg_option(SharedString::from(id), text, choice.repeat == n, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_choice(move |c| c.repeat = n, cx)))
                .into_any_element()
        }).collect());
        let holdout = option_row(Checkbox::new("bench-new-holdout").checked(choice.holdout).accessibility_label(tr("bench_new_holdout"))
            .on_click(cx.listener(|this, checked: &bool, _, cx| { let on = *checked; this.edit_bench_choice(move |c| c.holdout = on, cx); })),
            tr("bench_new_holdout"), Some(tr("bench_new_holdout_sub")), false);
        card.child(div().pb(px(10.)).flex().flex_col()
            .child(label(tr("bench_new_env")).mt(px(6.)))
            .child(div().flex().child(env))
            .child(hint(tr("bench_new_env_hint")))
            .child(label(tr("bench_new_repeat")))
            .child(div().flex().child(repeat))
            .child(hint(tr("bench_new_repeat_hint")))
            .child(div().mt(px(16.)).child(holdout)))
    }

    /// O cartão ao lado: quanto demora, se o saldo das contas dá e o Começar.
    fn bench_new_summary(&self, server: &str, choice: &NewRunChoice, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.new_run;
        let now = chrono::Utc::now().timestamp() as f64;
        let asked = estimate_body(choice).is_some();
        let estimate = page.estimate.ok().filter(|_| asked);
        let failed = page.estimate.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| asked && !page.estimate.loading).cloned();
        let no_balance = page.no_balance(&choice.competitors, now);
        let no_clone = estimate.is_some_and(|e| page.typed_clones(e).is_none());
        let line = || div().h(px(1.)).w_full().bg(theme::border());
        let mut card = bench_card().px(px(18.)).py(px(18.)).gap(px(14.));
        if !asked {
            card = card.child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("bench_new_pick_agent")));
        } else if let Some(error) = failed {
            card = card.child(settings_alert_banner(theme::Alert::Danger, error));
        } else if let Some(e) = estimate {
            let agents = choice.competitors.len();
            let who = if agents == 1 { fill("bench_new_size_one", &[("tasks", &tasks(e.cases))]) } else { fill("bench_new_size_many", &[("n", &agents.to_string()), ("tasks", &tasks(e.cases))]) };
            card = card.child(div().flex().flex_col().gap(px(3.))
                    .child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("bench_new_takes")))
                    .child(div().text_size(px(27.)).font_weight(FontWeight::BOLD).text_color(theme::text()).whitespace_normal().child(time_ahead(e)))
                    .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(who))
                    .children(e.holdout_cases.filter(|_| choice.holdout).map(|n| hint(tr("bench_new_holdout_note").replace("{n}", &n.to_string())))))
                .child(line());
            let balances = e.accounts.iter().map(|account| self.bench_balance_row(account, now)).collect::<Vec<_>>();
            card = card.child(div().flex().flex_col().gap(px(10.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_new_balance")))
                .children(e.quota_error.as_ref().map(|error| hint(tr("bench_new_week_error").replace("{erro}", error))))
                .when(balances.is_empty() && e.quota_error.is_none(), |el| el.child(hint(tr("bench_new_week_none"))))
                .children(balances));
        } else {
            card = card.child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("bench_new_calculating")));
        }
        let running = self.settings_ui.bench.pill(server);
        let active = running.is_some();
        let start_error = page.start.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.start.loading).cloned();
        let ready = page.start_body(choice).is_some() && !no_balance && !page.agents.busy();
        let button = if active {
            Button::new("bench-new-go-live").primary().icon(IconName::Play).label(tr("bench_new_see_live")).w_full()
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.show_live(None); cx.notify(); }))
        } else {
            Button::new("bench-new-start").primary().icon(IconName::Play).label(tr("bench_new_start")).w_full().disabled(!ready || page.start.loading)
                .on_click(cx.listener(|this, _, _, cx| this.start_bench_run(cx)))
        };
        let (note, warn) = if let Some(run) = running { (super::one_at_a_time(run), false) } else if no_balance { (tr("bench_new_no_balance"), true) } else if no_clone { (tr("bench_new_no_clone"), true) } else { (tr("bench_new_isolated"), false) };
        card.children(start_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .child(div().flex().flex_col().gap(px(8.)).child(button)
                .child(div().w_full().text_size(px(12.)).text_center().whitespace_normal().text_color(if warn { theme::danger_text() } else { theme::faint() }).child(note)))
            .children(estimate.map(|e| div().flex().flex_col().gap(px(8.)).child(line()).child(self.bench_new_cost(e, cx))))
    }

    fn bench_balance_row(&self, account: &EstimateAccount, now: f64) -> Div {
        let page = &self.settings_ui.bench.new_run;
        let entry = account.competitors.iter().find_map(|id| page.entry(id));
        let known = entry.and_then(|entry| page.agents.account(&entry.harness, entry.account.as_deref())).map(|a| a.label.clone());
        let name = known.or_else(|| account.label.clone()).unwrap_or_else(|| if account.default { tr("bench_agent_default_account") } else { short_account(&account.account) });
        let state = balance(account, page.no_balance(&account.competitors, now));
        let (text, color) = match state {
            Balance::Empty => (tr("bench_balance_empty"), theme::danger_text()),
            Balance::Tight => (tr("bench_balance_tight"), theme::warning_text()),
            Balance::Fits => (tr("bench_balance_fits"), theme::success_text()),
            Balance::Unread => (account.pct_now.map_or_else(|| tr("bench_week_unread"), |pct| tr("bench_agent_used").replace("{n}", &pct.round().to_string())), theme::muted()),
        };
        let bar = match state { Balance::Empty => theme::danger_text(), Balance::Tight => theme::warning_text(), _ => theme::accent() };
        let used = if state == Balance::Empty { 100. } else { account.pct_now.unwrap_or(0.) };
        div().flex().flex_col().gap(px(7.))
            .child(div().flex().items_center().gap(px(8.)).text_size(px(13.))
                .children(entry.map(|entry| chrome::provider_glyph(&entry.harness, 22.)))
                .child(div().flex_1().min_w_0().truncate().text_color(theme::text()).child(name))
                .child(div().flex_shrink_0().text_color(color).child(text)))
            .child(thin_bar(used, account.pct_after, bar))
            .children(account.reset_ts.filter(|_| matches!(state, Balance::Empty | Balance::Tight))
                .map(|ts| div().text_size(px(11.5)).text_color(theme::faint()).child(tr("bench_week_renews").replace("{quando}", &short_date(ts, now)))))
    }

    /// O preço de tabela, recolhido: as contas são de assinatura e isto só serve para comparar.
    fn bench_new_cost(&self, e: &Estimate, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.new_run;
        let open = page.cost_open;
        let fold = fold_row("bench-new-cost", tr("bench_new_cost"), None, open)
            .on_click(cx.listener(|this, _, _, cx| { let page = &mut this.settings_ui.bench.new_run; page.cost_open = !page.cost_open; cx.notify(); }));
        let part = div().flex().flex_col().child(fold);
        if !open { return part; }
        let row = |name: String, value: String, strong: bool| div().flex().items_center().gap(px(10.)).text_size(px(12.5))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::muted()).child(name))
            .child(div().flex_shrink_0().text_color(theme::text()).when(strong, |el| el.font_weight(FontWeight::SEMIBOLD)).child(value));
        let total = EstimateCompetitor { usd: e.total_usd, unestimated: e.unestimated, ..Default::default() };
        part.child(div().flex().flex_col().gap(px(7.)).pt(px(4.))
            .children(e.competitors.iter().map(|c| row(page.entry(&c.id).map_or_else(|| c.name.clone(), |entry| page.agents.model_label(entry)), cost_line(c), false)))
            .when(e.competitors.len() > 1, |el| el.child(row(tr("bench_new_cost_total"), cost_line(&total), true)))
            .children(e.max_usd.map(|cap| hint(tr("bench_new_cost_cap").replace("{teto}", &usd(cap)))))
            .when(e.unestimated > 0, |el| el.child(hint(tr("bench_new_cost_gaps")))))
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{Balance, NewRunUi, Prefill, balance, chosen_cases, cost_line, estimate_body, short_date, time_ahead};
    use super::super::{PageUi, Tab};
    use super::super::detail::retry_one;
    use super::super::result::{Category, case_rows, differing};
    use crate::api::bench::{CaseCheck, CaseForm, CaseInfo, CheckPhase, Competitor, Draft, CompetitorEntry, CompetitorList, Estimate, EstimateAccount, EstimateCompetitor, Exec, ExecState,
        NewRunChoice, Overview, RunDetail, RunState, RunSummary, Suite};
    use serde_json::json;

    fn overview() -> Overview {
        let run = RunSummary { run_id: "r1".into(), suite_path: "/s/loja".into(), env: "clean".into(), state: RunState::Done,
            competitors: vec![Competitor { id: "a".into(), name: "A".into(), ..Default::default() }], ..Default::default() };
        Overview { active: None, runs: vec![run], suites: vec![Suite { path: "/s/loja".into(), name: "loja".into(), cases: 6, front: 3, back: 3 }], ..Default::default() }
    }

    fn draft(revision: u64, request_id: &str, new_run: Option<NewRunChoice>) -> Draft { Draft { revision, request_id: request_id.into(), new_run, ..Default::default() } }

    fn estimate() -> Estimate {
        Estimate { max_usd: Some(45.), unestimated: 1, ..Default::default() }
    }

    #[test]
    fn without_a_draft_the_choice_follows_the_last_run_of_the_suite() {
        let page = NewRunUi::default();
        let choice = page.current(Some(&overview())).unwrap();
        assert_eq!((choice.suite.as_str(), choice.env.as_str(), choice.competitors.clone(), choice.repeat), ("/s/loja", "clean", vec!["a".to_owned()], 1));
        assert_eq!(NewRunUi::default().current(None), None, "sem a lista do servidor não há o que mostrar");
    }

    /// Reabrir a página (ou o app, ou outro aparelho) relê o rascunho do servidor: as escolhas voltam como estavam.
    #[test]
    fn a_reopened_page_reads_the_choices_back_from_the_draft() {
        let mut page = NewRunUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(3, "req-1", None)));
        let saved = page.edit(Some(&overview()), |c| { c.competitors.push("b".into()); c.env = "user".into(); c.repeat = 3; c.holdout = true; }).unwrap();
        let body = page.save_body().unwrap();
        assert_eq!(body["expected_revision"], 3);
        let stored: NewRunChoice = serde_json::from_value(body["new_run"].clone()).unwrap();
        page.saved(saved, draft(4, "req-1", Some(stored.clone())));
        assert!(page.save_body().is_none(), "nada pendente depois de gravar");

        let mut reopened = NewRunUi::default();
        reopened.opened();
        let seq = reopened.draft.start();
        assert!(!reopened.receive_draft(seq, Ok(draft(4, "req-1", Some(stored.clone())))));
        let choice = reopened.current(Some(&overview())).unwrap();
        assert_eq!(choice, stored);
        assert_eq!((choice.competitors, choice.env.as_str(), choice.repeat, choice.holdout), (vec!["a".to_owned(), "b".to_owned()], "user", 3, true));
    }

    /// Mudança daqui ainda não gravada não some quando o rascunho chega (o conflito relê e grava de novo por cima).
    #[test]
    fn a_pending_change_survives_the_draft_arriving_and_asks_to_save_again() {
        let mut page = NewRunUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(1, "req-1", None)));
        page.edit(Some(&overview()), |c| c.repeat = 3);
        let seq = page.draft.start();
        assert!(page.receive_draft(seq, Ok(draft(7, "req-1", Some(NewRunChoice { suite: "/s/loja".into(), repeat: 1, ..Default::default() })))));
        assert_eq!(page.current(Some(&overview())).unwrap().repeat, 3);
        assert_eq!(page.save_body().unwrap()["expected_revision"], 7);
    }

    /// O pedido livre parte dos agentes da Nova comparação, completados até quatro, e o que se muda nele não mexe nas outras
    /// telas do mesmo rascunho.
    #[test]
    fn the_request_starts_with_four_agents_and_keeps_its_own_choice() {
        let mut page = NewRunUi::default();
        let entry = |id: &str| CompetitorEntry { id: id.into(), ..Default::default() };
        page.competitors.set(Ok(CompetitorList { competitors: ["a", "b", "c", "d", "e"].map(entry).to_vec(), ..Default::default() }));
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(Draft { ask_request_id: "ask-1".into(), ..draft(3, "req-1", None) }));
        assert_eq!(page.current_request(Some(&overview())).competitors, ["a", "b", "c", "d"]);
        let saving = page.edit_request(Some(&overview()), |choice| { choice.text = "oi".into(); choice.competitors.push("e".into()); });
        let body = page.save_body().unwrap();
        assert_eq!((&body["new_request"]["text"], &body["new_request"]["competitors"]), (&json!("oi"), &json!(["a", "b", "c", "d", "e"])));
        assert!(body.get("new_run").is_none() && body.get("new_duel").is_none());
        assert_eq!(page.ask_request(), Some("ask-1"));

        let stored = page.current_request(Some(&overview()));
        page.saved(saving, Draft { new_request: Some(stored.clone()), ask_request_id: "ask-1".into(), ..draft(4, "req-1", None) });
        let mut reopened = NewRunUi::default();
        let seq = reopened.draft.start();
        reopened.receive_draft(seq, Ok(Draft { new_request: Some(stored.clone()), ..draft(4, "req-1", None) }));
        assert_eq!(reopened.current_request(Some(&overview())), stored, "o rascunho sobrevive a fechar a tela");
        assert_eq!(reopened.ask_request(), None, "servidor que não mandou o id não deixa enviar");
    }

    /// Começar duas vezes (ou noutro aparelho com o mesmo rascunho) manda o mesmo `request_id`; o servidor devolve a
    /// mesma rodada.
    #[test]
    fn starting_twice_sends_the_same_request_id() {
        let mut page = NewRunUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(2, "req-7", None)));
        let choice = page.current(Some(&overview())).unwrap();
        assert_eq!(page.start_body(&choice), None, "sem a estimativa o Começar espera");
        answer_estimate(&mut page, &choice);
        let first = page.start_body(&choice).unwrap();
        page.edit(Some(&overview()), |c| c.repeat = 3);
        let repeated = page.current(Some(&overview())).unwrap();
        answer_estimate(&mut page, &repeated);
        let second = page.start_body(&repeated).unwrap();
        assert_eq!((&first["request_id"], &second["request_id"]), (&json!("req-7"), &json!("req-7")));
        assert_eq!((&first["max_usd"], &first["allow_unestimated"], &first["parallel"]), (&json!(45.0), &json!(true), &json!(1)));
        let mut other_device = NewRunUi::default();
        let seq = other_device.draft.start();
        other_device.receive_draft(seq, Ok(draft(2, "req-7", None)));
        answer_estimate(&mut other_device, &choice);
        assert_eq!(other_device.start_body(&choice).unwrap()["request_id"], "req-7");
    }

    fn answer_estimate(page: &mut NewRunUi, choice: &NewRunChoice) {
        page.estimate_scheduled();
        let seq = page.estimate.start();
        page.receive_estimate(seq, estimate_body(choice).unwrap(), Ok(estimate()));
    }

    /// Trocar de três repetições para uma durante a espera: a estimativa das três, que chega depois, não habilita o
    /// Começar com o teto delas.
    #[test]
    fn a_late_estimate_does_not_carry_the_cap_of_another_choice() {
        let mut page = NewRunUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(2, "req-7", None)));
        page.edit(Some(&overview()), |c| c.repeat = 3);
        let three = page.current(Some(&overview())).unwrap();
        page.estimate_scheduled();
        let asked = page.estimate.start();
        page.edit(Some(&overview()), |c| c.repeat = 1);
        let one = page.current(Some(&overview())).unwrap();
        page.estimate_scheduled();
        page.receive_estimate(asked, estimate_body(&three).unwrap(), Ok(Estimate { max_usd: Some(90.), ..estimate() }));
        assert_eq!(page.start_body(&one), None, "a resposta da escolha anterior não vale");
        let seq = page.estimate.start();
        page.receive_estimate(seq, estimate_body(&three).unwrap(), Ok(estimate()));
        assert_eq!(page.start_body(&one), None, "estimativa de outro corpo não habilita o Começar");
        answer_estimate(&mut page, &one);
        assert_eq!(page.start_body(&one).unwrap()["repeat"], 1);
    }

    /// Uma gravação ainda em voo no Começar pode responder depois do rascunho girado: o `request_id` novo fica, nas duas ordens.
    #[test]
    fn a_late_save_does_not_bring_back_the_draft_before_the_start() {
        for save_first in [true, false] {
            let mut page = NewRunUi::default();
            let seq = page.draft.start();
            page.receive_draft(seq, Ok(draft(3, "req-1", None)));
            let saving = page.edit(Some(&overview()), |c| c.repeat = 3).unwrap();
            let reread = page.draft.start();
            if save_first { page.saved(saving, draft(4, "req-1", None)); }
            assert!(!page.receive_draft(reread, Ok(draft(5, "req-2", None))) || page.choice.dirty);
            if !save_first { page.saved(saving, draft(4, "req-1", None)); }
            assert_eq!(page.draft.ok().map(|d| (d.revision, d.request_id.as_str())), Some((5, "req-2")), "gravação primeiro: {save_first}");
            assert!(!page.choice.dirty, "a edição gravada conta como gravada");
        }
    }

    /// A leitura que falha depois de a gravação confirmar não apaga a versão confirmada: o Começar segue com ela.
    #[test]
    fn a_failed_read_after_a_save_keeps_the_saved_draft() {
        let mut page = NewRunUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(3, "req-1", None)));
        let saving = page.edit(Some(&overview()), |c| c.repeat = 3).unwrap();
        let reread = page.draft.start();
        page.saved(saving, draft(4, "req-1", None));
        assert!(!page.receive_draft(reread, Err("caiu".into())));
        assert_eq!(page.draft.ok().map(|d| (d.revision, d.request_id.as_str())), Some((4, "req-1")));
    }

    /// Rodar só parte: os casos escolhidos vão na estimativa e no Começar; sem escolha, a suíte inteira.
    #[test]
    fn the_chosen_cases_go_in_the_estimate_and_read_in_words() {
        crate::i18n::english_in_this_thread(false);
        let mut choice = NewRunUi::default().current(Some(&overview())).unwrap();
        assert!(estimate_body(&choice).unwrap().get("cases").is_none());
        choice.cases = vec!["C-1".into(), "C-2".into()];
        assert_eq!(estimate_body(&choice).unwrap()["cases"], json!(["C-1", "C-2"]));
        assert_eq!(chosen_cases(&["C-1".to_owned()]), "1 tarefa escolhida: C-1");
        let many: Vec<String> = (1..=6).map(|n| format!("C-{n}")).collect();
        assert_eq!(chosen_cases(&many), "6 tarefas escolhidas: C-1, C-2, C-3, C-4 e mais 2");
    }

    /// Cada entrada de fora (Rodar de novo só este, repetir só os casos que diferem, Rodar… de um caso, Salvar e
    /// rodar…) só preenche a Nova rodada e troca para ela: nenhuma começa rodada.
    #[test]
    fn every_outside_entry_only_fills_the_new_run_and_never_starts() {
        let run = RunSummary { run_id: "r1".into(), suite_path: "/s/loja".into(), env: "user".into(), state: RunState::Done,
            competitors: vec![Competitor { id: "a".into(), name: "A".into(), ..Default::default() }, Competitor { id: "b".into(), name: "B".into(), ..Default::default() }], ..Default::default() };
        let exec = |case: &str, competitor: &str, pct: Option<f64>| Exec { exec_id: format!("{case}__{competitor}"), case: case.into(), competitor: competitor.into(),
            state: if pct.is_some() { ExecState::Done } else { ExecState::Failed }, pct, ..Default::default() };
        let dropped = exec("C-3", "b", None);
        let detail = RunDetail { execs: vec![exec("C-1", "a", Some(80.)), exec("C-1", "b", Some(60.)), exec("C-2", "a", Some(50.)), exec("C-2", "b", Some(50.)),
            exec("C-3", "a", Some(70.)), dropped.clone()], cases: ["C-1", "C-2", "C-3"].iter().map(|c| CaseInfo { case: (*c).into(), ..Default::default() }).collect(),
            ..Default::default() };
        let ids = vec!["a".to_owned(), "b".to_owned()];
        let differ = differing(&run, &case_rows(&detail, &ids, Category::All), &ids, ("a", "b")).unwrap();
        assert_eq!((differ.cases.clone(), differ.competitors.clone(), differ.env.clone()), (vec!["C-1".to_owned()], Some(ids.clone()), Some("user".to_owned())));
        let retry = retry_one(&run, &dropped);
        assert_eq!((retry.cases.clone(), retry.competitors.clone()), (vec!["C-3".to_owned()], Some(vec!["b".to_owned()])));
        let check = CaseCheck { case_id: "ESCRITO-1".into(), state: CheckPhase::Passed, ..Default::default() };
        let written = super::super::cases::written_case(&check, &CaseForm { suite: "/s/loja".into(), ..Default::default() }, vec!["b".into()]);
        let one = Prefill { suite: "/s/loja".into(), cases: vec!["C-2".into()], competitors: None, env: None };
        for fill in [retry, differ, one, written] {
            let mut page = PageUi::default();
            let seq = page.overview.start();
            page.receive_overview("pc", seq, Ok(overview()));
            let seq = page.new_run.draft.start();
            page.new_run.receive_draft(seq, Ok(draft(2, "req-1", None)));
            page.new_run.estimate.set(Ok(estimate()));
            page.prefill_new_run(fill.clone());
            assert_eq!(page.tab, Tab::NewRun);
            let choice = page.new_run.current(page.overview.ok()).unwrap();
            assert_eq!((&choice.suite, &choice.cases, choice.repeat), (&fill.suite, &fill.cases, 1));
            assert_eq!(choice.competitors, fill.competitors.clone().unwrap_or_else(|| vec!["a".to_owned()]), "sem lista, ficam os marcados");
            assert_eq!(choice.env, fill.env.clone().unwrap_or_else(|| "clean".to_owned()));
            assert!(!page.new_run.start.loading && page.new_run.start.value.is_none(), "nada começou: só o Começar manda o POST runs");
            assert_eq!(page.new_run.save_body().unwrap()["new_run"]["cases"], json!(fill.cases), "a escolha vai para o rascunho do servidor");
        }
        assert!(differing(&run, &case_rows(&RunDetail::default(), &ids, Category::All), &ids, ("a", "b")).is_none(), "sem caso diferente, nada a repetir");
    }

    #[test]
    fn an_active_run_answer_takes_the_page_to_it() {
        let mut page = PageUi::default();
        page.tab = Tab::NewRun;
        assert_eq!(page.start_answered(Err(Some("bench_estimate_refused"))), None);
        assert_eq!(page.tab, Tab::NewRun, "outra recusa fica na aba, com o motivo");
        assert!(page.start_answered(Err(Some("bench_run_active"))).is_some());
        assert_eq!((page.tab, page.open_run.clone(), page.landing), (Tab::Runs, None, true), "vai para a que estiver andando");
        page.tab = Tab::NewRun;
        assert!(page.start_answered(Ok(Some("r7".into()))).is_some());
        assert_eq!((page.tab, page.open_run.as_deref()), (Tab::Runs, Some("r7")));
    }

    #[test]
    fn the_time_and_the_price_say_when_they_are_only_a_floor() {
        crate::i18n::english_in_this_thread(false);
        let e = |time_s: Option<f64>, time_unestimated: u32| Estimate { time_s, time_unestimated, ..Default::default() };
        assert_eq!(time_ahead(&e(Some(6000.), 2)), "mais de 1h40");
        assert_eq!(time_ahead(&e(Some(3300.), 0)), "cerca de 55 min");
        assert_eq!(time_ahead(&e(None, 4)), crate::i18n::tr("bench_new_time_unknown"));
        let c = |usd: f64, unestimated: u32| EstimateCompetitor { usd, unestimated, ..Default::default() };
        assert_eq!((cost_line(&c(19.03, 1)), cost_line(&c(11.49, 0))), ("mais de US$ 19,03".to_owned(), "US$ 11,49".to_owned()));
        assert_eq!(cost_line(&c(0., 2)), crate::i18n::tr("bench_new_cost_unknown"));
    }

    #[test]
    fn the_balance_says_whether_the_account_holds_the_comparison() {
        let account = |now: Option<f64>, after: Option<f64>| EstimateAccount { pct_now: now, pct_after: after, ..Default::default() };
        assert_eq!(balance(&account(Some(49.), Some(58.)), false), Balance::Fits);
        assert_eq!(balance(&account(Some(80.), Some(97.)), false), Balance::Tight);
        assert_eq!(balance(&account(Some(49.), Some(58.)), true), Balance::Empty, "a janela de agora acabou, mesmo com semana sobrando");
        assert_eq!(balance(&account(Some(49.), None), false), Balance::Unread, "sem medida anterior não promete que cabe");
        assert_eq!(balance(&account(Some(100.), None), false), Balance::Tight, "uso que não é o da conta do agente avisa, sem prender");
    }

    /// Sem a pasta do repositório o Começar espera por ela, e a escrita vai no pedido; a recusa não mostra o erro do sistema.
    #[test]
    fn a_missing_clone_waits_for_the_folder_and_sends_it() {
        let mut page = NewRunUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(2, "req-7", None)));
        page.edit(Some(&overview()), |c| c.repeat = 1);
        let choice = page.current(Some(&overview())).unwrap();
        page.estimate_scheduled();
        let seq = page.estimate.start();
        page.receive_estimate(seq, estimate_body(&choice).unwrap(), Ok(Estimate { missing_repos: vec!["loja".into()], ..estimate() }));
        assert_eq!(page.start_body(&choice), None);
        page.clones.insert("loja".into(), "  ".into());
        assert_eq!(page.start_body(&choice), None);
        page.clones.insert("loja".into(), " /clones/loja ".into());
        assert_eq!(page.start_body(&choice).unwrap()["repos"], json!({"loja": "/clones/loja"}));
    }

    /// O competidor que o servidor acabou de criar aparece antes de a lista ser relida; o que saiu dela é dito.
    #[test]
    fn a_new_agent_shows_before_the_list_is_read_again() {
        let mut page = NewRunUi::default();
        let entry = |id: &str| CompetitorEntry { id: id.into(), ..Default::default() };
        assert!(!page.gone("a"), "sem a lista ainda não dá para dizer");
        page.competitors.set(Ok(CompetitorList { competitors: vec![entry("a")], ..Default::default() }));
        page.learn(entry("novo"));
        assert!(page.entry("a").is_some() && page.entry("novo").is_some());
        assert!(!page.gone("novo") && page.gone("sumiu"));
    }

    #[test]
    fn dates_read_as_today_or_the_day() {
        crate::i18n::english_in_this_thread(false);
        let now = 1_766_350_000.;
        assert!(short_date(now, now).starts_with("hoje às "));
        assert!(!short_date(now + 5. * 86_400., now).contains("hoje"));
    }

    #[test]
    fn a_competitor_reads_by_its_name_and_effort() {
        crate::i18n::english_in_this_thread(false);
        let named = super::CompetitorEntry { name: "Claude Code · Opus 5.5".into(), harness: "claude".into(), model: "claude-opus-5-5".into(), effort: Some("high".into()), ..Default::default() };
        assert_eq!(super::competitor_label(&named), "Claude Code · Opus 5.5 · alto");
        let bare = super::CompetitorEntry { harness: "codex".into(), model: "gpt-x".into(), ..Default::default() };
        assert_eq!(super::competitor_label(&bare), "Codex · gpt-x");
    }
}
