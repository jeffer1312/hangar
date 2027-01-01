//! A revisão da branch no painel lateral: a leitura com prazo, o cartão de estado e a atividade dela.
use super::*;
use super::super::harness::grouped_number;
use super::super::rows::counted;
use super::super::side::parts::{self, Mood, Room};

/// Com o pipeline andando, o cartão relê mais cedo do que o chip.
const RUNNING_TTL: Duration = Duration::from_secs(20);
/// O fim do turno relê a revisão, mas não duas vezes seguidas.
const TURN_FLOOR: Duration = Duration::from_secs(5);
/// Checks com nome e tempo à vista, e os que falharam no cartão bloqueado.
const JOBS_SHOWN: usize = 4;
const FAILED_SHOWN: usize = 3;
/// Acima disto a barra soma por estado: um segmento por check viraria risco.
const SEGMENTS_MAX: usize = 48;
const TIGHT: f32 = 280.;

/// A leitura do detalhe da revisão da pasta da sessão aberta.
pub(super) struct PanelRead {
    key: (String, String),
    branch: String,
    /// Instante do último fim de turno visto; mudou, relê.
    turn: Option<u64>,
    asked: Instant,
    loading: bool,
    data: Option<Rc<BranchReview>>,
    /// Por que a última leitura não veio, para o log não repetir a mesma falha.
    failed: Option<String>,
}

impl PanelRead {
    fn running(&self) -> bool {
        self.data.as_ref().and_then(|data| data.review.as_ref()).is_some_and(|d| d.summary.state == "open" && matches!(d.summary.pipeline.as_deref(), Some("running" | "pending")))
    }

    fn due(&self, turn: Option<u64>) -> bool {
        let age = self.asked.elapsed();
        !self.loading && (age > if self.running() { RUNNING_TTL } else { CHIP_TTL } || turn.is_some() && turn != self.turn && age > TURN_FLOOR)
    }
}

/// A revisão que o painel mostra: o resumo, e o detalhe quando já chegou.
#[derive(Clone)]
pub(in crate::app) struct PanelReview { summary: Summary, data: Option<Rc<BranchReview>> }

impl PanelReview {
    fn detail(&self) -> Option<&Detail> { self.data.as_ref()?.review.as_ref() }

    pub(in crate::app) fn open(&self) -> bool { self.summary.state == "open" }
}

/// O que a pasta tem sem commit, para o rodapé do cartão.
#[derive(Clone, Copy)]
pub(in crate::app) struct Uncommitted { pub files: u64, pub added: u64, pub removed: u64 }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict { Merged, Closed, Draft, Blocked, Running, Waiting, Checking, Ready }

/// Uma palavra para o estado da revisão. Sem o detalhe (`merge`), só o que o resumo já prova.
fn verdict(summary: &Summary, merge: Option<&Merge>) -> Verdict {
    match summary.state.as_str() { "merged" => return Verdict::Merged, "closed" => return Verdict::Closed, _ => {} }
    if summary.draft { return Verdict::Draft; }
    let codes = merge.map_or(&[][..], |merge| merge.blockers.as_slice());
    let has = |code: &str| codes.iter().any(|c| c == code);
    let pipeline = summary.pipeline.as_deref();
    if matches!(pipeline, Some("failed" | "canceled")) || summary.conflicts == Some(true)
        || ["conflict", "pipeline_failed", "changes_requested", "threads_open", "behind", "blocked"].into_iter().any(has) { return Verdict::Blocked; }
    if matches!(pipeline, Some("running" | "pending")) || has("pipeline_running") { return Verdict::Running; }
    if has("approval_required") { return Verdict::Waiting; }
    match merge {
        None => Verdict::Checking,
        Some(_) if has("checking") => Verdict::Checking,
        // A conta sem permissão não muda o estado da revisão: ela está pronta para quem puder.
        Some(merge) if merge.can_merge || codes.iter().all(|code| code == "not_allowed") && !codes.is_empty() => Verdict::Ready,
        Some(_) => Verdict::Blocked,
    }
}

