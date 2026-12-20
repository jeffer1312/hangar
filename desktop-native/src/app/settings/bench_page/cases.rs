//! Aba Casos: o que revisar na suíte (testes que todos os competidores erraram na última rodada e os avisos do gerador),
//! as suítes, os casos da suíte escolhida e o Escrever meu caso. Tirar um teste pede confirmação. O rascunho do caso mora
//! no servidor (o campo `case` do rascunho) e a conferência também: reabrir a tela relê os dois.
use super::*;
use super::super::page_kit::{seg, seg_option};
use super::new_run::{DEFAULT_ENV, Prefill, competitor_label, duration};
use super::result::{bench_card, card_head, category_tag, chip, pct, run_when, short_name, usd};
use crate::api::bench::{CaseCheck, CaseDetail, CaseForm, CheckPhase, CompetitorEntry, Draft, Estimate, Overview, SuiteCases};
use gpui_kit::component::checkbox::Checkbox;
use serde_json::{Value, json};
use std::time::Duration;

const SAVE_AFTER: Duration = Duration::from_millis(600);
/// A conferência roda no servidor; a tela aberta relê o estado neste ritmo enquanto ela corre.
const CHECK_POLL: Duration = Duration::from_secs(2);
const CATEGORIES: [&str; 2] = ["back", "front"];
const SCORE_WIDTH: f32 = 84.;

/// Os campos de texto do Escrever caso, criados no primeiro desenho.
pub(in crate::app) struct CaseInputs {
    clone: Entity<InputState>,
    base: Entity<InputState>,
    prompt: Entity<TextareaState>,
    tests: Entity<TextareaState>,
    solution: Entity<InputState>,
    id: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// O estado da aba; o que vale está no servidor, aqui fica a cópia da tela e as esperas.
#[derive(Default)]
pub(in crate::app) struct CasesUi {
    /// A suíte escolhida; sem escolha, a da última rodada.
    suite: Option<String>,
    list: Remote<SuiteCases>,
    list_for: Option<(u64, String)>,
    /// O item aberto em "Ver teste e pedido": (caso, teste).
    open: Option<(String, String)>,
    detail: Remote<CaseDetail>,
    detail_for: Option<(String, String)>,
    /// De qual (suíte, caso) é o detalhe guardado: abrir outro não mostra o anterior enquanto o novo chega.
    detail_shown: Option<(String, String)>,
    generator_open: bool,
    /// O teste que o Tirar pediu, esperando a confirmação do diálogo: (caso, teste).
    pending_drop: Option<(String, String)>,
    action: Remote<()>,
    /// O item do último Manter ou Tirar: o erro aparece nele.
    action_for: Option<(String, String)>,
    draft: Remote<Draft>,
    draft_for: Option<u64>,
    form: Option<CaseForm>,
    dirty: bool,
    save_seq: u64,
    saving: bool,
    save_error: Option<String>,
    /// O formulário mudou por fora (rascunho relido): os campos se enchem de novo no próximo desenho.
    refill: bool,
    check: Remote<Option<CaseCheck>>,
    check_for: Option<u64>,
    check_wait: u64,
    starting: Remote<()>,
    storing: Remote<()>,
    inputs: Option<CaseInputs>,
    /// A estimativa por caso de cada competidor na suíte do caso escrito, para o "Rodar este caso em".
    run_estimate: Remote<Estimate>,
    run_estimate_for: Option<(u64, Value)>,
}

/// A recusa do Manter ou Tirar: a rodada da suíte por terminar tem a frase do app.
fn review_failure(error: &crate::api::Failure) -> String {
    if error.code.as_deref() == Some("bench_case_run_unfinished") { tr("bench_cases_run_unfinished") } else { failure(error) }
}

/// Os testes do formulário, um por linha, sem vazios, como o servidor guarda: barra normal e sem repetidos.
fn test_lines(text: &str) -> Vec<String> {
    let mut tests: Vec<String> = Vec::new();
    for test in text.lines().map(|line| line.trim().replace('\\', "/")).filter(|line| !line.is_empty()) {
        if !tests.contains(&test) { tests.push(test); }
    }
    tests
}

fn filled(text: &str) -> Option<String> { Some(text.trim().to_owned()).filter(|text| !text.is_empty()) }

impl CasesUi {
    /// Voltar à aba relê a lista, o rascunho e a conferência do servidor.
    pub(super) fn opened(&mut self) {
        (self.list_for, self.draft_for, self.check_for, self.detail_for) = (None, None, None, None);
    }

    /// A suíte mostrada: a escolhida, a da última rodada ou a primeira.
    pub(super) fn suite_for(&self, overview: &Overview) -> Option<String> {
        let known = |path: &String| overview.suites.iter().any(|s| &s.path == path);
        self.suite.clone().filter(known)
            .or_else(|| overview.runs.first().map(|run| run.suite_path.clone()).filter(known))
            .or_else(|| overview.suites.first().map(|s| s.path.clone()))
    }

    pub(super) fn into_inputs(self) -> Option<CaseInputs> { self.inputs }

    pub(super) fn keep_inputs(&mut self, inputs: Option<CaseInputs>) {
        self.inputs = inputs;
        self.refill = true;
    }

    /// Quantos testes esperam revisão: o número da aba.
    pub(super) fn review_count(&self) -> usize { self.list.ok().map_or(0, |list| list.review.len()) }

    pub(super) fn ask_drop(&mut self, case: String, test: String) { self.pending_drop = Some((case, test)); }

    /// O diálogo confirmou: devolve o teste a tirar, uma vez.
    pub(super) fn confirm_drop(&mut self) -> Option<(String, String)> { self.pending_drop.take() }

    /// Manter ou Tirar começou neste item.
    fn start_action(&mut self, case: &str, test: &str) -> u64 {
        self.action_for = Some((case.to_owned(), test.to_owned()));
        self.action.start()
    }

    /// O erro do último Manter ou Tirar, só no item em que foi pedido.
    pub(super) fn action_error(&self, case: &str, test: &str) -> Option<String> {
        if self.action.loading || self.action_for.as_ref().is_none_or(|(c, t)| c != case || t != test) { return None; }
        self.action.value.as_ref().and_then(|v| v.as_ref().err()).cloned()
    }

    /// O rascunho chegou. O caso do servidor vale, salvo mudança daqui ainda não gravada: `true` = gravar de novo
    /// sobre a versão que chegou.
    pub(super) fn receive_draft(&mut self, seq: u64, result: Result<Draft, String>) -> bool {
        if older_draft(&mut self.draft, seq, &result) { return false; }
        if !self.draft.finish(seq, result) { return false; }
        let Some(draft) = self.draft.ok() else { return false };
        if self.dirty { return true; }
        self.form = draft.case.clone();
        self.refill = true;
        false
    }

    /// A Nova rodada gravou o mesmo rascunho: a versão nova vale aqui também, sem mexer no formulário.
    pub(super) fn draft_moved(&mut self, draft: Draft) { install_draft(&mut self.draft, draft); }

    /// Escolher outra suíte leva junto o caso escrito noutra: o texto fica e o repositório volta ao primeiro da nova.
    pub(super) fn pick_suite(&mut self, suite: String) -> Option<u64> {
        (self.suite, self.open) = (Some(suite.clone()), None);
        if self.form.as_ref().is_none_or(|form| form.suite.is_empty() || form.suite == suite) { return None; }
        self.edit(Some(&suite), |form| { form.suite = suite.clone(); form.repo.clear(); })
    }

    /// O detalhe do caso aberto, só quando é dele.
    pub(super) fn open_detail(&self) -> Option<&Result<CaseDetail, String>> {
        self.detail.value.as_ref().filter(|_| self.detail_shown.is_some() && self.detail_shown == self.detail_for)
    }

    /// O formulário mostrado: o da tela ou o do rascunho, na suíte de agora quando ainda não tem uma.
    pub(super) fn current(&self, suite: Option<&str>) -> CaseForm {
        let mut form = self.form.clone().unwrap_or_default();
        if form.suite.is_empty() { form.suite = suite.unwrap_or_default().to_owned(); }
        if form.repo.is_empty() && let Some(list) = self.list.ok().filter(|list| list.suite.path == form.suite) {
            form.repo = list.repos.first().cloned().unwrap_or_default();
        }
        form
    }

