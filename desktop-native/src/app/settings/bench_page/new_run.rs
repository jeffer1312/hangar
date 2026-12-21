//! Aba Nova rodada: suíte, tipo de caso, competidores, ambiente, repetições e a prova final escondida, com a
//! estimativa ao lado. As escolhas moram no rascunho do servidor, gravado pouco depois de cada mudança e relido ao
//! abrir; o Começar manda o `request_id` desse rascunho, e dois cliques ou dois aparelhos dão uma rodada só.
use super::*;
use super::super::page_kit::{money, seg, seg_option};
use super::result::{bench_card, env_label, usd};
use crate::api::bench::{CompetitorEntry, CompetitorList, Draft, Estimate, EstimateAccount, NewRunChoice, Overview};
use gpui_kit::component::checkbox::Checkbox;
use serde_json::{Value, json};
use std::time::Duration;

const SAVE_AFTER: Duration = Duration::from_millis(600);
const ESTIMATE_AFTER: Duration = Duration::from_millis(400);
const ENVS: [&str; 3] = ["clean", "user_no_memory", "user"];
pub(super) const DEFAULT_ENV: &str = "user_no_memory";
/// Cada competidor trabalha ao mesmo tempo, até este limite de sessões abertas na máquina.
const MAX_PARALLEL: usize = 4;
/// A partir daqui a semana da assinatura pede atenção.
const LOW_WEEK: f64 = 85.;
const ASIDE_WIDTH: f32 = 380.;

/// O estado da aba; o que vale está no servidor, aqui fica a cópia da tela e as esperas.
#[derive(Default)]
pub(in crate::app) struct NewRunUi {
    draft: Remote<Draft>,
    draft_for: Option<u64>,
    /// A escolha da tela; sem mudança daqui, a do rascunho.
    choice: Option<NewRunChoice>,
    /// Mudança ainda não gravada no servidor.
    dirty: bool,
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
    pub(super) form: super::competitor_form::CompetitorForm,
}

/// A última rodada da suíte, a mais nova primeiro na lista.
fn last_run<'a>(overview: Option<&'a Overview>, suite: &str) -> Option<&'a crate::api::bench::RunSummary> {
    overview?.runs.iter().find(|run| run.suite_path == suite)
}

/// O ambiente da última rodada da suíte.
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
    pub(super) fn opened(&mut self) { (self.draft_for, self.competitors_for, self.estimate_for) = (None, None, None); }

    /// O rascunho chegou. A escolha do servidor vale, salvo mudança daqui ainda não gravada: `true` = gravar de novo
    /// sobre a versão que chegou.
    pub(super) fn receive_draft(&mut self, seq: u64, result: Result<Draft, String>) -> bool {
        if older_draft(&mut self.draft, seq, &result) { return false; }
        if !self.draft.finish(seq, result) { return false; }
        let Some(draft) = self.draft.ok() else { return false };
        if self.dirty { return true; }
        self.choice = draft.new_run.clone();
        false
    }

    /// A escolha mostrada: a da tela, a do rascunho ou a padrão.
    pub(super) fn current(&self, overview: Option<&Overview>) -> Option<NewRunChoice> {
        let base = self.choice.clone().or_else(|| default_choice(overview?))?;
        Some(complete(base, overview))
    }

    /// Muda a escolha e marca para gravar; devolve o número da gravação que a espera vai conferir.
    pub(super) fn edit(&mut self, overview: Option<&Overview>, change: impl FnOnce(&mut NewRunChoice)) -> Option<u64> {
        let mut choice = self.current(overview)?;
        change(&mut choice);
        self.choice = Some(choice);
        self.dirty = true;
        self.save_seq += 1;
        Some(self.save_seq)
    }

    /// O corpo do `PUT draft`, sobre a versão lida; sem rascunho lido ou sem mudança, nada.
    pub(super) fn save_body(&self) -> Option<Value> {
        let draft = self.draft.ok().filter(|_| self.dirty)?;
        Some(json!({"expected_revision": draft.revision, "new_run": self.choice}))
    }

    /// A gravação `seq` voltou com o rascunho novo; mudança feita depois continua pendente.
    pub(super) fn saved(&mut self, seq: u64, draft: Draft) {
        install_draft(&mut self.draft, draft);
        self.save_error = None;
        if seq == self.save_seq { self.dirty = false; }
    }

    /// Troca a escolha pelo que a entrada de fora pediu e marca para gravar; nunca começa nada.
    pub(super) fn prefill(&mut self, overview: Option<&Overview>, fill: Prefill) -> u64 {
        let mut choice = self.current(overview).unwrap_or_default();
        choice.suite = fill.suite;
        choice.cases = fill.cases;
        (choice.category, choice.repeat, choice.holdout) = ("all".into(), 1, false);
        if let Some(competitors) = fill.competitors { choice.competitors = competitors; }
        if let Some(env) = fill.env.filter(|env| ENVS.contains(&env.as_str())) { choice.env = env; }
        self.choice = Some(complete(choice, overview));
        self.dirty = true;
        self.save_seq += 1;
        self.save_seq
    }

    pub(super) fn form_busy(&self) -> bool { self.form.busy() }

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
        Some(body)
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

    /// O Começar respondeu. Começou, ou já havia rodada neste servidor (`409 bench_run_active`): a tela vai para o
    /// andamento dela, com o aviso devolvido.
    pub(super) fn start_answered(&mut self, ok: bool, code: Option<&str>) -> Option<String> {
        let text = if ok { tr("bench_new_started") } else if code == Some("bench_run_active") { tr("bench_new_already_running") } else { return None };
        self.show_live();
        Some(text)
    }
}