impl Verdict {
    fn look(self) -> (Mood, IconName, &'static str) {
        match self {
            Self::Merged => (Mood::Calm, IconName::GitMerge, "side_review_merged"),
            Self::Closed => (Mood::Quiet, IconName::GitPullRequestClosed, "side_review_closed"),
            Self::Draft => (Mood::Quiet, IconName::GitPullRequestDraft, "side_review_draft"),
            Self::Blocked => (Mood::Bad, IconName::CircleX, "side_review_blocked"),
            Self::Running => (Mood::Calm, IconName::CircleDashed, "side_review_running"),
            Self::Waiting => (Mood::Calm, IconName::Hourglass, "side_review_waiting"),
            Self::Checking => (Mood::Quiet, IconName::GitPullRequest, "side_review_checking"),
            Self::Ready => (Mood::Good, IconName::GitMerge, "side_review_ready"),
        }
    }
}

/// "9m03s", "44s".
fn job_time(seconds: u64) -> String {
    match seconds { 0..60 => format!("{seconds}s"), 60..3600 => format!("{}m{:02}s", seconds / 60, seconds % 60), _ => format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60) }
}

fn job_failed(job: &Job) -> bool { matches!(job.status.as_str(), "failed" | "canceled") }

fn job_running(job: &Job) -> bool { matches!(job.status.as_str(), "running" | "pending") }

/// "19 passaram · 3 puladas", só o que houver; estreito, sem as puladas.
fn job_counts(jobs: &[Job], narrow: bool) -> String {
    let count = |test: &dyn Fn(&Job) -> bool| jobs.iter().filter(|job| test(job)).count();
    [("tools_failed", count(&job_failed)), ("side_agents_running", count(&job_running)), ("side_jobs_passed", count(&|job| job.status == "success")),
        ("side_jobs_skipped", if narrow { 0 } else { count(&|job| job.status == "skipped") })]
        .into_iter().filter(|(_, n)| *n > 0).map(|(key, n)| counted(key, n)).collect::<Vec<_>>().join(" · ")
}

fn job_color(status: &str) -> Hsla {
    match status { "success" => theme::success(), "failed" | "canceled" => theme::danger(), "running" | "pending" => theme::warning(), _ => theme::faint().opacity(0.45) }
}

/// Os checks que valem o espaço: o que anda, depois o que mais demora.
fn main_jobs(jobs: &[Job]) -> Vec<&Job> {
    let mut picked: Vec<&Job> = jobs.iter().filter(|job| job.status != "skipped").collect();
    picked.sort_by_key(|job| (!job_running(job), std::cmp::Reverse(job.duration.unwrap_or(0))));
    picked.truncate(JOBS_SHOWN);
    picked
}

fn job_entry(job: &Job) -> Div {
    let end = match job.status.as_str() {
        "success" => job.duration.map(job_time),
        _ => Some(job_word(&job.status)),
    };
    div().min_w_0().flex().items_center().gap(px(4.))
        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(job.name.clone()))
        .children(end.map(|end| div().flex_shrink_0().text_color(if job_failed(job) { theme::danger_text() } else { theme::muted() }).child(end)))
}

/// O número e a base em negrito. A base fecha a frase e pode trazer o mesmo número no nome ("release/2").
fn behind_marks(text: &str, number: &str, base: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let bold = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let base = text.rfind(base).map(|at| at..at + base.len());
    let number = text.find(number).map(|at| at..at + number.len()).filter(|range| base.as_ref().is_none_or(|base| range.end <= base.start));
    number.into_iter().chain(base).map(|range| (range, bold)).collect()
}

fn job_word(status: &str) -> String {
    tr(match status { "failed" => "side_job_failed", "canceled" => "side_job_canceled", "running" => "side_job_running", "pending" => "side_job_pending", "skipped" => "side_job_skipped", _ => "side_job_passed" })
}

/// A primeira linha de um comentário como se lê: sem marcas de bot nem de Markdown.
fn plain_line(body: &str) -> Option<String> {
    let clean = readable_body(&image_text(body));
    if clean.starts_with("<!--") { return None; }
    let mut fenced = false;
    clean.lines().map(str::trim).find_map(|line| {
        if line.starts_with("```") { fenced = !fenced; return None; }
        if fenced { return None; }
        let line = line.trim_start_matches(['#', '>', '-', ' ']);
        let line = line.replace(['*', '`'], "").split('|').map(|part| part.trim().trim_matches('_').trim()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        (!line.is_empty()).then_some(line)
    })
}

/// A linha do código que a thread comenta: a última do trecho, sem o sinal do diff.
fn commented_code(thread: &Thread) -> Option<String> {
    let line = thread.code.lines().rev().find(|line| !line.trim().is_empty() && !line.starts_with("@@"))?;
    Some(line.strip_prefix(['+', '-', ' ']).unwrap_or(line).trim().to_owned()).filter(|line| !line.is_empty())
}

/// "31 dez, 09:50"; no painel estreito, só a hora.
fn stamp(at: &str, narrow: bool) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(at) else { return String::new() };
    let at = at.with_timezone(&chrono::Local).naive_local();
    if narrow { at.format("%H:%M").to_string() } else { super::super::status::date_time(at) }
}