    /// Muda o formulário e marca para gravar; devolve o número da gravação que a espera vai conferir.
    pub(super) fn edit(&mut self, suite: Option<&str>, change: impl FnOnce(&mut CaseForm)) -> Option<u64> {
        let mut form = self.current(suite);
        let before = form.clone();
        change(&mut form);
        if form == before && self.form.is_some() { return None; }
        self.form = Some(form);
        self.dirty = true;
        self.save_seq += 1;
        Some(self.save_seq)
    }

    /// O corpo do `PUT draft`: só a parte do caso, sobre a versão lida.
    pub(super) fn save_body(&self) -> Option<Value> {
        let draft = self.draft.ok().filter(|_| self.dirty)?;
        Some(json!({"expected_revision": draft.revision, "case": self.form}))
    }

    pub(super) fn saved(&mut self, seq: u64, draft: Draft) {
        install_draft(&mut self.draft, draft);
        self.save_error = None;
        if seq == self.save_seq { self.dirty = false; }
    }

    /// O corpo do `POST cases/check`; sem o que a conferência precisa, nada.
    pub(super) fn check_body(form: &CaseForm) -> Option<Value> {
        let tests = test_lines(&form.tests);
        let (base, solution) = (filled(&form.base_commit)?, filled(&form.solution_commit)?);
        if form.suite.is_empty() || form.repo.is_empty() || form.prompt.trim().is_empty() || tests.is_empty() { return None; }
        let mut body = json!({"suite": form.suite, "repo": form.repo, "base_commit": base, "prompt": form.prompt, "tests": tests, "solution_commit": solution});
        if let Some(clone) = filled(&form.clone) { body["clone"] = json!(clone); }
        if let Some(id) = filled(&form.id) { body["id"] = json!(id); }
        if CATEGORIES.contains(&form.category.as_str()) { body["category"] = json!(form.category); }
        Some(body)
    }

    /// A conferência é deste formulário: mudou o pedido, os testes ou um commit, ela não vale mais para salvar.
    pub(super) fn check_matches(check: &CaseCheck, form: &CaseForm) -> bool {
        let r = &check.request;
        r.suite == form.suite && r.repo == form.repo && r.base_commit == form.base_commit.trim() && r.prompt == form.prompt
            && r.tests == test_lines(&form.tests) && r.solution_commit == form.solution_commit.trim()
            && r.id.as_deref().unwrap_or_default() == form.id.trim() && r.clone.as_deref().unwrap_or_default() == form.clone.trim()
            && r.category.as_deref().unwrap_or_default() == form.category
    }

    /// A conferência que a tela mostra.
    pub(super) fn shown_check(&self) -> Option<&CaseCheck> { self.check.ok().and_then(Option::as_ref) }

    pub(super) fn running(&self) -> bool { self.shown_check().is_some_and(|check| check.state == CheckPhase::Running) }

    /// A conferência que passou para o formulário de agora: só com ela o caso salva (e roda).
    pub(super) fn passed_check(&self, form: &CaseForm) -> Option<&CaseCheck> {
        self.shown_check().filter(|check| check.state == CheckPhase::Passed && Self::check_matches(check, form))
    }
}

/// Os competidores do "Rodar este caso em": os que a pessoa marcou ou, sem mexer, os da Nova rodada; só os da lista.
pub(super) fn run_on(form: &CaseForm, new_run: &[String], listed: &[CompetitorEntry]) -> Vec<String> {
    form.run_on.clone().unwrap_or_else(|| new_run.to_vec()).into_iter().filter(|id| listed.iter().any(|c| &c.id == id)).collect()
}

/// "~US$ 2,80 · ~6 min" por caso: a estimativa da suíte inteira dividida pelos casos que têm base; sem base, `None`.
pub(super) fn per_case(estimate: &Estimate, id: &str) -> Option<String> {
    let row = estimate.competitors.iter().find(|c| c.id == id)?;
    let priced = estimate.cases.saturating_sub(row.unestimated);
    let timed = estimate.cases.saturating_sub(row.time_unestimated);
    let cost = (priced > 0).then(|| format!("~{}", usd(row.usd / f64::from(priced))))?;
    let time = row.agent_s.filter(|_| timed > 0).map(|s| duration(s / f64::from(timed)));
    Some(time.map_or(cost.clone(), |time| format!("{cost} · {time}")))
}

/// "Salvar e rodar…": o caso salvo, com os competidores marcados.
pub(super) fn written_case(check: &CaseCheck, form: &CaseForm, competitors: Vec<String>) -> Prefill {
    let case = Some(check.case_id.clone()).filter(|id| !id.is_empty()).unwrap_or_else(|| form.id.trim().to_owned());
    Prefill { suite: form.suite.clone(), cases: vec![case], competitors: Some(competitors), env: None }
}

/// Os competidores pelo nome curto, para "A e B erraram".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => tr("bench_cases_and").replace("{a}", &rest.join(", ")).replace("{b}", last),
    }
}