/// "1 caso escolhido: A" ou "3 casos escolhidos: A, B, C"; muitos, os primeiros e quantos faltam.
pub(super) fn chosen_cases(cases: &[String]) -> String {
    const SHOWN: usize = 4;
    let mut names = cases.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if cases.len() > SHOWN { names.push_str(&tr("bench_new_cases_more").replace("{n}", &(cases.len() - SHOWN).to_string())); }
    let key = if cases.len() == 1 { "bench_new_cases_one" } else { "bench_new_cases_many" };
    tr(key).replace("{n}", &cases.len().to_string()).replace("{casos}", &names)
}

/// "~55 min" ou "~1h40".
pub(super) fn duration(seconds: f64) -> String {
    let minutes = (seconds.max(0.) / 60.).round() as u64;
    if minutes < 60 { tr("bench_about_min").replace("{n}", &minutes.max(1).to_string()) }
    else { tr("bench_about_hours").replace("{h}", &(minutes / 60).to_string()).replace("{m}", &format!("{:02}", minutes % 60)) }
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
    let harness = match c.harness.as_str() { "claude" => "Claude Code", "codex" => "Codex", "antigravity" => "Antigravity", other => other };
    [Some(harness.to_owned()), c.engine.clone(), Some(c.model.clone()), c.effort.as_deref().map(effort_label)]
        .into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// A última parte do caminho da conta (`claude:/home/x/.claude-y` → `.claude-y`).
fn short_account(account: &str) -> String {
    let path = account.split_once(':').map_or(account, |(_, path)| path).trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().filter(|part| !part.is_empty()).unwrap_or(path).to_owned()
}

/// "19,03", "19,03 + 1 sem base" ou "sem base".
fn with_gaps(value: Option<String>, gaps: u32) -> String {
    match (value, gaps) {
        (Some(value), 0) => value,
        (Some(value), n) => tr("bench_new_plus_gaps").replace("{valor}", &value).replace("{n}", &n.to_string()),
        (None, _) => tr("bench_new_no_basis"),
    }
}

/// Uma linha da tabela por competidor do cartão "Antes de começar".
#[derive(Debug, PartialEq)]
pub(super) struct CostLine { pub name: String, pub usd: String, pub time: String }

pub(super) fn cost_lines(estimate: &Estimate, name: &dyn Fn(&str) -> String) -> Vec<CostLine> {
    estimate.competitors.iter().map(|c| {
        let priced = (c.usd > 0. || c.unestimated == 0).then(|| money(c.usd));
        CostLine { name: name(&c.id), usd: with_gaps(priced, c.unestimated), time: with_gaps(c.agent_s.map(duration), c.time_unestimated) }
    }).collect()
}

/// A semana de uma assinatura no cartão.
#[derive(Debug, PartialEq)]
pub(super) struct WeekLine { pub label: String, pub now: Option<f64>, pub after: Option<f64>, pub text: String, pub note: Option<String>, pub warn: bool }

fn when(ts: f64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0).map(|at| at.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string()).unwrap_or_default()
}