fn activity_icon(kind: &str) -> IconName {
    match kind {
        "reviewed" | "approved" | "ready" => IconName::Check,
        "comment" => IconName::MessageCircle,
        "commit" | "force_pushed" => IconName::GitCommitHorizontal,
        "merged" => IconName::GitMerge,
        "changes_requested" | "closed" => IconName::CircleX,
        _ => IconName::Pencil,
    }
}

/// O texto da atividade; comentário que é só marca de bot sai da lista, e o commit é a própria mensagem.
fn activity_line(a: &Activity) -> Option<String> {
    match a.kind.as_str() {
        "comment" | "note" => Some(activity_text(&Activity { text: plain_line(&a.text)?, ..a.clone() })),
        "commit" => a.text.lines().next().map(str::to_owned),
        _ => Some(activity_text(a)),
    }
}

/// O que vai à conversa quando a mesclagem está travada: as threads abertas ou, sem elas, os motivos.
fn blocked_prompt(d: &Detail) -> String {
    let open: Vec<&Thread> = d.threads.iter().filter(|t| !t.resolved).collect();
    if !open.is_empty() { return thread_prompt(&d.summary, &open); }
    let failed: Vec<String> = d.jobs.iter().filter(|job| job_failed(job)).map(|job| job.name.clone()).collect();
    let mut why: Vec<String> = d.merge.blockers.iter().map(|code| blocker_text(code)).collect();
    if !failed.is_empty() { why.push(tr("side_review_failed_jobs").replace("{jobs}", &failed.join(", "))); }
    tr("side_review_fix_prompt").replace("{review}", &d.summary.number_label()).replace("{title}", &d.summary.title)
        .replace("{reasons}", &why.join(", ")).replace("{url}", &d.summary.url)
}

fn row(icon: IconName, ink: Hsla, text: AnyElement, tail: Option<AnyElement>) -> Div {
    div().w_full().min_w_0().flex().items_center().gap(px(8.)).text_size(px(13.)).line_height(px(20.)).text_color(theme::text())
        .child(chrome::small_icon(icon, 16., ink).flex_shrink_0())
        .child(div().flex_1().min_w_0().truncate().child(text))
        .children(tail.map(|tail| div().flex_shrink_0().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(tail)))
}

/// Um segmento por check; em revisão com checks demais, um por estado, na proporção.
fn segments(jobs: &[Job]) -> Div {
    let bar = div().w_full().mt(px(8.)).h(px(6.)).flex().gap(px(3.));
    let piece = |status: &str, share: f32| div().flex_grow(share).flex_basis(px(0.)).min_w(px(1.)).h_full().rounded(px(2.)).bg(job_color(status));
    if jobs.len() <= SEGMENTS_MAX { return bar.children(jobs.iter().map(|job| piece(&job.status, 1.))); }
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for job in jobs {
        match groups.iter_mut().find(|(status, _)| *status == job.status) { Some((_, n)) => *n += 1, None => groups.push((&job.status, 1)) }
    }
    bar.children(groups.into_iter().map(|(status, n)| piece(status, n as f32)))
}