fn label(text: String) -> Div {
    div().mt(px(14.)).mb(px(6.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(text)
}

fn hint(text: String) -> Div {
    div().mt(px(4.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(text)
}

fn mono(text: String) -> Div {
    div().w_full().max_h(px(220.)).overflow_hidden().px(px(10.)).py(px(8.)).rounded(px(8.)).bg(theme::page_backdrop())
        .border_1().border_color(theme::border()).font_family("monospace").text_size(px(11.5)).text_color(theme::text()).whitespace_normal().child(text)
}

impl Hangar {
    pub(super) fn bench_cases_ensure_list(&mut self, cx: &mut Context<Self>) {
        let Some(overview) = self.settings_ui.bench.overview.ok() else { return };
        let Some(suite) = self.settings_ui.bench.cases.suite_for(overview) else { return };
        if self.settings_ui.bench.cases.list_for != Some((self.connection, suite.clone())) { self.load_bench_cases(suite, cx); }
    }

    fn load_bench_cases(&mut self, suite: String, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        page.list_for = Some((self.connection, suite.clone()));
        let seq = page.list.start();
        self.server_get(vec!["bench".into(), "suites".into(), "cases".into()], vec![("suite".into(), suite)], TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<SuiteCases>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.cases.list.finish(seq, result);
            cx.notify();
        });
    }

    fn reload_bench_cases(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.bench.cases.list_for = None;
        self.bench_cases_ensure_list(cx);
    }

    fn toggle_bench_case_detail(&mut self, suite: String, case: String, test: String, cx: &mut Context<Self>) {
        let page = &mut self.settings_ui.bench.cases;
        if page.open.as_ref() == Some(&(case.clone(), test.clone())) {
            page.open = None;
            cx.notify();
            return;
        }
        page.open = Some((case.clone(), test));
        let key = (suite.clone(), case.clone());
        if page.detail_for.as_ref() == Some(&key) { cx.notify(); return; }
        page.detail_for = Some(key.clone());
        let seq = page.detail.start();
        self.server_get(vec!["bench".into(), "suites".into(), "case".into()], vec![("suite".into(), suite), ("case".into(), case)], TIMEOUT, cx, move |this, result, cx| {
            let page = &mut this.settings_ui.bench.cases;
            if page.detail_for.as_ref() != Some(&key) { return; }
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<CaseDetail>(v).map_err(|_| tr("invalid_response")));
            if page.detail.finish(seq, result) { page.detail_shown = Some(key); }
            cx.notify();
        });
    }

    /// Manter ou tirar o teste; a resposta relê a lista.
    fn bench_review_action(&mut self, suite: String, case: String, test: String, verb: &'static str, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let seq = self.settings_ui.bench.cases.start_action(&case, &test);
        let body = json!({"suite": suite, "case": case, "test": test});
        self.bench_send(reqwest::Method::POST, &["bench", "suites", "cases", verb], Some(body), cx, move |this: &mut Self, result, cx| {
            let ok = result.is_ok();
            let page = &mut this.settings_ui.bench.cases;
            if !page.action.finish(seq, result.map(|_| ()).map_err(|e| review_failure(&e))) { return; }
            if ok {
                page.open = None;
                this.settings_ui.bench.toast.show(tr(if verb == "keep" { "bench_cases_kept" } else { "bench_cases_dropped" }), cx);
                this.reload_bench_cases(cx);
            }
            cx.notify();
        });
    }

    fn ask_bench_drop(&mut self, suite: String, case: String, test: String, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.bench.cases.ask_drop(case.clone(), test.clone());
        let weak = cx.entity().downgrade();
        let body = tr("bench_cases_drop_body").replace("{teste}", &test).replace("{caso}", &case);
        chrome::confirm_alert(window, cx, tr("bench_cases_drop_title"), body, tr("bench_cases_drop_ok"), ButtonVariant::Danger, move |_, cx| {
            let suite = suite.clone();
            let _ = weak.update(cx, |this, cx| if let Some((case, test)) = this.settings_ui.bench.cases.confirm_drop() {
                this.bench_review_action(suite, case, test, "drop-test", cx);
            });
            true
        });
    }

    /// Abre a pasta quando o servidor é esta máquina; senão, copia o caminho.
    fn open_bench_suite(&mut self, path: String, cx: &mut Context<Self>) {
        let local = std::path::PathBuf::from(&path);
        if self.api.as_ref().is_some_and(|api| api.is_loopback()) && local.exists() {
            cx.open_with_system(&local);
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(path));
            self.settings_ui.bench.toast.show(tr("bench_cases_path_copied"), cx);
        }
    }

    fn load_bench_case_draft(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        page.draft_for = Some(self.connection);
        let seq = page.draft.start();
        self.server_get(vec!["bench".into(), "draft".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Draft>(v).map_err(|_| tr("invalid_response")));
            if this.settings_ui.bench.cases.receive_draft(seq, result) { this.save_bench_case_draft(cx); }
            cx.notify();
        });
    }

    /// Grava o caso; uma gravação por vez, e a que chega depois de outra parte da versão que ela devolveu.
    fn save_bench_case_draft(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        if page.saving { return; }
        let Some(body) = page.save_body() else { return };
        let seq = page.save_seq;
        page.saving = true;
        self.bench_send(reqwest::Method::PUT, &["bench", "draft"], Some(body), cx, move |this: &mut Self, result, cx| {
            let page = &mut this.settings_ui.bench.cases;
            page.saving = false;
            match result {
                Ok(value) => match serde_json::from_value::<Draft>(value) {
                    Ok(draft) => {
                        page.saved(seq, draft.clone());
                        let again = page.dirty;
                        this.settings_ui.bench.new_run.draft_moved(draft);
                        if again { this.save_bench_case_draft(cx); }
                    }
                    Err(_) => page.save_error = Some(tr("invalid_response")),
                },
                // Outro aparelho (ou a Nova rodada) gravou antes: relê e grava este caso por cima da versão nova.
                Err(error) if error.code.as_deref() == Some("bench_draft_conflict") => this.load_bench_case_draft(cx),
                Err(error) => page.save_error = Some(failure(&error)),
            }
            cx.notify();
        });
    }

    fn edit_bench_case(&mut self, change: impl FnOnce(&mut CaseForm), cx: &mut Context<Self>) {
        let suite = self.settings_ui.bench.overview.ok().and_then(|o| self.settings_ui.bench.cases.suite_for(o));
        let Some(seq) = self.settings_ui.bench.cases.edit(suite.as_deref(), change) else { return };
        self.save_bench_case_later(seq, cx);
    }

    fn save_bench_case_later(&mut self, seq: u64, cx: &mut Context<Self>) {
        let connection = self.connection;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| if this.connection == connection && this.settings_ui.bench.cases.save_seq == seq { this.save_bench_case_draft(cx) });
        }).detach();
        cx.notify();
    }

    /// O texto dos campos mudou: vira o formulário (e o rascunho do servidor).
    fn bench_case_inputs_changed(&mut self, cx: &mut Context<Self>) {
        let Some(inputs) = self.settings_ui.bench.cases.inputs.as_ref() else { return };
        let clone = inputs.clone.read(cx).value().to_string();
        let base = inputs.base.read(cx).value().to_string();
        let prompt = inputs.prompt.read(cx).value().to_string();
        let tests = inputs.tests.read(cx).value().to_string();
        let solution = inputs.solution.read(cx).value().to_string();
        let id = inputs.id.read(cx).value().to_string();
        self.edit_bench_case(move |form| {
            (form.clone, form.base_commit, form.prompt, form.tests, form.solution_commit, form.id) = (clone, base, prompt, tests, solution, id);
        }, cx);
    }

    fn ensure_bench_case_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.bench.cases.inputs.is_none() {
            let line = |window: &mut Window, cx: &mut Context<Self>, placeholder: String| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let clone = line(window, cx, tr("bench_write_clone_placeholder"));
            let base = line(window, cx, tr("bench_write_base_placeholder"));
            let solution = line(window, cx, tr("bench_write_solution_placeholder"));
            let id = line(window, cx, tr("bench_write_id_placeholder"));
            let prompt = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 16).placeholder(tr("bench_write_prompt_placeholder")));
            let tests = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6).placeholder(tr("bench_write_tests_placeholder")));
            let changed = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| if matches!(event, InputEvent::Change) { this.bench_case_inputs_changed(cx) };
            let subscriptions = vec![
                cx.subscribe_in(&clone, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
                cx.subscribe_in(&base, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
                cx.subscribe_in(&solution, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
                cx.subscribe_in(&id, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
                cx.subscribe_in(&prompt, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
                cx.subscribe_in(&tests, window, move |this: &mut Self, _, event: &InputEvent, _, cx| changed(this, event, cx)),
            ];
            self.settings_ui.bench.cases.inputs = Some(CaseInputs { clone, base, prompt, tests, solution, id, _subscriptions: subscriptions });
            self.settings_ui.bench.cases.refill = true;
        }
        let page = &mut self.settings_ui.bench.cases;
        if !page.refill || page.dirty { return; }
        page.refill = false;
        let form = page.form.clone().unwrap_or_default();
        let Some(inputs) = page.inputs.as_ref() else { return };
        let pairs: [(&Entity<InputState>, String); 4] = [(&inputs.clone, form.clone), (&inputs.base, form.base_commit), (&inputs.solution, form.solution_commit), (&inputs.id, form.id)];
        for (input, value) in pairs {
            if input.read(cx).value() != value.as_str() { input.update(cx, |input, cx| input.set_value(value, window, cx)); }
        }
        for (input, value) in [(&inputs.prompt, form.prompt), (&inputs.tests, form.tests)] {
            if input.read(cx).value() != value.as_str() { input.update(cx, |input, cx| input.set_value(value, window, cx)); }
        }
    }

    fn load_bench_check(&mut self, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        page.check_for = Some(self.connection);
        let seq = page.check.start();
        self.server_get(vec!["bench".into(), "cases".into(), "check".into()], Vec::new(), TIMEOUT, cx, move |this, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Option<CaseCheck>>(v).map_err(|_| tr("invalid_response")));
            let page = &mut this.settings_ui.bench.cases;
            if !page.check.finish(seq, result) { return; }
            if page.running() {
                page.check_wait += 1;
                let (wait, connection) = (page.check_wait, this.connection);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CHECK_POLL).await;
                    let _ = this.update(cx, |this, cx| {
                        let open = this.bench_page_open() && this.settings_ui.bench.tab == Tab::Cases && this.connection == connection;
                        if open && this.settings_ui.bench.cases.check_wait == wait { this.load_bench_check(cx) }
                    });
                }).detach();
            }
            cx.notify();
        });
    }

    /// Conferir: a conferência roda no servidor; já havendo uma, a tela passa a mostrar ela.
    fn start_bench_check(&mut self, body: Value, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        if page.starting.loading || page.running() { return; }
        let seq = page.starting.start();
        self.bench_send(reqwest::Method::POST, &["bench", "cases", "check"], Some(body), cx, move |this: &mut Self, result, cx| {
            let active = result.as_ref().err().is_some_and(|error| error.code.as_deref() == Some("bench_case_check_active"));
            let page = &mut this.settings_ui.bench.cases;
            let ok = result.is_ok() || active;
            if !page.starting.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if ok { page.starting.reset(); this.load_bench_check(cx); }
            cx.notify();
        });
    }

    /// "Rodar este caso em": os competidores da suíte do caso, marcáveis, com o custo e o tempo por caso; e o que o
    /// "Salvar e rodar…" põe na Nova rodada (nada sem competidor marcado).
    fn bench_run_written(&self, check: &CaseCheck, form: &CaseForm, cx: &mut Context<Self>) -> (Div, Option<Prefill>) {
        let page = &self.settings_ui.bench;
        let block = div().flex().flex_col().child(label(tr("bench_write_run_on")));
        let listed = page.new_run.competitors.ok().filter(|_| page.new_run.competitors_for.as_ref().is_some_and(|(_, suite)| suite == &form.suite));
        let Some(listed) = listed.map(|list| list.competitors.clone()).filter(|list| !list.is_empty()) else {
            let text = if page.new_run.competitors.loading { tr("loading") } else { tr("bench_write_run_on_none") };
            return (block.child(hint(text)), None);
        };
        let current = page.new_run.current(page.overview.ok()).map(|choice| choice.competitors).unwrap_or_default();
        let chosen = run_on(form, &current, &listed);
        let estimate = page.cases.run_estimate.ok();
        let rows = listed.iter().enumerate().map(|(ix, c)| {
            let (id, base, on) = (c.id.clone(), chosen.clone(), chosen.contains(&c.id));
            let cost = estimate.and_then(|e| per_case(e, &c.id)).map_or_else(|| tr("bench_new_no_basis"), |text| tr("bench_write_per_case").replace("{valor}", &text));
            let check = Checkbox::new(SharedString::from(format!("bench-write-run-{ix}"))).checked(on).accessibility_label(competitor_label(c))
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    let (id, checked, mut list) = (id.clone(), *checked, base.clone());
                    list.retain(|known| known != &id);
                    if checked { list.push(id); }
                    this.edit_bench_case(move |f| f.run_on = Some(list), cx);
                }));
            super::new_run::option_row(check, competitor_label(c), Some(cost), false)
        }).collect::<Vec<_>>();
        let fill = (!chosen.is_empty()).then(|| written_case(check, form, chosen));
        (block.children(rows).child(hint(tr("bench_write_run_on_hint"))), fill)
    }

    /// A lista de competidores e a estimativa por caso que o "Rodar este caso em" mostra, só com a conferência passada.
    fn ensure_bench_run_written(&mut self, cx: &mut Context<Self>) {
        let overview = self.settings_ui.bench.overview.ok().cloned();
        let suite = overview.as_ref().and_then(|o| self.settings_ui.bench.cases.suite_for(o));
        let form = self.settings_ui.bench.cases.current(suite.as_deref());
        if form.suite.is_empty() || self.settings_ui.bench.cases.passed_check(&form).is_none() { return; }
        let connection = self.connection;
        if self.settings_ui.bench.new_run.competitors_for != Some((connection, form.suite.clone())) {
            self.load_bench_competitors(form.suite.clone(), cx);
            return;
        }
        let Some(list) = self.settings_ui.bench.new_run.competitors.ok() else { return };
        let env = self.settings_ui.bench.new_run.current(overview.as_ref()).map_or_else(|| DEFAULT_ENV.to_owned(), |choice| choice.env);
        let ids: Vec<&String> = list.competitors.iter().filter(|c| c.envs.is_empty() || c.envs.contains(&env)).map(|c| &c.id).collect();
        if ids.is_empty() { return; }
        let body = json!({"suite": form.suite, "competitors": ids, "env": env, "repeat": 1, "parallel": 1});
        if self.settings_ui.bench.cases.run_estimate_for == Some((connection, body.clone())) { return; }
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        page.run_estimate_for = Some((connection, body.clone()));
        let seq = page.run_estimate.start();
        self.bench_send(reqwest::Method::POST, &["bench", "estimate"], Some(body), cx, move |this: &mut Self, result, cx| {
            let result = result.map_err(|e| failure(&e)).and_then(|v| serde_json::from_value::<Estimate>(v).map_err(|_| tr("invalid_response")));
            this.settings_ui.bench.cases.run_estimate.finish(seq, result);
            cx.notify();
        });
    }

    /// Salvar: o caso entra na suíte. Com `then` (o "Salvar e rodar…"), a Nova rodada fica preenchida com ele, à espera
    /// do Começar.
    fn store_bench_case(&mut self, check_id: String, then: Option<Prefill>, cx: &mut Context<Self>) {
        if self.api.is_none() { return; }
        let page = &mut self.settings_ui.bench.cases;
        if page.storing.loading { return; }
        let seq = page.storing.start();
        self.bench_send(reqwest::Method::POST, &["bench", "cases"], Some(json!({"check_id": check_id})), cx, move |this: &mut Self, result, cx| {
            let ok = result.is_ok();
            if !this.settings_ui.bench.cases.storing.finish(seq, result.map(|_| ()).map_err(|e| failure(&e))) { return; }
            if ok {
                this.settings_ui.bench.toast.show(tr(if then.is_some() { "bench_write_saved_fill" } else { "bench_write_saved" }), cx);
                this.load_bench_check(cx);
                this.reload_bench_cases(cx);
                this.settings_ui.bench.overview_for = None;
                if let Some(fill) = then { this.bench_prefill(fill, cx); }
            }
            cx.notify();
        });
    }

    pub(super) fn render_bench_cases(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let connection = self.connection;
        if self.settings_ui.bench.cases.draft_for != Some(connection) { self.load_bench_case_draft(cx); }
        if self.settings_ui.bench.cases.check_for != Some(connection) { self.load_bench_check(cx); }
        self.bench_cases_ensure_list(cx);
        self.ensure_bench_case_inputs(window, cx);
        self.ensure_bench_run_written(cx);
        let mut top = div().mt(px(20.)).flex().flex_col().gap(px(16.));
        let Some(overview) = self.bench_overview().cloned() else {
            return top.child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading"))).into_any_element();
        };
        let Some(suite) = self.settings_ui.bench.cases.suite_for(&overview) else {
            return top.child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr("bench_cases_no_suite")))
                .child(self.bench_write_card(None, &overview, window, cx)).into_any_element();
        };
        let page = &self.settings_ui.bench.cases;
        let list = match &page.list.value {
            Some(Ok(list)) if list.suite.path == suite => Some(list.clone()),
            Some(Err(error)) if !page.list.loading => {
                return top.child(settings_alert_banner(theme::Alert::Danger, error.clone())).child(div().flex().child(self.bench_retry("bench-retry-cases", cx))).into_any_element();
            }
            _ => None,
        };
        match &list {
            Some(list) => top = top.child(self.bench_review_card(list, cx)),
            None => top = top.child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading"))),
        }
        top = top.child(self.bench_suites_card(&overview, &suite, cx));
        if let Some(list) = &list { top = top.child(self.bench_cases_table(list, cx)); }
        top.child(self.bench_write_card(list.as_ref(), &overview, window, cx)).into_any_element()
    }

    fn bench_review_card(&self, list: &SuiteCases, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.cases;
        let count = list.review.len();
        let head = div().flex().flex_wrap().items_center().gap(px(10.)).px(px(20.)).pt(px(16.)).pb(px(6.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_cases_review_title")))
            .when(count > 0, |el| el.child(badge(count)));
        let mut body = div().px(px(20.)).pb(px(16.)).flex().flex_col().gap(px(8.))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("bench_cases_review_why")));
        if list.review.is_empty() {
            let text = if list.run.is_some() { tr("bench_cases_review_none") } else { tr("bench_cases_review_no_run") };
            body = body.child(div().text_size(px(13.)).text_color(theme::muted()).child(text));
        }
        for (ix, item) in list.review.iter().enumerate() {
            let (name, class) = item.test.rsplit_once("::").map_or((item.test.clone(), String::new()), |(class, name)| (name.to_owned(), class.to_owned()));
            let missed = tr("bench_cases_missed").replace("{quem}", &joined(&item.failed_by));
            let open = page.open.as_ref() == Some(&(item.case.clone(), item.test.clone()));
            let busy = page.action.loading;
            let (suite, case, test) = (list.suite.path.clone(), item.case.clone(), item.test.clone());
            let (s2, c2, t2) = (suite.clone(), case.clone(), test.clone());
            let (s3, c3, t3) = (suite.clone(), case.clone(), test.clone());
            let mut row = div().flex().flex_col().gap(px(8.)).px(px(12.)).py(px(10.)).rounded(px(10.)).border_1()
                .border_color(theme::warning().opacity(0.3)).bg(theme::warning().opacity(0.06))
                .child(div().flex().items_start().gap(px(10.))
                    .child(div().mt(px(2.)).child(chrome::small_icon(IconName::Flag, 14., theme::warning_text())))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(item.case.clone()))
                            .children(category_tag(item.category.as_deref()))
                            .children(item.repo.clone().map(|r| div().text_size(px(12.)).text_color(theme::faint()).child(r))))
                        .child(div().text_size(px(12.5)).text_color(theme::text()).whitespace_normal().child(format!("{missed} {name}")))
                        .when(!class.is_empty(), |el| el.child(div().text_size(px(11.5)).text_color(theme::faint()).child(class))))
                    .child(div().flex().flex_wrap().gap(px(6.)).flex_shrink_0()
                        .child(Button::new(SharedString::from(format!("bench-review-see-{ix}"))).small().label(tr("bench_cases_see"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_bench_case_detail(suite.clone(), case.clone(), test.clone(), cx))))
                        .child(Button::new(SharedString::from(format!("bench-review-keep-{ix}"))).small().label(tr("bench_cases_keep")).disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.bench_review_action(s2.clone(), c2.clone(), t2.clone(), "keep", cx))))
                        .child(Button::new(SharedString::from(format!("bench-review-drop-{ix}"))).small().label(tr("bench_cases_drop")).disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| this.ask_bench_drop(s3.clone(), c3.clone(), t3.clone(), window, cx))))));
            if let Some(error) = page.action_error(&item.case, &item.test) { row = row.child(settings_alert_banner(theme::Alert::Danger, error)); }
            if open { row = row.child(self.bench_case_detail_panel()); }
            body = body.child(row);
        }
        if !list.generator.is_empty() {
            let open = page.generator_open;
            let title = tr("bench_cases_generator").replace("{n}", &list.generator.len().to_string());
            body = body.child(Press::new("bench-cases-generator").flex().items_center().gap(px(6.)).mt(px(4.)).cursor_pointer()
                .text_size(px(12.5)).text_color(theme::muted()).hover(|s| s.text_color(theme::text())).focus_visible(|s| s.text_color(theme::text()))
                .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::muted())).child(title)
                .on_click(cx.listener(|this, _, _, cx| { let page = &mut this.settings_ui.bench.cases; page.generator_open = !page.generator_open; cx.notify(); })));
            if open {
                for note in &list.generator {
                    body = body.child(div().pl(px(18.)).flex().flex_col().gap(px(2.))
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(note.case.clone()))
                        .children(note.warnings.iter().map(|w| div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(format!("· {w}")))));
                }
            }
        }
        bench_card().child(head).child(body)
    }

    fn bench_case_detail_panel(&self) -> Div {
        let page = &self.settings_ui.bench.cases;
        let panel = div().flex().flex_col().gap(px(6.)).pl(px(24.));
        match page.open_detail() {
            Some(Ok(detail)) => panel
                .child(label(tr("bench_cases_prompt")).mt(px(0.)))
                .child(div().w_full().px(px(12.)).py(px(10.)).rounded(px(8.)).bg(theme::page_backdrop()).border_1().border_color(theme::border()).text_size(px(13.))
                    .child(markdown_block(format!("bench-case-prompt-{}", detail.id), detail.prompt.clone())))
                .children(detail.interface.clone().map(|text| div().flex().flex_col().child(label(tr("bench_cases_interface"))).child(mono(text))))
                .children(detail.hidden.iter().map(|file| div().flex().flex_col()
                    .child(label(tr("bench_cases_hidden_file").replace("{arquivo}", &file.path)))
                    .child(mono(if file.truncated { format!("{}\n…", file.text) } else { file.text.clone() })))),
            Some(Err(error)) if !page.detail.loading => panel.child(settings_alert_banner(theme::Alert::Danger, error.clone())),
            _ => panel.child(div().text_size(px(12.5)).text_color(theme::muted()).child(tr("loading"))),
        }
    }

    fn bench_suites_card(&self, overview: &Overview, chosen: &str, cx: &mut Context<Self>) -> Div {
        let mut body = div().px(px(20.)).pb(px(16.)).flex().flex_col().gap(px(6.));
        for (ix, suite) in overview.suites.iter().enumerate() {
            let on = suite.path == chosen;
            let counts = tr("bench_new_suite_counts").replace("{n}", &suite.cases.to_string()).replace("{front}", &suite.front.to_string()).replace("{back}", &suite.back.to_string());
            let last = overview.runs.iter().find(|run| run.suite_path == suite.path).cloned();
            let (pick, folder, run, result) = (suite.path.clone(), suite.path.clone(), suite.path.clone(), last.as_ref().map(|r| r.run_id.clone()));
            body = body.child(div().flex().items_center().gap(px(10.)).px(px(12.)).py(px(9.)).rounded(px(10.)).border_1()
                .border_color(if on { theme::accent() } else { theme::border() }).when(on, |el| el.bg(theme::accent_dim()))
                .child(Press::new(SharedString::from(format!("bench-cases-suite-{ix}"))).selected(on).flex_1().min_w_0().flex().flex_col().items_start().gap(px(2.)).cursor_pointer()
                    .focus_visible(|s| s.text_color(theme::accent_text()))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(suite.name.clone()))
                    .child(div().text_size(px(12.)).text_color(theme::muted()).child(counts))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this.settings_ui.bench.cases.pick_suite(pick.clone()) { Some(seq) => this.save_bench_case_later(seq, cx), None => cx.notify() }
                    })))
                .children(last.map(|run| div().flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child(tr("bench_new_suite_last").replace("{quando}", &run_when(run.created_ts)))))
                .child(Button::new(SharedString::from(format!("bench-cases-folder-{ix}"))).small().ghost().icon(IconName::Folder).tooltip(tr("bench_cases_open_folder"))
                    .accessibility_label(tr("bench_cases_open_folder"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_bench_suite(folder.clone(), cx))))
                .child(Button::new(SharedString::from(format!("bench-cases-result-{ix}"))).small().label(tr("bench_tab_result")).disabled(result.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let page = &mut this.settings_ui.bench;
                        (page.tab, page.chosen, page.open_case, page.run_for) = (Tab::Result, result.clone(), None, None);
                        cx.notify();
                    })))
                .child(Button::new(SharedString::from(format!("bench-cases-run-{ix}"))).small().ghost().label(tr("bench_cases_run"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let path = run.clone();
                        this.settings_ui.bench.tab = Tab::NewRun;
                        this.edit_bench_choice(move |c| { c.suite = path; c.category = "all".into(); c.cases.clear(); }, cx);
                    }))));
        }
        bench_card().child(card_head(tr("bench_cases_suites"), Some(tr("bench_cases_suites_sub")))).child(body)
    }

    fn bench_cases_table(&self, list: &SuiteCases, cx: &mut Context<Self>) -> Div {
        let name = |id: &str| list.competitors.iter().find(|c| c.id == id).map_or_else(|| id.to_owned(), |c| if c.name.is_empty() { c.id.clone() } else { c.name.clone() });
        let head_cell = |text: String, w: Option<f32>| {
            let cell = div().text_size(px(11.5)).text_color(theme::faint());
            match w { Some(w) => cell.w(px(w)).flex_shrink_0(), None => cell.flex_1().min_w_0() }.child(text)
        };
        let header = div().flex().items_center().gap(px(10.)).px(px(20.)).pb(px(6.)).border_b_1().border_color(theme::border())
            .child(head_cell(tr("bench_cases_col_case"), Some(110.)))
            .child(head_cell(tr("bench_cases_col_prompt"), None))
            .child(head_cell(tr("bench_cases_col_kind"), Some(56.)))
            .child(head_cell(tr("bench_cases_col_repo"), Some(110.)))
            .child(head_cell(tr("bench_cases_col_tests"), Some(52.)))
            // Uma coluna por competidor, com o nome curto, para o cabeçalho caber na coluna estreita.
            .map(|header| if list.competitors.is_empty() { header.child(head_cell(tr("bench_cases_col_last"), Some(SCORE_WIDTH))) } else {
                header.children(list.competitors.iter().map(|c| head_cell(short_name(&name(&c.id)), Some(SCORE_WIDTH)).whitespace_normal()))
            })
            .child(head_cell(tr("bench_cases_col_state"), Some(84.)))
            .child(div().w(px(64.)).flex_shrink_0());
        let rows = list.cases.iter().enumerate().map(|(ix, case)| {
            let score_cell = |text: String, columns: usize| div().w(px(SCORE_WIDTH * columns as f32 + 10. * columns.saturating_sub(1) as f32)).flex_shrink_0()
                .truncate().text_size(px(12.)).text_color(theme::muted()).child(text);
            let scores = if case.hidden || list.competitors.is_empty() {
                vec![score_cell(if case.hidden { tr("bench_cases_hidden_score") } else { "—".to_owned() }, list.competitors.len().max(1))]
            } else {
                list.competitors.iter().map(|c| score_cell(match case.scores.get(&c.id).copied().flatten() {
                    Some(value) => pct(value),
                    None if case.scores.is_empty() => "—".to_owned(),
                    None => tr("bench_cases_no_score"),
                }, 1)).collect()
            };
            let approved = case.state == "approved";
            div().flex().items_center().gap(px(10.)).px(px(20.)).py(px(8.)).border_b_1().border_color(theme::border())
                .child(div().w(px(110.)).flex_shrink_0().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(case.id.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(theme::text()).child(case.title.clone().unwrap_or_default()))
                .child(div().w(px(56.)).flex_shrink_0().children(category_tag(case.category.as_deref())))
                .child(div().w(px(110.)).flex_shrink_0().truncate().text_size(px(12.)).text_color(theme::faint()).child(case.repo.clone().unwrap_or_default()))
                .child(div().w(px(52.)).flex_shrink_0().text_size(px(12.5)).text_color(theme::text()).child(case.new_tests.to_string()))
                .children(scores)
                .child(div().w(px(84.)).flex_shrink_0().child(chip(tr(if approved { "bench_cases_approved" } else { "bench_cases_draft" }), if approved { IconName::Check } else { IconName::Pencil }, !approved)))
                // Só o aprovado roda: o rascunho do gerador ainda não está em cases/.
                .child(div().w(px(64.)).flex_shrink_0().flex().justify_end().when(approved, |el| {
                    let fill = Prefill { suite: list.suite.path.clone(), cases: vec![case.id.clone()], competitors: None, env: None };
                    el.child(Button::new(SharedString::from(format!("bench-case-run-{ix}"))).small().ghost().label(tr("bench_cases_run"))
                        .accessibility_label(tr("bench_cases_run_one").replace("{caso}", &case.id))
                        .on_click(cx.listener(move |this, _, _, cx| this.bench_prefill(fill.clone(), cx))))
                }))
        }).collect::<Vec<_>>();
        let sub = tr("bench_cases_table_sub").replace("{n}", &list.cases.len().to_string());
        let body = if rows.is_empty() { vec![div().px(px(20.)).py(px(12.)).text_size(px(13.)).text_color(theme::muted()).child(tr("bench_cases_empty"))] } else { rows };
        bench_card().child(card_head(tr("bench_cases_table_title").replace("{suite}", &list.suite.name), Some(sub)))
            .child(div().pb(px(10.)).flex().flex_col().child(header).children(body))
    }

    fn bench_write_card(&self, list: Option<&SuiteCases>, overview: &Overview, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.cases;
        let suite = page.suite_for(overview);
        let form = page.current(suite.as_deref());
        let repos: Vec<String> = list.filter(|l| l.suite.path == form.suite).map(|l| l.repos.clone()).unwrap_or_default();
        let remembered = list.and_then(|l| l.clones.get(&form.repo).cloned());
        let draft_error = page.draft.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| page.draft.ok().is_none() && !page.draft.loading).cloned();
        let save_error = page.save_error.clone().map(|e| tr("bench_new_save_failed").replace("{erro}", &e));
        let Some(inputs) = page.inputs.as_ref() else { return bench_card() };
        let repo_seg = seg(repos.iter().enumerate().map(|(ix, repo)| {
            let value = repo.clone();
            seg_option(SharedString::from(format!("bench-write-repo-{ix}")), repo.clone(), form.repo == *repo, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| { let value = value.clone(); this.edit_bench_case(move |f| f.repo = value, cx); }))
                .into_any_element()
        }).collect()).flex_wrap();
        let category = seg(CATEGORIES.iter().map(|value| {
            let value = *value;
            seg_option(SharedString::from(format!("bench-write-cat-{value}")), tr(&format!("bench_cat_{value}")), form.category == value, false, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.edit_bench_case(move |f| f.category = value.into(), cx)))
                .into_any_element()
        }).collect());
        let clone_hint = match remembered { Some(path) => tr("bench_write_clone_remembered").replace("{caminho}", &path), None => tr("bench_write_clone_hint") };
        let left = div().flex_1().min_w_0().flex().flex_col()
            .children(draft_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .children(save_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)))
            .child(label(tr("bench_write_repo")).mt(px(0.)))
            .child(if repos.is_empty() { div().text_size(px(12.5)).text_color(theme::muted()).child(tr("loading")) } else { div().flex().child(repo_seg) })
            .child(div().mt(px(8.)).flex().gap(px(8.))
                .child(div().flex_1().min_w_0().child(Input::new(&inputs.clone).small().aria_label(tr("bench_write_clone_placeholder"))))
                .child(div().w(px(200.)).child(Input::new(&inputs.base).small().aria_label(tr("bench_write_base_placeholder")))))
            .child(hint(clone_hint))
            .child(label(tr("bench_write_kind")))
            .child(div().flex().child(category))
            .child(label(tr("bench_write_prompt")))
            .child(Textarea::new(&inputs.prompt).aria_label(tr("bench_write_prompt")))
            .child(label(tr("bench_write_tests")))
            .child(Textarea::new(&inputs.tests).aria_label(tr("bench_write_tests")))
            .child(hint(tr("bench_write_tests_hint")))
            .child(label(tr("bench_write_solution")))
            .child(div().flex().gap(px(8.))
                .child(div().flex_1().min_w_0().child(Input::new(&inputs.solution).small().aria_label(tr("bench_write_solution_placeholder"))))
                .child(div().w(px(180.)).child(Input::new(&inputs.id).small().aria_label(tr("bench_write_id_placeholder")))))
            .child(hint(tr("bench_write_solution_hint")));
        let right = self.bench_check_panel(&form, cx);
        bench_card().child(card_head(tr("bench_write_title"), Some(tr("bench_write_sub"))))
            .child(div().px(px(20.)).pb(px(18.)).flex().flex_wrap().gap(px(20.)).child(left.min_w(px(320.))).child(right))
    }

    fn bench_check_panel(&self, form: &CaseForm, cx: &mut Context<Self>) -> Div {
        let page = &self.settings_ui.bench.cases;
        let check = page.shown_check().filter(|check| CasesUi::check_matches(check, form));
        let body = CasesUi::check_body(form);
        let running = page.running();
        let mut panel = div().w(px(340.)).flex_shrink_0().flex().flex_col().gap(px(8.)).p(px(16.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::settings_panel())
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("bench_write_check_title")))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("bench_write_check_why")));
        if running {
            panel = panel.child(chip(tr("bench_write_checking"), IconName::Loader, false));
        } else if let Some(check) = check {
            let short = check.base_sha.as_deref().map(|sha| sha.get(..7).unwrap_or(sha).to_owned()).unwrap_or_default();
            if let Some(result) = &check.result {
                let n = result.new.len().to_string();
                panel = panel.child(chip(tr("bench_write_fails_before").replace("{n}", &n).replace("{commit}", &short), IconName::Check, result.new.is_empty()))
                    .child(chip(tr("bench_write_passes_after").replace("{n}", &n).replace("{p}", &result.passing.len().to_string()), IconName::Check, result.new.is_empty()));
                for warning in result.warnings.iter().chain(result.broken_with_solution.iter()) {
                    panel = panel.child(hint(warning.clone()));
                }
            }
            if !check.grade_command.is_empty() {
                panel = panel.child(chip(tr("bench_write_grade_by").replace("{comando}", &check.grade_command), IconName::SquareTerminal, false));
            }
            match check.state {
                CheckPhase::Failed | CheckPhase::Interrupted => {
                    panel = panel.child(settings_alert_banner(theme::Alert::Danger, check.error.clone().unwrap_or_else(|| tr("bench_write_check_failed"))));
                }
                CheckPhase::Saved => {
                    panel = panel.child(chip(tr("bench_write_saved_at").replace("{caminho}", check.saved_path.as_deref().unwrap_or_default()), IconName::Check, false));
                }
                _ => {}
            }
        } else if page.shown_check().is_some_and(|c| c.state != CheckPhase::Saved) {
            panel = panel.child(hint(tr("bench_write_check_stale")));
        }
        // A leitura da conferência falhou (o acompanhamento para aí): o motivo e outra leitura.
        if let Some(error) = page.check.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.check.loading) {
            panel = panel.child(settings_alert_banner(theme::Alert::Danger, error.clone()))
                .child(div().flex().child(press("bench-retry-check", Look::Plain).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_bench_check(cx)))));
        }
        let start_error = page.starting.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.starting.loading).cloned();
        let store_error = page.storing.value.as_ref().and_then(|v| v.as_ref().err()).filter(|_| !page.storing.loading).cloned();
        panel = panel.children(start_error.map(|e| settings_alert_banner(theme::Alert::Danger, e))).children(store_error.map(|e| settings_alert_banner(theme::Alert::Danger, e)));
        let passed = check.filter(|c| c.state == CheckPhase::Passed).map(|c| c.check_id.clone());
        let can_check = body.is_some() && !running && !page.starting.loading;
        let check_button = Button::new("bench-write-check").label(tr("bench_write_check")).icon(IconName::Play).disabled(!can_check)
            .on_click(cx.listener(move |this, _, _, cx| if let Some(body) = body.clone() { this.start_bench_check(body, cx) }));
        let run = page.passed_check(form).cloned().map(|check| self.bench_run_written(&check, form, cx));
        let (run_block, fill) = run.map_or((None, None), |(block, fill)| (Some(block), fill));
        let save_button = Button::new("bench-write-save").primary().label(tr("bench_write_save")).disabled(passed.is_none() || page.storing.loading)
            .on_click(cx.listener({ let passed = passed.clone(); move |this, _, _, cx| if let Some(id) = passed.clone() { this.store_bench_case(id, None, cx) } }));
        let save_run = passed.clone().filter(|_| run_block.is_some()).map(|id| Button::new("bench-write-save-run").ghost().label(tr("bench_write_save_run"))
            .disabled(fill.is_none() || page.storing.loading)
            .on_click(cx.listener(move |this, _, _, cx| if let Some(fill) = fill.clone() { this.store_bench_case(id.clone(), Some(fill), cx) })));
        panel.children(run_block)
            .child(div().mt(px(6.)).flex().flex_wrap().gap(px(8.)).child(check_button).child(save_button).children(save_run))
            .when(CasesUi::check_body(form).is_none(), |el| el.child(hint(tr("bench_write_missing"))))
    }
}