pub(super) fn week_line(account: &EstimateAccount) -> WeekLine {
    let provider = match account.provider.as_deref() { Some("claude") => "Claude", Some("codex") => "Codex", Some("antigravity") => "Antigravity", _ => "" };
    let label = if account.default && account.label.is_none() { tr("bench_week_default").replace("{provedor}", provider) }
        else { tr("bench_week_account").replace("{conta}", &account.label.clone().unwrap_or_else(|| short_account(&account.account))) };
    let text = match (account.pct_now, account.pct_after) {
        (Some(now), Some(after)) => tr("bench_week_now_after").replace("{agora}", &format!("{}%", now.round())).replace("{depois}", &format!("{}%", after.round())),
        (Some(now), None) => tr("bench_week_now_no_basis").replace("{agora}", &format!("{}%", now.round())),
        _ => tr("bench_week_unread"),
    };
    let top = account.pct_after.or(account.pct_now);
    let warn = top.is_some_and(|pct| pct >= LOW_WEEK);
    let renews = account.reset_ts.map(when);
    let note = if warn {
        let left = (100. - top.unwrap_or(100.)).max(0.).round();
        let key = if top.is_some_and(|pct| pct > 100.) { "bench_week_over" } else { "bench_week_low" };
        let at = renews.clone().map(|at| tr("bench_week_until").replace("{quando}", &at)).unwrap_or_default();
        Some(tr(key).replace("{n}", &left.to_string()).replace("{quando}", &at))
    } else {
        renews.map(|at| tr("bench_week_renews").replace("{quando}", &at))
    };
    WeekLine { label, now: account.pct_now, after: account.pct_after, text, note, warn }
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

/// A barra da semana: o que já foi e, mais claro, o que a rodada deve somar.
fn week_meter(now: Option<f64>, after: Option<f64>, warn: bool) -> Div {
    let color = if warn { theme::warning_text() } else { theme::accent() };
    let share = |pct: f64| (pct / 100.).clamp(0., 1.) as f32;
    let now = now.map(share);
    let extra = now.zip(after.map(share)).map(|(now, after)| (now, (after - now).max(0.)));
    div().relative().w_full().h(px(6.)).mt(px(6.)).rounded_full().bg(theme::hover())
        .children(now.map(|now| div().absolute().left_0().top_0().h_full().w(relative(now)).rounded_full().bg(color)))
        .children(extra.map(|(now, extra)| div().absolute().top_0().h_full().left(relative(now)).w(relative(extra)).bg(color.opacity(0.45))))
}

impl Hangar {
    pub(super) fn bench_overview(&self) -> Option<&Overview> { self.settings_ui.bench.overview.ok() }

    fn load_bench_draft(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.new_run;
        page.draft_for = Some(self.connection);
        let seq = page.draft.start();
        self.server_get(vec!["bench".into(), "draft".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Draft>(v).map_err(|_| tr("invalid_response")));
            if this.settings_ui.bench.new_run.receive_draft(seq, result) { this.save_bench_draft(cx); }
            cx.notify();
        });
    }

    /// Grava a escolha; uma gravação por vez, e a que chega depois de outra parte da versão que ela devolveu.
    fn save_bench_draft(&mut self, cx: &mut Context<Self>) {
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
                        let again = page.dirty;
                        this.settings_ui.bench.cases.draft_moved(draft);
                        if again { this.save_bench_draft(cx); }
                    }
                    Err(_) => page.save_error = Some(tr("invalid_response")),
                },
                // Outro aparelho gravou antes: relê e grava esta escolha por cima da versão nova.
                Err(error) if error.code.as_deref() == Some("bench_draft_conflict") => this.load_bench_draft(cx),
                Err(error) => page.save_error = Some(failure(&error)),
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

    fn save_bench_choice_later(&mut self, seq: u64, cx: &mut Context<Self>) {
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
        if page.start.loading { return; }
        let Some(body) = page.current(overview.as_ref()).and_then(|choice| page.start_body(&choice)) else { return };
        let seq = page.start.start();
        self.bench_send(reqwest::Method::POST, &["bench", "runs"], Some(body), cx, move |this: &mut Self, result, cx| {
            let page = &mut this.settings_ui.bench;
            let code = result.as_ref().err().and_then(|error| error.code.clone());
            let ok = result.is_ok();
            if !page.new_run.start.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if let Some(text) = page.start_answered(ok, code.as_deref()) {
                page.toast.show(text, cx);
                // O rascunho girou o `request_id` para a próxima rodada.
                this.load_bench_draft(cx);
                this.load_bench_overview(cx);
            }
            cx.notify();
        });
    }

    pub(super) fn render_bench_new_run(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, Option<AnyElement>) {
        let connection = self.connection;
        if self.settings_ui.bench.new_run.draft_for != Some(connection) { self.load_bench_draft(cx); }
        let top = div().mt(px(20.)).flex().flex_col().gap(px(16.));
        let overview = self.bench_overview().cloned();
        let page = &self.settings_ui.bench.new_run;
        let draft_error = page.draft.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.draft.loading).cloned();
        if let Some(error) = draft_error.filter(|_| page.draft.ok().is_none()) {
            return (top.child(settings_alert_banner(theme::Alert::Danger, error)).child(div().flex().child(self.bench_retry("bench-retry-draft", cx))).into_any_element(), None);
        }
        let Some(choice) = page.current(overview.as_ref()) else {
            let text = if overview.is_none() || page.draft.ok().is_none() { tr("loading") } else { tr("bench_new_no_suite") };
            return (top.child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(text)).into_any_element(), None);
        };
        if page.competitors_for != Some((connection, choice.suite.clone())) { self.load_bench_competitors(choice.suite.clone(), cx); }
        let body = estimate_body(&choice);
        if let Some(body) = body.clone() && self.settings_ui.bench.new_run.estimate_for != Some((connection, body.clone())) {
            self.schedule_bench_estimate(body, cx);
        }
        let form = self.bench_competitor_form(window, cx);
        let left = self.bench_new_choices(&choice, overview.as_ref(), form, window, cx);
        let aside = self.bench_new_estimate(server, &choice, body.is_some(), cx);
        (top.child(left).into_any_element(), Some(aside))
    }

    fn bench_new_choices(&self, choice: &NewRunChoice, overview: Option<&Overview>, form: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.new_run;
        let suites = overview.map(|o| o.suites.clone()).unwrap_or_default();
        let suite_rows = suites.iter().enumerate().map(|(ix, suite)| {
            let on = suite.path == choice.suite;
            let path = suite.path.clone();
            let counts = tr("bench_new_suite_counts").replace("{n}", &suite.cases.to_string()).replace("{front}", &suite.front.to_string()).replace("{back}", &suite.back.to_string());
            let last = last_run(overview, &suite.path).map(|run| tr("bench_new_suite_last").replace("{quando}", &super::result::run_when(run.created_ts)));
            Press::new(SharedString::from(format!("bench-new-suite-{ix}"))).selected(on).w_full().flex().items_center().gap(px(10.)).px(px(12.)).py(px(9.)).mb(px(6.))
                .rounded(px(10.)).border_1().border_color(if on { theme::accent() } else { theme::border() }).when(on, |el| el.bg(theme::accent_dim()))
                .cursor_pointer().hover(|s| s.bg(theme::hover())).focus_visible(|s| s.border_color(theme::accent_focus()))
                .child(div().size(px(14.)).flex_shrink_0().rounded_full().border_1().border_color(if on { theme::accent() } else { theme::border_strong() })
                    .flex().items_center().justify_center().when(on, |el| el.child(div().size(px(6.)).rounded_full().bg(theme::accent()))))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(suite.name.clone()))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).child(counts)))
                .children(last.map(|text| div().flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(text)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let path = path.clone();
                    this.edit_bench_choice(move |c| { c.suite = path; c.category = "all".into(); c.cases.clear(); }, cx);
                }))
                .into_any_element()
        }).collect::<Vec<_>>();
        let current = suites.iter().find(|s| s.path == choice.suite);
        let (all, back, front) = current.map_or((0, 0, 0), |s| (s.cases, s.back, s.front));
        let category = seg([("all", "bench-new-cat-all", tr("bench_cat_all"), all), ("back", "bench-new-cat-back", tr("bench_cat_back"), back),
            ("front", "bench-new-cat-front", tr("bench_cat_front"), front)].into_iter().map(|(value, id, text, n)| {
            seg_option(SharedString::from(id), format!("{text} · {n}"), choice.category == value, n == 0 && value != "all", window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_choice(move |c| c.category = value.into(), cx)))
                .into_any_element()
        }).collect());
        let chosen = (!choice.cases.is_empty()).then(|| div().mt(px(8.)).flex().flex_wrap().items_center().gap(px(8.)).text_size(px(12.5))
            .child(chrome::small_icon(IconName::ListChecks, 14., theme::accent_text()))
            .child(div().text_color(theme::text()).whitespace_normal().child(chosen_cases(&choice.cases)))
            .child(Press::new("bench-new-cases-clear").text_color(theme::accent_text()).cursor_pointer()
                .hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
                .child(tr("bench_new_cases_clear"))
                .on_click(cx.listener(|this, _, _, cx| this.edit_bench_choice(|c| c.cases.clear(), cx)))));
        let estimate = page.estimate.ok();
        let competitors = match &page.competitors.value {
            Some(Ok(list)) if list.competitors.is_empty() => vec![div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal()
                .child(list.error.clone().unwrap_or_else(|| tr("bench_new_no_competitors").replace("{arquivo}", &list.file))).into_any_element()],
            Some(Ok(list)) => list.competitors.iter().enumerate().map(|(ix, c)| {
                let on = choice.competitors.contains(&c.id);
                let fits = c.envs.is_empty() || c.envs.contains(&choice.env);
                let mut sub = vec![c.account.as_deref().map_or_else(|| tr("bench_new_default_account"), |a| tr("bench_new_account").replace("{conta}", &short_account(a))),
                    tr(if c.ran_suite { "bench_new_ran_suite" } else { "bench_new_never_ran" })];
                if !fits {
                    let envs = c.envs.iter().map(|e| env_label(e)).collect::<Vec<_>>().join(", ");
                    sub.push(tr("bench_new_env_only").replace("{ambientes}", &envs));
                }
                let gaps = estimate.filter(|_| on).and_then(|e| e.competitors.iter().find(|row| row.id == c.id)).map_or(0, |row| row.unestimated);
                if gaps > 0 { sub.push(tr("bench_new_comp_no_basis")); }
                let id = c.id.clone();
                let check = Checkbox::new(SharedString::from(format!("bench-new-comp-{ix}"))).checked(on).disabled(!on && !fits)
                    .accessibility_label(competitor_label(c))
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        let (id, checked) = (id.clone(), *checked);
                        this.edit_bench_choice(move |c| {
                            c.competitors.retain(|known| known != &id);
                            if checked { c.competitors.push(id); }
                        }, cx);
                    }));
                let (id, name) = (c.id.clone(), competitor_label(c));
                let remove = (!c.ran).then(|| Button::new(SharedString::from(format!("bench-new-comp-remove-{ix}"))).ghost().small()
                    .icon(IconName::Trash).accessibility_label(tr("bench_comp_remove").replace("{nome}", &name)).tooltip(tr("bench_comp_remove").replace("{nome}", &name))
                    .disabled(page.form_busy())
                    .on_click(cx.listener(move |this, _, window, cx| this.ask_remove_competitor(id.clone(), name.clone(), window, cx))));
                option_row(check, competitor_label(c), Some(sub.join(" · ")), !fits || gaps > 0).children(remove).into_any_element()
            }).collect(),
            Some(Err(error)) if !page.competitors.loading => vec![settings_alert_banner(theme::Alert::Danger, error.clone()).into_any_element()],
            _ => vec![div().text_size(px(12.5)).text_color(theme::muted()).child(tr("loading")).into_any_element()],
        };
        let env = seg(ENVS.iter().map(|value| {
            let value = *value;
            seg_option(SharedString::from(format!("bench-new-env-{value}")), tr(&format!("bench_new_env_{value}")), choice.env == value, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_choice(move |c| c.env = value.into(), cx)))
                .into_any_element()
        }).collect()).flex_wrap().flex_shrink(1.).min_w_0();
        let env_hint = match last_env(overview, &choice.suite) {
            Some(last) if last == choice.env => format!("{} {}", tr("bench_new_env_same"), tr("bench_new_env_hint")),
            _ => tr("bench_new_env_hint"),
        };
        let repeat = seg([(1, "bench-new-repeat-1", tr("bench_new_repeat_one")), (3, "bench-new-repeat-3", tr("bench_new_repeat_three"))].into_iter().map(|(n, id, text)| {
            seg_option(SharedString::from(id), text, choice.repeat == n, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_choice(move |c| c.repeat = n, cx)))
                .into_any_element()
        }).collect());
        let visual = option_row(Checkbox::new("bench-new-visual").checked(false).disabled(true).accessibility_label(tr("bench_new_visual")),
            tr("bench_new_visual"), Some(tr("bench_new_visual_later")), false);
        let holdout = option_row(Checkbox::new("bench-new-holdout").checked(choice.holdout).accessibility_label(tr("bench_new_holdout"))
            .on_click(cx.listener(|this, checked: &bool, _, cx| { let on = *checked; this.edit_bench_choice(move |c| c.holdout = on, cx); })),
            tr("bench_new_holdout"), Some(tr("bench_new_holdout_sub")), false);
        let save_error = page.save_error.clone().map(|e| tr("bench_new_save_failed").replace("{erro}", &e));
        bench_card().child(div().px(px(20.)).pt(px(16.)).pb(px(18.)).flex().flex_col()
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_new_what")))
            .children(save_error.map(|e| div().mt(px(10.)).child(settings_alert_banner(theme::Alert::Danger, e))))
            .child(label(tr("bench_new_suite")))
            .children(suite_rows)
            .child(label(tr("bench_new_category")))
            .child(div().flex().child(category))
            .children(chosen)
            .child(label(tr("bench_new_competitors")))
            .child(hint(tr("bench_new_competitors_hint")).mt(px(-4.)).mb(px(8.)))
            .children(competitors)
            .child(div().mt(px(2.)).child(form))
            .child(label(tr("bench_new_env")))
            .child(div().flex().child(env))
            .child(hint(env_hint))
            .child(label(tr("bench_new_repeat")))
            .child(div().flex().child(repeat))
            .child(label(tr("bench_new_options")))
            .child(visual)
            .child(holdout))
    }

    fn bench_new_estimate(&self, server: &str, choice: &NewRunChoice, asked: bool, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.settings_ui.bench.new_run;
        let names: std::collections::HashMap<String, String> = page.competitors.ok().map(|list| list.competitors.iter()
            .map(|c| (c.id.clone(), competitor_label(c))).collect()).unwrap_or_default();
        let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_owned());
        let mut card = div().flex().flex_col().gap(px(4.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_new_before")));
        let estimate = page.estimate.ok().filter(|_| asked);
        if !asked {
            card = card.child(hint(tr("bench_new_pick_competitor")));
        } else if let Some(Err(error)) = page.estimate.value.as_ref().filter(|_| !page.estimate.loading) {
            card = card.child(div().mt(px(8.)).child(settings_alert_banner(theme::Alert::Danger, error.clone())));
        } else if let Some(e) = estimate {
            let total = if e.total_usd <= 0. && e.unestimated > 0 { tr("bench_new_no_basis") } else { usd(e.total_usd) };
            let mut cost_sub = tr("bench_new_cost_sub").replace("{teto}", &e.max_usd.map(usd).unwrap_or_default());
            if e.unestimated > 0 && e.total_usd > 0. { cost_sub.push_str(&tr("bench_new_cost_gaps").replace("{n}", &e.unestimated.to_string())); }
            let time = e.time_s.map_or_else(|| tr("bench_new_no_basis"), duration);
            let together = tr("bench_new_parallel").replace("{n}", &e.parallel.max(1).to_string());
            let big = |value: String, sub: String, size: f32| div().flex().flex_col().gap(px(2.))
                .child(div().text_size(px(size)).font_weight(FontWeight::BOLD).text_color(theme::text()).child(value))
                .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(sub));
            // O cartão mora na coluna estreita ao lado: números e linhas empilham em vez de dividir a largura.
            card = card.child(div().mt(px(10.)).flex().flex_col().gap(px(10.)).child(big(total, cost_sub, 26.)).child(big(time, together, 20.)));
            let lines = cost_lines(e, &name);
            card = card.child(div().mt(px(12.)).flex().flex_col()
                .child(div().pb(px(6.)).border_b_1().border_color(theme::border()).text_size(px(11.5)).text_color(theme::faint())
                    .child(format!("{} · {} · {}", tr("bench_new_col_competitor"), tr("bench_new_col_usd"), tr("bench_new_col_time"))))
                .children(lines.into_iter().map(|line| div().flex().flex_col().gap(px(2.)).py(px(7.)).border_b_1().border_color(theme::border())
                    .child(div().text_size(px(12.5)).text_color(theme::text()).whitespace_normal().child(line.name))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal()
                        .child(if line.usd.starts_with(|c: char| c.is_ascii_digit()) { format!("{} {} · {}", tr("bench_new_col_usd"), line.usd, line.time) } else { format!("{} · {}", line.usd, line.time) })))));
            let gaps = e.unestimated > 0 || e.time_unestimated > 0;
            card = card.child(hint(if gaps { format!("{} {}", tr("bench_new_basis_note"), tr("bench_new_no_basis_note")) } else { tr("bench_new_basis_note") }));
            if let Some(n) = e.holdout_cases.filter(|_| choice.holdout) {
                card = card.child(hint(tr("bench_new_holdout_note").replace("{n}", &n.to_string())));
            }
            card = card.child(label(tr("bench_new_week")));
            if let Some(error) = &e.quota_error { card = card.child(hint(tr("bench_new_week_error").replace("{erro}", error))); }
            if e.accounts.is_empty() && e.quota_error.is_none() { card = card.child(hint(tr("bench_new_week_none"))); }
            for account in &e.accounts {
                let line = week_line(account);
                let color = if line.warn { theme::warning_text() } else { theme::text() };
                card = card.child(div().mb(px(10.)).flex().flex_col()
                    .child(div().flex().items_center().gap(px(8.)).text_size(px(12.5))
                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text()).child(line.label.clone()))
                        .child(div().flex_shrink_0().text_color(color).child(line.text.clone())))
                    .child(week_meter(line.now, line.after, line.warn))
                    .children(line.note.clone().map(|note| div().mt(px(4.)).text_size(px(11.5)).whitespace_normal()
                        .text_color(if line.warn { theme::warning_text() } else { theme::faint() }).child(note))));
            }
        } else {
            card = card.child(div().mt(px(8.)).text_size(px(13.)).text_color(theme::muted()).child(tr("loading")));
        }
        let active = self.settings_ui.bench.pill(server).is_some();
        let start_error = page.start.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.start.loading).cloned();
        let ready = page.start_body(choice).is_some() && estimate.is_some() && !page.estimate.loading;
        let button = if active {
            Button::new("bench-new-go-live").primary().icon(IconName::Play).label(tr("bench_new_see_live")).w_full()
                .on_click(cx.listener(|this, _, _, cx| { this.settings_ui.bench.show_live(); cx.notify(); }))
        } else {
            Button::new("bench-new-start").primary().icon(IconName::Play).label(tr("bench_new_start")).w_full().disabled(!ready || page.start.loading)
                .on_click(cx.listener(|this, _, _, cx| this.start_bench_run(cx)))
        };
        let card = card
            .children(start_error.map(|e| div().mt(px(10.)).child(settings_alert_banner(theme::Alert::Danger, e))))
            .child(div().mt(px(16.)).flex().child(button))
            .child(div().mt(px(8.)).text_size(px(11.5)).text_color(theme::faint()).text_center().whitespace_normal().child(tr("bench_new_isolated")));
        div().id("bench-new-estimate").w(px(ASIDE_WIDTH)).flex_shrink_0().h_full().overflow_y_scroll().border_l_1().border_color(theme::border())
            .bg(theme::settings_panel()).px(px(20.)).py(px(20.)).child(card).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{CostLine, NewRunUi, Prefill, chosen_cases, cost_lines, estimate_body, week_line};
    use super::super::{PageUi, Tab};
    use super::super::detail::retry_one;
    use super::super::result::{Category, case_rows, differing};
    use crate::api::bench::{CaseCheck, CaseForm, CaseInfo, CheckPhase, Competitor, Draft, Estimate, EstimateAccount, EstimateCompetitor, Exec, ExecState,
        NewRunChoice, Overview, RunDetail, RunState, RunSummary, Suite};
    use serde_json::json;

    fn overview() -> Overview {
        let run = RunSummary { run_id: "r1".into(), suite_path: "/s/loja".into(), env: "clean".into(), state: RunState::Done,
            competitors: vec![Competitor { id: "a".into(), name: "A".into() }], ..Default::default() };
        Overview { active: None, runs: vec![run], suites: vec![Suite { path: "/s/loja".into(), name: "loja".into(), cases: 6, front: 3, back: 3 }], ..Default::default() }
    }

    fn draft(revision: u64, request_id: &str, new_run: Option<NewRunChoice>) -> Draft { Draft { revision, request_id: request_id.into(), new_run, case: None } }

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
            assert!(!page.receive_draft(reread, Ok(draft(5, "req-2", None))) || page.dirty);
            if !save_first { page.saved(saving, draft(4, "req-1", None)); }
            assert_eq!(page.draft.ok().map(|d| (d.revision, d.request_id.as_str())), Some((5, "req-2")), "gravação primeiro: {save_first}");
            assert!(!page.dirty, "a edição gravada conta como gravada");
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
        assert_eq!(chosen_cases(&["C-1".to_owned()]), "1 caso escolhido: C-1");
        let many: Vec<String> = (1..=6).map(|n| format!("C-{n}")).collect();
        assert_eq!(chosen_cases(&many), "6 casos escolhidos: C-1, C-2, C-3, C-4 e mais 2");
    }

    /// Cada entrada de fora (Rodar de novo só este, repetir só os casos que diferem, Rodar… de um caso, Salvar e
    /// rodar…) só preenche a Nova rodada e troca para ela: nenhuma começa rodada.
    #[test]
    fn every_outside_entry_only_fills_the_new_run_and_never_starts() {
        let run = RunSummary { run_id: "r1".into(), suite_path: "/s/loja".into(), env: "user".into(), state: RunState::Done,
            competitors: vec![Competitor { id: "a".into(), name: "A".into() }, Competitor { id: "b".into(), name: "B".into() }], ..Default::default() };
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
        assert_eq!(page.start_answered(false, Some("bench_estimate_refused")), None);
        assert_eq!(page.tab, Tab::NewRun, "outra recusa fica na aba, com o motivo");
        assert!(page.start_answered(false, Some("bench_run_active")).is_some());
        assert_eq!(page.tab, Tab::Result);
        page.tab = Tab::NewRun;
        assert!(page.start_answered(true, None).is_some());
        assert_eq!(page.tab, Tab::Result);
    }

    #[test]
    fn the_estimate_says_without_basis_in_words() {
        crate::i18n::english_in_this_thread(false);
        let e = Estimate { competitors: vec![
            EstimateCompetitor { id: "a".into(), usd: 19.03, unestimated: 1, agent_s: Some(3300.), ..Default::default() },
            EstimateCompetitor { id: "b".into(), usd: 0., unestimated: 2, agent_s: None, time_unestimated: 2, ..Default::default() },
            EstimateCompetitor { id: "c".into(), usd: 11.49, agent_s: Some(6000.), ..Default::default() },
        ], ..Default::default() };
        let lines = cost_lines(&e, &|id| id.to_uppercase());
        assert_eq!(lines[0], CostLine { name: "A".into(), usd: "19,03 + 1 sem base".into(), time: "~55 min".into() });
        assert_eq!(lines[1], CostLine { name: "B".into(), usd: "sem base".into(), time: "sem base".into() });
        assert_eq!((lines[2].usd.as_str(), lines[2].time.as_str()), ("11,49", "~1h40"));
        let low = week_line(&EstimateAccount { account: "codex:/h/.codex".into(), provider: Some("codex".into()), pct_now: Some(92.), pct_after: Some(93.), ..Default::default() });
        assert!(low.warn && low.text == "92% → ~93%" && low.note.as_deref().is_some_and(|n| n.contains("~7%")), "{low:?}");
        let unknown = week_line(&EstimateAccount { account: "claude:/h/.claude".into(), provider: Some("claude".into()), default: true, pct_now: Some(22.), ..Default::default() });
        assert_eq!((unknown.label.as_str(), unknown.text.as_str(), unknown.warn), ("Conta Claude padrão", "22% → sem base", false));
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