fn thread_note(thread: &Thread) -> Div {
    let first = thread.comments.first();
    let place = thread.file.as_deref().map(|file| crate::composer::basename(file).to_owned()).map(|file| match thread.line {
        Some(line) => tr("side_review_place").replace("{file}", &file).replace("{line}", &line.to_string()),
        None => file,
    });
    let quiet = |text: String| div().mt(px(4.)).w_full().min_w_0().text_size(px(12.)).line_height(px(16.)).text_color(theme::muted()).child(text);
    div().w_full().min_w_0().flex().flex_col().p(px(12.)).rounded(px(8.)).border_1().border_color(theme::border()).bg(theme::text().opacity(0.025))
        .child(row(if first.is_some_and(|c| c.bot) { IconName::Bot } else { IconName::CircleUserRound }, theme::faint(),
            parts::strong(first.map(|c| c.author.clone()).unwrap_or_default()).truncate().into_any_element(),
            Some(div().text_color(theme::danger_text()).child(tr("side_review_thread_open")).into_any_element())))
        .children(place.map(|place| quiet(place).truncate()))
        .children(first.and_then(|c| plain_line(&c.body)).map(|line| quiet(line).whitespace_normal().line_clamp(2).text_ellipsis()))
        .children(commented_code(thread).map(|code| div().mt(px(8.)).w_full().min_w_0().truncate().font_family(theme::MONO).text_size(px(12.)).line_height(px(16.))
            .text_color(theme::text()).child(code)))
}

impl Hangar {
    /// A revisão da branch da sessão aberta. Pede o detalhe quando o anterior venceu, o turno acabou ou a branch mudou; até ele
    /// chegar, vale o resumo do chip.
    pub(in crate::app) fn panel_review(&mut self, cx: &mut Context<Self>) -> Option<PanelReview> {
        let place = self.selected.as_ref().and_then(|session| {
            let turn = if session.state == "working" { None } else { session.last_activity.map(f64::to_bits) };
            Some((session.git_dir()?.to_owned(), session.branch.clone()?, turn, self.session_api()?))
        });
        // Sem branch não há revisão, e a falha da sessão anterior não é desta.
        let Some((dir, branch, turn, api)) = place else { self.reviews.panel = None; return None };
        let key = (super::super::servers::norm(&api.identity()), dir);
        let same = self.reviews.panel.as_ref().is_some_and(|read| read.key == key && read.branch == branch);
        if !same { self.reviews.panel = None; }
        if self.reviews.panel.as_ref().is_none_or(|read| read.due(turn)) {
            let asked = Instant::now();
            let (data, failed) = self.reviews.panel.take().map(|read| (read.data, read.failed)).unwrap_or_default();
            self.reviews.panel = Some(PanelRead { key: key.clone(), branch, turn, asked, loading: true, data, failed });
            let job = fetch_branch(&self.runtime, api, key.1.clone(), false);
            let chip = key.clone();
            cx.spawn(async move |this, cx| {
                let result = job.await.unwrap_or_else(|_| Err(Failure::local("connection_failed")));
                let running = this.update(cx, |this, cx| {
                    // Outra sessão, outra branch ou um pedido mais novo: esta resposta não é da que está à vista.
                    let read = this.reviews.panel.as_mut().filter(|read| read.asked == asked)?;
                    read.loading = false;
                    match result {
                        Ok(data) => {
                            let data = prepared(data);
                            this.reviews.chips.insert(chip, (asked, data.best_summary().cloned()));
                            (read.data, read.failed) = (Some(data), None);
                        }
                        // Servidor sem a rota ou que não a abre para esta conta: não há revisão a mostrar.
                        Err(error) if matches!(error.status, Some(403 | 404)) => {
                            (read.data, read.failed) = (None, None);
                            this.reviews.chips.insert(chip, (asked, None));
                        }
                        Err(error) => {
                            let reason = failure_text(&error);
                            if read.failed.as_ref() != Some(&reason) { crate::log_line(&format!("painel: leitura da revisão da branch falhou: {reason}")); }
                            read.failed = Some(reason);
                        }
                    }
                    let running = read.running();
                    this.notify_areas(panes::AreaSet::SIDE | panes::AreaSet::BOTTOM, cx);
                    Some(running)
                }).ok().flatten();
                let Some(running) = running else { return };
                // Sem nada mudando na conversa não haveria outro desenho para reler. Com o painel fechado, o aviso não desenha nada e a espera acaba.
                cx.background_executor().timer(if running { RUNNING_TTL } else { CHIP_TTL } + Duration::from_secs(1)).await;
                let _ = this.update(cx, |this, cx| {
                    if !this.window_tray.hidden && this.reviews.panel.as_ref().is_some_and(|read| read.asked == asked) { this.notify_areas(panes::AreaSet::SIDE, cx); }
                });
            }).detach();
        }
        let read = self.reviews.panel.as_ref()?;
        let data = read.data.clone();
        let summary = match &data {
            Some(data) => data.best_summary().cloned(),
            // O chip é por pasta: o resumo guardado pode ser da branch anterior.
            None => self.reviews.chips.get(&key).and_then(|(_, summary)| summary.clone()).filter(|summary| summary.source == read.branch),
        }?;
        Some(PanelReview { summary, data })
    }