/// A contagem ao lado do título, como na aba.
pub(super) fn badge(count: usize) -> Div {
    div().px(px(7.)).py(px(1.)).rounded_full().bg(theme::warning().opacity(0.18)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::warning_text()).child(count.to_string())
}

#[cfg(test)]
mod tests {
    // Sem `use super::*`: o glob traz o `test` do gpui_kit, que toma o lugar do `#[test]`.
    use super::{CasesUi, per_case, review_failure, run_on, written_case};
    use super::super::PageUi;
    use super::super::new_run::Prefill;
    use crate::api::bench::{CaseCheck, CaseDetail, CaseForm, CheckPhase, CheckRequest, CompetitorEntry, Draft, Estimate, EstimateCompetitor, ReviewItem, SuiteCases, SuiteRef};
    use serde_json::json;

    fn draft(revision: u64, case: Option<CaseForm>) -> Draft { Draft { revision, request_id: "req-1".into(), new_run: None, case } }

    fn form() -> CaseForm {
        CaseForm { suite: "/s/loja".into(), repo: "loja".into(), base_commit: "abc1234".into(), category: "front".into(),
            prompt: "# Rótulo\n\nMostrar o rótulo.".into(), tests: "src/a.test.ts\n\n src/b.test.ts ".into(), solution_commit: "def5678".into(), ..Default::default() }
    }

    /// Reabrir a página (o app, outro aparelho) relê o caso do rascunho do servidor: o formulário volta como estava.
    #[test]
    fn the_written_case_is_read_back_from_the_server_draft() {
        let mut page = CasesUi::default();
        let seq = page.draft.start();
        assert!(!page.receive_draft(seq, Ok(draft(3, None))));
        let saved = page.edit(Some("/s/loja"), |f| *f = form()).unwrap();
        let body = page.save_body().unwrap();
        assert_eq!(body["expected_revision"], 3);
        assert!(body.get("new_run").is_none(), "a gravação do caso não mexe na Nova rodada");
        let stored: CaseForm = serde_json::from_value(body["case"].clone()).unwrap();
        assert_eq!(stored, form());
        page.saved(saved, draft(4, Some(stored.clone())));
        assert!(page.save_body().is_none(), "nada pendente depois de gravar");

        let mut reopened = CasesUi::default();
        reopened.opened();
        let seq = reopened.draft.start();
        assert!(!reopened.receive_draft(seq, Ok(draft(4, Some(stored.clone())))));
        assert_eq!(reopened.current(Some("/outra")), stored);
        assert!(reopened.refill, "os campos se enchem com o que o servidor guardou");
        let body = CasesUi::check_body(&reopened.current(None)).unwrap();
        assert_eq!((&body["tests"], &body["category"], body.get("clone")), (&json!(["src/a.test.ts", "src/b.test.ts"]), &json!("front"), None));
    }