    /// O que impede o servidor de ler revisões desta branch e só a pessoa resolve. A leitura que falhou sozinha vai ao log e se repete.
    pub(in crate::app) fn panel_review_blocked(&self) -> Option<String> {
        self.reviews.panel.as_ref()?.data.as_ref()?.unread_text().map(|(title, _)| title)
    }

    /// A próxima vez que o painel desenhar, ele lê a revisão de novo, com a de agora à vista.
    pub(in crate::app) fn forget_panel_review(&mut self) {
        let Some(read) = self.reviews.panel.as_mut() else { return };
        read.loading = false;
        read.asked = read.asked.checked_sub(CHIP_TTL * 2).unwrap_or(read.asked);
    }

    /// O cartão de estado da revisão. `titled`: o título dela entra; com o ticket logo abaixo, ele já diz o assunto.
    pub(in crate::app) fn render_review_state(&self, review: &PanelReview, local: Option<Uncommitted>, titled: bool, room: Room, cx: &mut Context<Self>) -> Div {
        let (s, detail) = (&review.summary, review.detail());
        let state = verdict(s, detail.map(|d| &d.merge));
        let blocked = state == Verdict::Blocked;
        let (mood, icon, title) = state.look();
        let kind = tr(if s.gitlab() { "review_kind_mr" } else { "review_kind_pr" });
        let title = tr(title).replace("{kind}", &kind);
        let badge = match state {
            Verdict::Merged => parts::pill(tr("review_state_merged"), Mood::Calm),
            Verdict::Closed => parts::pill(tr("review_state_closed"), Mood::Quiet),
            Verdict::Draft => parts::pill(tr("review_state_draft"), Mood::Quiet),
            _ => parts::pill(tr("review_state_open"), if blocked { Mood::Quiet } else { Mood::Good }),
        };
        let flow = div().w_full().min_w_0().flex().items_center().gap(px(6.)).text_size(px(12.)).line_height(px(16.)).text_color(theme::muted())
            .child(chrome::small_icon(IconName::GitBranch, 14., theme::faint()).flex_shrink_0())
            .child(div().min_w_0().truncate().child(s.source.clone()))
            .child(chrome::small_icon(IconName::ArrowRight, 14., theme::faint()).flex_shrink_0())
            .child(parts::strong(s.target.clone()).flex_shrink_0().max_w(relative(0.5)).truncate());
        let label = format!("{kind} {}: {}", s.number_label(), s.title);
        let head = parts::floor(room, true).id("side-review-open").cursor_pointer().hover(|el| el.bg(theme::hover()))
            .focusable().tab_stop(true).role(Role::Button).aria_label(label).focus_visible(|el| el.bg(theme::hover()))
            .on_click(cx.listener(|this, _, window, cx| this.open_git_review(window, cx)))
            .child(parts::eyebrow(parts::brand(&s.provider), div().child(format!("{kind} {}", s.number_label())), Some(s.repo.clone()), Some(badge)))
            .child(parts::hero(room, mood, icon, title, None, Some(flow.into_any_element())))
            .when(titled, |el| el.child(div().mt(px(12.)).whitespace_normal().text_size(px(13.)).line_height(px(20.)).text_color(theme::muted()).child(s.title.clone())));
        let body = detail.map(|d| if blocked { self.review_blockers(d, room, cx) } else { self.review_jobs(d, room, cx) }).unwrap_or_default();
        let open = s.open_threads.map_or_else(|| detail.map(|d| d.threads.iter().filter(|t| !t.resolved).count()), |n| Some(n as usize));
        let changed = detail.map(|d| {
            let (added, removed) = d.files.iter().fold((0, 0), |(a, r), f| (a + u64::from(f.additions), r + u64::from(f.deletions)));
            div().flex().flex_wrap().items_center().gap_x(px(12.)).gap_y(px(4.))
                .child(div().flex().items_center().gap(px(6.)).child(parts::strong(counted("capsule_files", d.files.len()))).children(parts::diff(added, removed)))
                .when(!blocked, |el| el.children(open.map(|n| div().child(counted("side_threads_count", n)))))
        });
        let send = (blocked && !self.open_read_only()).then(|| detail.map(blocked_prompt)).flatten().map(|text| Button::new("side-review-send")
            .custom(ButtonCustomVariant::new(cx).color(theme::accent()).foreground(theme::on_accent_or_white()).hover(theme::accent_press()).active(theme::accent_press()))
            .bg(theme::accent()).h(px(28.)).px(px(12.)).rounded(px(8.)).accessibility_label(tr("side_review_send"))
            .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(tr("side_review_send"))
                .child(Icon::new(IconName::CornerDownLeft).size(px(14.))))
            .on_click(cx.listener(move |this, _, window, cx| {
                let Some(name) = this.selected.as_ref().map(|s| s.name.clone()) else { return };
                this.send_review_threads(SendThreads { server: this.open_server(), sessions: vec![name], text: text.clone() }, window, cx);
            })));
        let local = local.filter(|l| l.files > 0 && !blocked).map(|l| div().flex().items_center().gap(px(6.)).child(tr("side_uncommitted"))
            .child(parts::strong(counted("side_files_short", l.files as usize))).children(parts::diff(l.added, l.removed)));
        let foot = changed.is_some() || local.is_some() || send.is_some();
        parts::card(blocked).child(head).children(body)
            .when(foot, |el| el.child(parts::foot(room).children(changed).children(local).children(send)))
    }

    /// Os checks: contagem, barra e os principais; "Ver N" abre a lista inteira.
    fn review_jobs(&self, d: &Detail, room: Room, cx: &mut Context<Self>) -> Option<Div> {
        let pipeline = d.summary.pipeline.as_deref();
        if d.jobs.is_empty() && pipeline.is_none() { return None; }
        let (icon, ink, title) = match pipeline {
            Some("success") => (IconName::CircleCheck, theme::success_text(), "side_ci_success"),
            Some("failed" | "canceled") => (IconName::CircleX, theme::danger_text(), "side_ci_failed"),
            Some("running" | "pending") => (IconName::CircleDashed, theme::warning_text(), "side_ci_running"),
            _ => (IconName::CircleMinus, theme::faint(), "side_ci_none"),
        };
        let open = self.side.unfolded("jobs");
        let more = d.jobs.len() > JOBS_SHOWN;
        // No painel mínimo a contagem não cabe ao lado do título: desce uma linha.
        let tight = room.width < TIGHT;
        let counts = job_counts(&d.jobs, room.narrow);
        let tail = div().flex().items_center().gap(px(8.)).font_weight(FontWeight::NORMAL).text_color(theme::muted()).when(!tight, |el| el.child(counts.clone()))
            .when(more, |el| el.child(parts::fold_link("side-review-jobs", open, tr("side_show_n").replace("{n}", &d.jobs.len().to_string()), cx)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_side_fold("jobs", cx)))));
        let small = || div().w_full().min_w_0().text_size(px(12.)).line_height(px(16.));
        let main = main_jobs(&d.jobs);
        Some(parts::floor(room, false)
            .child(row(icon, ink, parts::strong(tr(title)).truncate().into_any_element(), Some(tail.into_any_element())))
            .when(tight && !counts.is_empty(), |el| el.child(small().pl(px(24.)).truncate().text_color(theme::muted()).child(counts)))
            .when(!d.jobs.is_empty(), |el| el.child(segments(&d.jobs)))
            .when(!main.is_empty(), |el| el.child(small().mt(px(8.)).flex().flex_wrap().gap_x(px(12.)).gap_y(px(4.)).children(main.into_iter().map(|job| job_entry(job).max_w_full()))))
            .when(open && more, |el| el.child(self.review_all_jobs(&d.jobs, room))))
    }

    fn review_all_jobs(&self, jobs: &[Job], room: Room) -> Div {
        div().w_full().min_w_0().mt(px(12.)).pt(px(12.)).border_t_1().border_color(theme::border()).flex().flex_wrap().gap_y(px(4.)).text_size(px(12.)).line_height(px(20.))
            .children(jobs.iter().map(|job| div().w(relative(if room.narrow { 1. } else { 0.5 })).min_w_0().pr(px(12.)).flex().items_center().gap(px(8.))
                .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(job_color(&job.status))).child(job_entry(job).flex_1())))
    }

    /// Por que não mescla: checks que falharam, atraso da base, os outros motivos e a primeira thread aberta.
    fn review_blockers(&self, d: &Detail, room: Room, cx: &mut Context<Self>) -> Option<Div> {
        let failed: Vec<&Job> = d.jobs.iter().filter(|job| job_failed(job)).collect();
        let behind = d.behind.filter(|n| *n > 0);
        let thread = d.threads.iter().find(|t| !t.resolved);
        let mut rows: Vec<Div> = failed.iter().take(FAILED_SHOWN).map(|job| row(IconName::CircleX, theme::danger_text(), parts::strong(job.name.clone()).truncate().into_any_element(),
            Some(div().text_color(theme::danger_text()).child(job_word(&job.status)).into_any_element()))).collect();
        if failed.len() > FAILED_SHOWN {
            rows.push(div().pl(px(24.)).text_size(px(12.)).text_color(theme::muted()).child(counted("side_jobs_more_failed", failed.len() - FAILED_SHOWN)));
        }
        if let Some(n) = behind {
            let text = tr(if n == 1 { "side_review_behind_1" } else { "side_review_behind" }).replace("{n}", &grouped_number(n)).replace("{base}", &d.summary.target);
            let marks = behind_marks(&text, &grouped_number(n), &d.summary.target);
            rows.push(row(IconName::RotateCcwClock, theme::faint(), div().truncate().child(StyledText::new(text.clone()).with_highlights(marks)).into_any_element(),
                (!room.narrow).then(|| div().text_color(theme::warning_text()).child(tr("side_review_outdated")).into_any_element())));
        }
        // O que já tem linha própria acima ou abaixo não se repete como motivo.
        let told = |code: &str| match code { "pipeline_failed" => !failed.is_empty(), "behind" => behind.is_some(), "threads_open" => thread.is_some(), "not_open" => true, _ => false };
        let mut codes: Vec<&str> = d.merge.blockers.iter().map(String::as_str).filter(|code| !told(code)).collect();
        if d.summary.conflicts == Some(true) && !codes.contains(&"conflict") { codes.push("conflict"); }
        rows.extend(codes.into_iter().map(|code| {
            let text = blocker_text(code);
            row(IconName::CircleX, theme::danger_text(), div().truncate().child(super::super::controls::capitalized(&text)).into_any_element(), None)
        }));
        let checks = failed.is_empty().then(|| self.review_jobs(d, room, cx)).flatten();
        if rows.is_empty() && thread.is_none() { return checks; }
        let reasons = parts::floor(room, false).gap(px(12.)).children(rows).children(thread.map(thread_note));
        Some(match checks { Some(checks) => div().w_full().flex().flex_col().child(reasons).child(checks), None => reasons })
    }

    /// "Atividade do PR": as últimas, com o resto atrás de "Ver tudo".
    pub(in crate::app) fn render_review_activity(&self, review: &PanelReview, few: usize, room: Room, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lines: Vec<(&Activity, String)> = review.detail()?.activity.iter().filter_map(|a| Some((a, activity_line(a)?))).collect();
        if lines.is_empty() { return None; }
        let open = self.side.unfolded("activity");
        let total = lines.len();
        let more = (total > few).then(|| parts::fold_link("side-review-activity", open, tr("side_show_all"), cx)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_side_fold("activity", cx))));
        let kind = tr(if review.summary.gitlab() { "review_kind_mr" } else { "review_kind_pr" });
        Some(div().flex().flex_col()
            .child(parts::section_head(tr("side_review_activity").replace("{kind}", &kind), Some(total.to_string()), more))
            .children(lines.into_iter().take(if open { usize::MAX } else { few }).map(|(a, text)| {
                let who = a.who.clone();
                let all = format!("{who} {text}");
                let bold = HighlightStyle { font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
                let said = div().truncate().child(StyledText::new(all).with_highlights([(0..who.len(), bold)]));
                parts::line(chrome::small_icon(activity_icon(&a.kind), 16., theme::faint()), said, Some(div().child(stamp(&a.at, room.narrow))))
            })).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn summary(pipeline: &str) -> Summary { Summary { state: "open".into(), pipeline: Some(pipeline.into()), ..Default::default() } }
    fn merge(can_merge: bool, codes: &[&str]) -> Merge { Merge { can_merge, blockers: codes.iter().map(|c| (*c).to_owned()).collect(), ..Default::default() } }

    #[test]
    fn the_verdict_only_says_ready_when_the_provider_and_the_checks_agree() {
        assert_eq!(verdict(&summary("success"), Some(&merge(true, &[]))), Verdict::Ready);
        assert_eq!(verdict(&summary("success"), None), Verdict::Checking, "só o resumo não prova que dá para mesclar");
        assert_eq!(verdict(&summary("failed"), Some(&merge(true, &[]))), Verdict::Blocked, "o provedor aceita, o CI não");
        assert_eq!(verdict(&summary("running"), Some(&merge(false, &["pipeline_running"]))), Verdict::Running);
        assert_eq!(verdict(&summary("running"), Some(&merge(false, &["pipeline_running", "threads_open"]))), Verdict::Blocked);
        assert_eq!(verdict(&summary("success"), Some(&merge(false, &["approval_required"]))), Verdict::Waiting);
        assert_eq!(verdict(&summary("success"), Some(&merge(false, &["not_allowed"]))), Verdict::Ready);
        assert_eq!(verdict(&summary("success"), Some(&merge(false, &["checking"]))), Verdict::Checking);
        assert_eq!(verdict(&Summary { conflicts: Some(true), ..summary("success") }, None), Verdict::Blocked);
        assert_eq!(verdict(&Summary { draft: true, ..summary("failed") }, None), Verdict::Draft);
        assert_eq!(verdict(&Summary { state: "merged".into(), ..summary("failed") }, None), Verdict::Merged);
    }

    #[test]
    fn a_base_with_the_same_number_keeps_the_count_in_bold() {
        let marks = |text: &str, n: &str, base: &str| behind_marks(text, n, base).into_iter().map(|(range, _)| text[range].to_owned()).collect::<Vec<_>>();
        assert_eq!(marks("2 commits atrás de release/2", "2", "release/2"), ["2", "release/2"]);
        assert_eq!(marks("Um commit atrás de v1", "1", "v1"), ["v1"], "o número só no nome da base");
    }

    #[test]
    fn a_host_without_login_says_why_the_review_is_missing() {
        crate::i18n::english_in_this_thread(false);
        let of = |state: &str| BranchReview { state: state.into(), host: "github.com".into(), ..Default::default() }.unread_text().map(|(title, _)| title);
        assert_eq!(of("no_login").as_deref(), Some("Sem login em github.com"));
        assert_eq!((of("ok"), of("none"), of("no_remote")), (None, None, None));
    }

    #[test]
    fn a_comment_reads_as_one_plain_line() {
        assert_eq!(plain_line("_Integridade dos dados_ | _Menor_ | _Correção rápida_\n\ntexto").as_deref(), Some("Integridade dos dados · Menor · Correção rápida"));
        assert_eq!(plain_line("```bash\nls\n```\n**Corrija** o `nome`").as_deref(), Some("Corrija o nome"));
        assert_eq!(plain_line("<!-- marca do bot -->"), None);
    }

    #[test]
    fn the_commented_line_is_the_last_of_the_hunk() {
        let thread = |code: &str| Thread { code: code.into(), ..Default::default() };
        assert_eq!(commented_code(&thread("@@ -1 +1 @@\n antes\n+  depois();\n")).as_deref(), Some("depois();"));
        assert_eq!(commented_code(&thread("")), None);
    }

    #[test]
    fn running_checks_come_first_and_skipped_ones_stay_out() {
        let job = |name: &str, status: &str, duration| Job { name: name.into(), status: status.into(), duration };
        let jobs = [job("a", "success", Some(3)), job("b", "skipped", None), job("c", "success", Some(500)), job("d", "running", None)];
        assert_eq!(main_jobs(&jobs).iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["d", "c", "a"]);
        assert_eq!([job_time(3), job_time(543), job_time(3900)], ["3s", "9m03s", "1h05m"]);
    }

    #[test]
    fn a_blocked_review_without_threads_asks_with_the_reasons() {
        crate::i18n::english_in_this_thread(false);
        let detail = Detail { summary: Summary { number: 49, provider: "gitlab".into(), url: "https://x/49".into(), ..summary("failed") },
            merge: merge(false, &["pipeline_failed"]), jobs: vec![Job { name: "verificacoes".into(), status: "failed".into(), duration: None }], ..Default::default() };
        let text = blocked_prompt(&detail);
        assert!(text.contains("!49") && text.contains("verificacoes") && text.contains("https://x/49"), "{text}");
    }
}