    /// Mudança daqui ainda não gravada não some quando o rascunho chega: grava de novo sobre a versão nova.
    #[test]
    fn a_pending_case_edit_survives_the_draft_arriving() {
        let mut page = CasesUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(1, None)));
        page.edit(None, |f| f.prompt = "meu pedido".into());
        let seq = page.draft.start();
        assert!(page.receive_draft(seq, Ok(draft(9, Some(form())))));
        assert_eq!(page.current(None).prompt, "meu pedido");
        assert_eq!(page.save_body().unwrap()["expected_revision"], 9);
    }

    /// O servidor guarda `src\a.test.ts` como `src/a.test.ts` e sem repetidos: a conferência aprovada continua deste formulário.
    #[test]
    fn a_check_matches_the_tests_as_the_server_stores_them() {
        let mut typed = form();
        typed.tests = "src\\a.test.ts\nsrc/a.test.ts\n src/b.test.ts".into();
        let request = CheckRequest { suite: typed.suite.clone(), repo: typed.repo.clone(), base_commit: "abc1234".into(), category: Some("front".into()),
            prompt: typed.prompt.clone(), tests: vec!["src/a.test.ts".into(), "src/b.test.ts".into()], solution_commit: "def5678".into(), ..Default::default() };
        let check = CaseCheck { state: CheckPhase::Passed, request, ..Default::default() };
        assert!(CasesUi::check_matches(&check, &typed));
        assert_eq!(CasesUi::check_body(&typed).unwrap()["tests"], json!(["src/a.test.ts", "src/b.test.ts"]));
    }

    /// Escolher outra suíte depois de escrever: o caso vai junto, com o texto, e o repositório volta ao da suíte nova.
    #[test]
    fn picking_another_suite_moves_the_written_case() {
        let mut page = CasesUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(1, Some(form()))));
        let saving = page.pick_suite("/s/outra".into());
        assert!(saving.is_some(), "a troca vai para o rascunho");
        let moved = page.current(None);
        assert_eq!((moved.suite.as_str(), moved.repo.as_str(), moved.prompt.as_str()), ("/s/outra", "", form().prompt.as_str()));
        assert_eq!(page.pick_suite("/s/outra".into()), None, "a mesma suíte não grava de novo");
        assert_eq!(CasesUi::default().pick_suite("/s/x".into()), None, "sem caso escrito, só a lista muda");
    }

    /// Abrir outro caso não mostra o pedido do anterior enquanto o novo chega.
    #[test]
    fn opening_another_case_hides_the_previous_detail() {
        let mut page = CasesUi::default();
        page.detail_for = Some(("/s".into(), "A".into()));
        let seq = page.detail.start();
        assert!(page.detail.finish(seq, Ok(CaseDetail { id: "A".into(), ..Default::default() })));
        page.detail_shown = page.detail_for.clone();
        assert!(matches!(page.open_detail(), Some(Ok(d)) if d.id == "A"));
        page.detail_for = Some(("/s".into(), "B".into()));
        page.detail.start();
        assert!(page.open_detail().is_none(), "o de A não aparece como de B");
    }

    /// Uma gravação que volta depois da leitura mais nova não traz a versão de antes.
    #[test]
    fn a_late_case_save_keeps_the_newer_draft() {
        let mut page = CasesUi::default();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(3, None)));
        let saving = page.edit(None, |f| f.prompt = "x".into()).unwrap();
        let seq = page.draft.start();
        page.receive_draft(seq, Ok(draft(5, Some(form()))));
        page.saved(saving, draft(4, None));
        assert_eq!(page.draft.ok().map(|d| d.revision), Some(5));
        page.draft_moved(draft(4, None));
        assert_eq!(page.draft.ok().map(|d| d.revision), Some(5), "nem pela outra aba");
    }

    #[test]
    fn dropping_a_test_needs_the_confirmation() {
        let mut page = CasesUi::default();
        assert_eq!(page.confirm_drop(), None, "sem o Tirar, confirmar não tira nada");
        page.ask_drop("C-1".into(), "t::a".into());
        assert!(!page.action.loading, "o Tirar só abre o diálogo");
        assert_eq!(page.confirm_drop(), Some(("C-1".to_owned(), "t::a".to_owned())));
        assert_eq!(page.confirm_drop(), None, "uma confirmação, um pedido");
    }

    /// A recusa do Manter ou Tirar aparece no item pedido, não nos outros; a rodada da suíte por terminar tem a frase do app.
    #[test]
    fn a_refused_review_action_shows_on_its_item() {
        crate::i18n::english_in_this_thread(false);
        let mut page = CasesUi::default();
        let seq = page.start_action("C-1", "t::a");
        assert_eq!(page.action_error("C-1", "t::a"), None, "esperando a resposta");
        let mut refused = crate::api::Failure::local("a última rodada desta suíte ainda não terminou");
        (refused.status, refused.code) = (Some(409), Some("bench_case_run_unfinished".into()));
        assert!(page.action.finish(seq, Err(review_failure(&refused))));
        assert_eq!(page.action_error("C-1", "t::a"), Some(crate::i18n::tr("bench_cases_run_unfinished")));
        assert_ne!(crate::i18n::tr("bench_cases_run_unfinished"), "bench_cases_run_unfinished", "a frase existe");
        assert_eq!((page.action_error("C-1", "t::b"), page.action_error("C-2", "t::a")), (None, None), "os outros itens ficam sem o erro");
    }

    /// A aba Casos mostra quantos testes esperam revisão; vazio ou sem leitura, nenhum.
    #[test]
    fn the_cases_tab_counts_the_tests_to_review() {
        let mut page = PageUi::default();
        assert_eq!(page.cases_badge(), None);
        let seq = page.cases.list.start();
        let item = |case: &str| ReviewItem { case: case.into(), test: "t::x".into(), ..Default::default() };
        page.cases.list.finish(seq, Ok(SuiteCases { suite: SuiteRef { path: "/s".into(), name: "s".into() }, review: vec![item("A"), item("B")], ..Default::default() }));
        assert_eq!(page.cases_badge(), Some(2));
        let seq = page.cases.list.start();
        page.cases.list.finish(seq, Ok(SuiteCases::default()));
        assert_eq!(page.cases_badge(), None);
    }

    /// O Salvar vale só para a conferência deste formulário: mudou o pedido depois de conferir, confere de novo.
    #[test]
    fn a_check_counts_only_for_the_form_it_checked() {
        let form = form();
        let body = CasesUi::check_body(&form).unwrap();
        let request: CheckRequest = serde_json::from_value(body).unwrap();
        let check = CaseCheck { check_id: "chk-1".into(), state: CheckPhase::Passed, request, ..Default::default() };
        assert!(CasesUi::check_matches(&check, &form));
        let mut changed = form.clone();
        changed.prompt.push_str(" Mais.");
        assert!(!CasesUi::check_matches(&check, &changed));
        assert!(CasesUi::check_body(&CaseForm { tests: " \n".into(), ..form }).is_none(), "sem teste não confere");
    }

    /// "Salvar e rodar…": os competidores marcados no caso (sem mexer, os da Nova rodada que estão na lista) e o caso
    /// salvo vão para a Nova rodada; o custo por caso sai da média da suíte, e sem base diz que não tem.
    #[test]
    fn save_and_run_takes_the_saved_case_and_the_marked_competitors() {
        crate::i18n::english_in_this_thread(false);
        let listed = vec![CompetitorEntry { id: "a".into(), ..Default::default() }, CompetitorEntry { id: "b".into(), ..Default::default() }];
        let mut form = form();
        assert_eq!(run_on(&form, &["a".to_owned(), "sumiu".to_owned()], &listed), ["a"]);
        form.run_on = Some(vec!["b".into()]);
        assert_eq!(run_on(&form, &["a".to_owned()], &listed), ["b"], "a escolha do caso vale sobre a da Nova rodada");
        form.run_on = Some(Vec::new());
        assert!(run_on(&form, &["a".to_owned()], &listed).is_empty(), "desmarcar tudo fica desmarcado");
        let check = CaseCheck { check_id: "chk-1".into(), case_id: "ESCRITO-1".into(), state: CheckPhase::Passed, ..Default::default() };
        assert_eq!(written_case(&check, &form, vec!["b".into()]),
            Prefill { suite: "/s/loja".into(), cases: vec!["ESCRITO-1".into()], competitors: Some(vec!["b".into()]), env: None });
        let estimate = Estimate { cases: 4, competitors: vec![
            EstimateCompetitor { id: "a".into(), usd: 8., agent_s: Some(1200.), ..Default::default() },
            EstimateCompetitor { id: "b".into(), unestimated: 4, time_unestimated: 4, ..Default::default() },
        ], ..Default::default() };
        let a = per_case(&estimate, "a").unwrap();
        assert!(a.starts_with("~US$ 2,00") && a.ends_with("~5 min"), "{a}");
        assert_eq!(per_case(&estimate, "b"), None);
    }
}
