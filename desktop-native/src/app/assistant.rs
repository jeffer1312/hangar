//! Assistente: a conversa com o assistente proativo da máquina dona (a que tem ele ligado). O botão da barra de cima
//! abre esta página, achada perguntando `GET /api/assistant` a cada máquina própria. Mensagens, linhas de rodada sem
//! novidade (com as chamadas que a rodada fez), cartões de tarefa e de ação, o campo de mensagem e as configurações em
//! diálogo. A contagem do botão vem do evento `assistant` da lista de cada máquina.
use super::*;
use super::costs::{empty_state, error_state, loading_state, page_frame};
use super::device::Remote;
use chrono::{Datelike, Local, NaiveDateTime, NaiveTime};
use gpui_kit::component::switch::Switch;
use hangar_api::assistant::{Card, CardBody, CardState, Message, MessageKind, Round, Settings};
use serde::Deserialize;

const TIMEOUT: u64 = 15;
const PAGE: &str = "200";

/// `GET /api/assistant`.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Status {
    pub enabled: bool,
    pub settings: Settings,
    pub machine: String,
    #[serde(default)]
    pub running: bool,
}

struct Machine {
    key: String,
    label: String,
    api: Api,
    /// `None` lendo; `Ok(None)` servidor sem o recurso (404, conta como desligado); `Err` sem resposta útil.
    status: Option<Result<Option<Status>, String>>,
}

/// O formulário do diálogo de configurações.
struct Form {
    enabled: bool,
    times: Entity<InputState>,
    weekdays: Vec<u32>,
    model: String,
    budget: Entity<InputState>,
    machine: String,
    saving: bool,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct Assistant {
    pub(super) open: bool,
    /// A conversa aberta (máquina e nome) quando a página abriu: abrir outra fecha a página.
    selected: Option<(String, String)>,
    seq: u64,
    machines: Vec<Machine>,
    /// A máquina dona (`key`).
    owner: Option<String>,
    messages: Remote<Vec<Message>>,
    /// Rodadas abertas pela linha "ver o que li": `Ok(None)` é rodada apagada (404).
    rounds: HashMap<String, Remote<Option<Round>>>,
    /// Ações em voo: id do cartão, `send`, `run`, `enable` ou `note:<id>`.
    busy: HashSet<String>,
    card_errors: HashMap<String, String>,
    /// A falha da última ação da página (mandar, rodar, ligar).
    notice: Option<String>,
    input: Option<Entity<InputState>>,
    _input_events: Option<Subscription>,
    scroll: ScrollHandle,
    /// Cartões abertos por máquina, do evento `assistant`.
    open_cards: HashMap<String, usize>,
    form: Option<Form>,
}

#[derive(Deserialize)]
struct Event { #[serde(default)] messages_changed: bool, #[serde(default)] open_cards: usize }

/// O que a página mostra.
enum View<'a> { Loading, NoMachine, Unreachable(Vec<String>), Off, Ready(&'a Machine, &'a Status) }

/// A dona entre as respostas: a ligada primeiro (`enabled_at`), como o servidor decide; empate fica com a ordem da lista.
fn pick_owner(enabled: &[Option<Option<&str>>]) -> Option<usize> {
    enabled.iter().enumerate().filter_map(|(i, at)| at.map(|at| (i, at.unwrap_or("~"))))
        .min_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(&b.0))).map(|(i, _)| i)
}

/// "8:00, 14:00 17:00" → ["08:00", "14:00", "17:00"], ordenados e sem repetir; algum inválido ou nenhum é `None`.
fn parse_times(text: &str) -> Option<Vec<String>> {
    let mut times = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        times.push(NaiveTime::parse_from_str(part, "%H:%M").ok()?.format("%H:%M").to_string());
    }
    times.sort();
    times.dedup();
    (!times.is_empty()).then_some(times)
}

/// "0,50" ou "0.5" → 0.5; zero, negativo ou texto é `None`.
fn parse_budget(text: &str) -> Option<f64> {
    text.trim().trim_start_matches("US$").trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.)
}

/// A próxima rodada marcada depois de `now` (hora local da máquina; domingo = 0), na próxima semana no máximo.
fn next_round(times: &[String], weekdays: &[u32], now: NaiveDateTime) -> Option<NaiveDateTime> {
    let mut times: Vec<NaiveTime> = times.iter().filter_map(|t| NaiveTime::parse_from_str(t, "%H:%M").ok()).collect();
    times.sort();
    (0..8).flat_map(|day| {
        let date = now.date() + chrono::Duration::days(day);
        let on = weekdays.contains(&date.weekday().num_days_from_sunday());
        times.iter().filter(move |_| on).map(move |t| date.and_time(*t))
    }).find(|at| *at > now)
}

/// "14:03" hoje, "12/12 14:03" em outro dia.
fn when(at: &str) -> String {
    let Ok(time) = chrono::DateTime::parse_from_rfc3339(at) else { return String::new() };
    let local = time.with_timezone(&Local);
    if local.date_naive() == Local::now().date_naive() { local.format("%H:%M").to_string() } else { local.format("%d/%m %H:%M").to_string() }
}

/// Só o cartão aberto tem botões; `uncertain` nunca ganha um reenviar.
fn card_open(card: &Card) -> bool { card.state == CardState::Open }

fn state_text(card: &Card) -> Option<String> {
    let key = match card.state {
        CardState::Open | CardState::Hidden => return None,
        CardState::Started => "assistant_card_started",
        CardState::Approved => "assistant_card_approved",
        CardState::Sent => "assistant_card_sent",
        CardState::Uncertain => "assistant_card_uncertain",
        CardState::Failed => "assistant_card_failed",
    };
    let text = tr(key);
    Some(match card.error.as_deref().filter(|e| !e.is_empty()) { Some(e) if card.state == CardState::Failed => format!("{text} {e}"), _ => text })
}

/// O agente do cartão entre os que o diálogo conhece.
pub(super) fn known_provider(provider: &str) -> Option<&'static str> {
    ["claude", "codex", "pi", "omp", "kimi", "antigravity"].into_iter().find(|p| *p == provider)
}

fn call_text(call: &hangar_api::assistant::RoundCall) -> String {
    format!("{}({})", call.tool, serde_json::to_string(&call.arguments).unwrap_or_default())
}

impl Hangar {
    /// Como `assistant_call`, com a janela na volta (fechar diálogo, mexer no campo).
    fn assistant_call_in<T: Send + 'static>(&self, job: impl std::future::Future<Output = T> + Send + 'static, window: &mut Window,
        cx: &mut Context<Self>, done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static) {
        let job = self.runtime.spawn(job);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(value) = job.await else { return };
            let _ = this.update_in(cx, |this, window, cx| { done(this, value, window, cx); cx.notify(); });
        }).detach();
    }

    /// Roda `job` no runtime e entrega o resultado na thread da tela.
    fn assistant_call<T: Send + 'static>(&self, job: impl std::future::Future<Output = T> + Send + 'static, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static) {
        let job = self.runtime.spawn(job);
        cx.spawn(async move |this, cx| {
            let Ok(value) = job.await else { return };
            let _ = this.update(cx, |this, cx| { done(this, value, cx); cx.notify(); });
        }).detach();
    }

    /// Cartões abertos somados das máquinas: só a dona costuma ter algum.
    pub(super) fn assistant_open_cards(&self) -> usize { self.assistant.open_cards.values().sum() }

    /// Evento `assistant` da lista da máquina `server`; `None` é corpo inválido.
    pub(super) fn assistant_event(&mut self, server: &str, data: &Value, cx: &mut Context<Self>) -> Option<bool> {
        let event: Event = serde_json::from_value(data.clone()).ok()?;
        let before = self.assistant.open_cards.insert(server.to_owned(), event.open_cards);
        let changed = before != Some(event.open_cards);
        if event.messages_changed && self.assistant.open && self.assistant.owner.as_deref() == Some(server) {
            self.load_assistant_messages(cx);
            self.reload_assistant_owner(cx);
        }
        if changed { cx.notify(); }
        Some(changed)
    }

    pub(super) fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant.open { self.close_assistant(window, cx) } else { self.open_assistant(window, cx) }
    }

    pub(super) fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connection_dialog { return; }
        self.close_settings(window, cx);
        self.close_costs(window, cx);
        self.close_worktrees(window, cx);
        self.close_reviews(window, cx);
        self.close_mission(window, cx);
        self.close_popups();
        self.command_panel = false;
        (self.assistant.open, self.assistant.selected, self.assistant.notice) = (true, self.assistant_selected(), None);
        if self.assistant.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("assistant_placeholder")));
            self.assistant._input_events = Some(cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.send_assistant_message(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }));
            self.assistant.input = Some(input);
        }
        self.discover_assistant(cx);
        cx.notify();
    }

    pub(super) fn close_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.assistant.open) {
            self.root_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn assistant_selected(&self) -> Option<(String, String)> { self.selected.as_ref().map(|s| (self.open_server(), s.name.clone())) }

    /// Outra página ou outra conversa tomou o lugar: a página sai sem voltar quando a outra fechar.
    pub(super) fn assistant_yield(&mut self) {
        let other = self.settings.is_some() && !self.settings_live() || self.costs.view.is_some() || self.worktrees.view.is_some()
            || self.reviews.view.is_some() || self.mission.open;
        if self.assistant.open && (other || self.assistant_selected() != self.assistant.selected) { self.assistant.open = false; }
    }

    /// Pergunta a cada máquina própria; a dona é a ligada primeiro.
    fn discover_assistant(&mut self, cx: &mut Context<Self>) {
        self.assistant.seq += 1;
        let seq = self.assistant.seq;
        self.assistant.machines = self.worktree_sources().into_iter()
            .map(|(key, label, api)| Machine { key, label, api, status: None }).collect();
        for machine in &self.assistant.machines {
            let (key, api) = (machine.key.clone(), machine.api.clone());
            self.assistant_call(async move { api.server_read(&["assistant"], &[], 8).await }, cx, move |this, result, cx| {
                if this.assistant.seq != seq { return; }
                let status = match result {
                    Ok(value) => serde_json::from_value::<Status>(value).map(Some).map_err(|_| tr("invalid_response")),
                    Err(error) if error.status == Some(404) => Ok(None),
                    Err(error) => Err(Self::failure(&error)),
                };
                let Some(machine) = this.assistant.machines.iter_mut().find(|m| m.key == key) else { return };
                machine.status = Some(status);
                this.assistant_settle_owner(cx);
            });
        }
    }

    /// Com todas as respostas, escolhe a dona e lê a conversa dela.
    fn assistant_settle_owner(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.assistant;
        if a.machines.iter().any(|m| m.status.is_none()) { return; }
        let enabled: Vec<_> = a.machines.iter().map(|m| match &m.status {
            Some(Ok(Some(s))) if s.enabled => Some(s.settings.enabled_at.as_deref()),
            _ => None,
        }).collect();
        let owner = pick_owner(&enabled).map(|i| a.machines[i].key.clone());
        let changed = owner != a.owner;
        a.owner = owner;
        if changed { a.messages.reset(); a.rounds.clear(); }
        if a.owner.is_some() { self.load_assistant_messages(cx); }
    }

    fn assistant_owner(&self) -> Option<&Machine> {
        let key = self.assistant.owner.as_ref()?;
        self.assistant.machines.iter().find(|m| &m.key == key)
    }

    fn assistant_view(&self) -> View<'_> {
        let a = &self.assistant;
        if a.machines.is_empty() { return View::NoMachine; }
        if a.machines.iter().any(|m| m.status.is_none()) { return View::Loading; }
        if let Some(owner) = self.assistant_owner() && let Some(Ok(Some(status))) = &owner.status { return View::Ready(owner, status); }
        let failed: Vec<String> = a.machines.iter().filter(|m| matches!(m.status, Some(Err(_)))).map(|m| m.label.clone()).collect();
        if failed.is_empty() { View::Off } else { View::Unreachable(failed) }
    }

    fn reload_assistant_owner(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant_owner() else { return };
        let (key, api) = (owner.key.clone(), owner.api.clone());
        self.assistant_call(async move { api.server_read(&["assistant"], &[], 8).await }, cx, move |this, result, cx| {
            let Ok(Ok(status)) = result.map(serde_json::from_value::<Status>) else { return };
            let off = !status.enabled;
            if let Some(m) = this.assistant.machines.iter_mut().find(|m| m.key == key) { m.status = Some(Ok(Some(status))); }
            // Desligada por fora (outra tela, outra máquina): a escolha da dona recomeça.
            if off { this.assistant.owner = None; this.assistant_settle_owner(cx); }
        });
    }

    fn load_assistant_messages(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        let seq = self.assistant.messages.start();
        self.assistant_call(async move { api.server_read(&["assistant", "messages"], &[("limit", PAGE)], TIMEOUT).await }, cx,
            move |this, result, _| {
                let value = result.map_err(|e| Self::failure(&e)).and_then(|v| {
                    serde_json::from_value::<Vec<Message>>(v["messages"].clone()).map_err(|_| tr("invalid_response"))
                });
                if this.assistant.messages.finish(seq, value) { this.assistant.scroll.scroll_to_bottom(); }
            });
    }

    fn send_assistant_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.input.clone() else { return };
        let text = input.read(cx).value().trim().to_owned();
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        if text.is_empty() || self.assistant.busy.contains("send") { return; }
        self.assistant.busy.insert("send".into());
        self.assistant.notice = None;
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let body = json!({"text": text});
        self.assistant_call_in(async move { api.server_send(reqwest::Method::POST, &["assistant", "messages"], Some(body), TIMEOUT).await }, window, cx,
            move |this, result, window, cx| {
                this.assistant.busy.remove("send");
                match result {
                    Ok(value) => if let Ok(message) = serde_json::from_value::<Message>(value)
                        && let Some(Ok(list)) = this.assistant.messages.value.as_mut() && !list.iter().any(|m| m.id == message.id) {
                        list.push(message);
                        this.assistant.scroll.scroll_to_bottom();
                    },
                    Err(error) => {
                        // Pode ter chegado: a conversa relida diz; o texto só volta ao campo quando não saiu.
                        if error.uncertain { this.load_assistant_messages(cx); }
                        else if input.read(cx).value().is_empty() { input.update(cx, |input, cx| input.set_value(text, window, cx)); }
                        this.assistant.notice = Some(Self::assistant_failure(&error));
                        if error.code.as_deref() == Some("assistant_disabled") { this.discover_assistant(cx); }
                    }
                }
            });
    }

    fn assistant_failure(error: &Failure) -> String {
        match error.code.as_deref() {
            Some("assistant_disabled") => tr("assistant_err_disabled"),
            Some("assistant_card_stale") => tr("assistant_err_stale"),
            Some("assistant_unavailable") => tr("assistant_err_unavailable"),
            _ if error.uncertain => tr("assistant_err_uncertain"),
            _ => Self::failure(error),
        }
    }

    fn run_assistant(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        if !self.assistant.busy.insert("run".into()) { return; }
        self.assistant.notice = None;
        self.assistant_call(async move { api.server_send(reqwest::Method::POST, &["assistant", "run"], None, TIMEOUT).await }, cx,
            move |this, result, cx| {
                this.assistant.busy.remove("run");
                match result {
                    Ok(_) => this.reload_assistant_owner(cx),
                    Err(error) => {
                        this.assistant.notice = Some(Self::assistant_failure(&error));
                        if error.code.as_deref() == Some("assistant_disabled") { this.discover_assistant(cx); }
                    }
                }
            });
    }

    /// Ocultar ou Aprovar: a resposta é o cartão novo; 409 de cartão que não está aberto é "já feito", e a conversa relida
    /// mostra como ficou.
    fn assistant_card_action(&mut self, card: String, action: &'static str, cx: &mut Context<Self>) {
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        if !self.assistant.busy.insert(card.clone()) { return; }
        self.assistant.card_errors.remove(&card);
        let id = card.clone();
        self.assistant_call(async move { api.server_send(reqwest::Method::POST, &["assistant", "cards", &id, action], None, TIMEOUT).await }, cx,
            move |this, result, cx| {
                this.assistant.busy.remove(&card);
                match result {
                    Ok(value) => match serde_json::from_value::<Card>(value) {
                        Ok(updated) => this.assistant_replace_card(updated),
                        Err(_) => this.load_assistant_messages(cx),
                    },
                    Err(error) if error.code.as_deref() == Some("assistant_card_not_open") => this.load_assistant_messages(cx),
                    Err(error) => {
                        this.assistant.card_errors.insert(card, Self::assistant_failure(&error));
                        // O Aprovar sem resposta pode ter saído, e o recusado por configuração mudou o cartão: o servidor diz.
                        this.load_assistant_messages(cx);
                    }
                }
            });
    }

    fn assistant_replace_card(&mut self, updated: Card) {
        let Some(Ok(list)) = self.assistant.messages.value.as_mut() else { return };
        for card in list.iter_mut().filter_map(|m| m.card.as_mut()).filter(|c| c.id == updated.id) { *card = updated.clone(); }
    }

    /// Iniciar: o diálogo de nova sessão na máquina dona, com pasta, agente e o pedido do cartão.
    fn start_assistant_card(&mut self, card: &Card, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(server), CardBody::Task { title, context, cwd, provider, links }) = (self.assistant.owner.clone(), &card.body) else { return };
        let mut prompt = format!("{title}\n\n{context}");
        if !links.is_empty() { prompt = format!("{prompt}\n\n{}", links.join("\n")); }
        self.open_assistant_task(super::create::AssistantTask { server, card: card.id.clone(), prompt }, cwd.clone(),
            provider.as_deref().and_then(known_provider), window, cx);
    }

    /// A sessão do Iniciar nasceu: só agora o cartão vira `started` (cancelar o diálogo não marca nada).
    pub(super) fn assistant_task_started(&mut self, server: &str, card: String, cx: &mut Context<Self>) {
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == server).map(|m| m.api.clone()).or_else(|| self.machine_api(server)) else { return };
        let id = card.clone();
        self.assistant_call(async move { api.server_send(reqwest::Method::POST, &["assistant", "cards", &id, "start"], None, TIMEOUT).await }, cx,
            move |this, result, cx| match result {
                Ok(value) => match serde_json::from_value::<Card>(value) {
                    Ok(updated) => this.assistant_replace_card(updated),
                    Err(_) => this.load_assistant_messages(cx),
                },
                Err(error) if error.code.as_deref() == Some("assistant_card_not_open") => this.load_assistant_messages(cx),
                Err(error) => { this.assistant.card_errors.insert(card, Self::assistant_failure(&error)); }
            });
    }

    fn toggle_assistant_round(&mut self, round: String, cx: &mut Context<Self>) {
        if self.assistant.rounds.remove(&round).is_some() { return; }
        let Some(api) = self.assistant_owner().map(|m| m.api.clone()) else { return };
        let mut remote = Remote::default();
        let seq = remote.start();
        self.assistant.rounds.insert(round.clone(), remote);
        let id = round.clone();
        self.assistant_call(async move { api.server_read(&["assistant", "rounds", &id], &[], TIMEOUT).await }, cx, move |this, result, _| {
            let value = match result {
                Ok(value) => serde_json::from_value::<Round>(value).map(Some).map_err(|_| tr("invalid_response")),
                Err(error) if error.status == Some(404) => Ok(None),
                Err(error) => Err(Self::failure(&error)),
            };
            if let Some(remote) = this.assistant.rounds.get_mut(&round) { remote.finish(seq, value); }
        });
    }

    /// Grava a configuração numa máquina; `then` recebe o resultado.
    fn put_assistant_settings(&mut self, api: Api, settings: Settings, window: &mut Window, cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<(), Failure>, &mut Window, &mut Context<Self>) + 'static) {
        let body = serde_json::to_value(&settings).unwrap_or_default();
        self.assistant_call_in(async move { api.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(body), TIMEOUT).await.map(|_| ()) },
            window, cx, then);
    }

    /// "Ligar o Assistente": liga na máquina ativa (ou na primeira), com a configuração que ela já tem.
    fn enable_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_key();
        let a = &self.assistant;
        let Some(target) = a.machines.iter().find(|m| m.key == active).or_else(|| a.machines.first()) else { return };
        let mut settings = match &target.status { Some(Ok(Some(s))) => s.settings.clone(), _ => Settings::default() };
        settings.enabled = true;
        let api = target.api.clone();
        if !self.assistant.busy.insert("enable".into()) { return; }
        self.assistant.notice = None;
        self.put_assistant_settings(api, settings, window, cx, |this, result, _, cx| {
            this.assistant.busy.remove("enable");
            match result {
                Ok(()) => this.discover_assistant(cx),
                Err(error) => this.assistant.notice = Some(Self::assistant_failure(&error)),
            }
        });
    }

    fn delete_assistant_note(&mut self, note: String, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant_owner() else { return };
        let (key, api) = (owner.key.clone(), owner.api.clone());
        let busy = format!("note:{note}");
        if !self.assistant.busy.insert(busy.clone()) { return; }
        let id = note.clone();
        self.assistant_call(async move { api.server_send(reqwest::Method::DELETE, &["assistant", "notes", &id], None, TIMEOUT).await }, cx,
            move |this, result, _| {
                this.assistant.busy.remove(&busy);
                match result {
                    Ok(_) => if let Some(Machine { status: Some(Ok(Some(status))), .. }) = this.assistant.machines.iter_mut().find(|m| m.key == key) {
                        status.settings.notes.retain(|n| n.id != note);
                    },
                    Err(error) => if let Some(form) = this.assistant.form.as_mut() { form.error = Some(Self::assistant_failure(&error)); },
                }
            });
    }

    fn open_assistant_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, settings)) = self.assistant_owner().and_then(|m| match &m.status {
            Some(Ok(Some(s))) => Some((m.key.clone(), s.settings.clone())), _ => None,
        }) else { return };
        let times = cx.new(|cx| InputState::new(window, cx).placeholder("08:00, 14:00"));
        times.update(cx, |input, cx| input.set_value(settings.times.join(", "), window, cx));
        let budget = cx.new(|cx| InputState::new(window, cx).placeholder("0.50"));
        budget.update(cx, |input, cx| input.set_value(format!("{:.2}", settings.budget_usd), window, cx));
        self.assistant.form = Some(Form { enabled: settings.enabled, times, weekdays: settings.weekdays.clone(), model: settings.model.clone(),
            budget, machine: key, saving: false, error: None });
        let hangar = cx.entity();
        let body = cx.new(|cx| SettingsBody { _observe: cx.observe(&hangar, |_, _, cx| cx.notify()), hangar: hangar.downgrade() });
        let weak = hangar.downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let saving = weak.upgrade().is_some_and(|h| h.read(cx).assistant.form.as_ref().is_some_and(|f| f.saving));
            let (save, cancel, close) = (weak.clone(), weak.clone(), weak.clone());
            let footer = div().w_full().flex().justify_end().gap_2()
                .child(Button::new("assistant-settings-cancel").outline().label(tr("cancel")).disabled(saving)
                    .on_click(move |_, window, cx| { let _ = cancel.update(cx, |this, _| this.assistant.form = None); window.close_dialog(cx); }))
                .child(Button::new("assistant-settings-save").primary().label(tr("save")).loading(saving).disabled(saving)
                    .on_click(move |_, window, cx| { let _ = save.update(cx, |this, cx| this.save_assistant_settings(window, cx)); }));
            popup::dialog(dialog).w(px(520.)).title(tr("assistant_settings_title"))
                .keyboard(!saving).overlay_closable(!saving).close_button(!saving)
                .child(body.clone())
                .footer(footer)
                .on_close(move |_, _, cx| { let _ = close.update(cx, |this, _| this.assistant.form = None); })
        });
    }

    fn save_assistant_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.assistant_owner() else { return };
        let (owner_key, owner_api) = (owner.key.clone(), owner.api.clone());
        let Some(Ok(Some(current))) = owner.status.clone() else { return };
        let Some(form) = self.assistant.form.as_mut() else { return };
        let times = parse_times(&form.times.read(cx).value());
        let budget = parse_budget(&form.budget.read(cx).value());
        form.error = match (&times, budget) {
            (None, _) => Some(tr("assistant_err_times")),
            (_, None) => Some(tr("assistant_err_budget")),
            _ if form.weekdays.is_empty() => Some(tr("assistant_err_weekdays")),
            _ => None,
        };
        let (Some(times), Some(budget), None) = (times, budget, &form.error) else { cx.notify(); return };
        let mut weekdays = form.weekdays.clone();
        weekdays.sort();
        let settings = Settings { enabled: form.enabled, times, weekdays, model: form.model.clone(), budget_usd: budget, ..current.settings };
        form.saving = true;
        let target = form.machine.clone();
        let moving = target != owner_key && settings.enabled;
        let target_api = self.assistant.machines.iter().find(|m| m.key == target).map(|m| m.api.clone());
        let done = |this: &mut Self, result: Result<(), Failure>, window: &mut Window, cx: &mut Context<Self>| {
            this.discover_assistant(cx);
            let Some(form) = this.assistant.form.as_mut() else { return };
            form.saving = false;
            match result {
                Ok(()) => { this.assistant.form = None; window.close_dialog(cx); }
                Err(error) => form.error = Some(Self::assistant_failure(&error)),
            }
        };
        match (moving, target_api) {
            // Trocar de máquina: desliga a dona primeiro; senão ela, ligada antes, continuaria vencendo.
            (true, Some(api)) => {
                let off = Settings { enabled: false, ..settings.clone() };
                self.put_assistant_settings(owner_api, off, window, cx, move |this, result, window, cx| match result {
                    Ok(()) => this.put_assistant_settings(api, settings, window, cx, done),
                    Err(error) => done(this, Err(error), window, cx),
                });
            }
            _ => self.put_assistant_settings(owner_api, settings, window, cx, done),
        }
    }
}

/// O corpo do diálogo de configurações, desenhado pelo `Hangar`, dono do formulário.
struct SettingsBody { hangar: WeakEntity<Hangar>, _observe: Subscription }

impl Render for SettingsBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hangar.update(cx, |hangar, cx| hangar.render_assistant_settings(cx)).unwrap_or_else(|_| div())
    }
}

fn faint_line(text: String) -> Div { div().text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(text) }

fn field(label: String, control: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(label)).child(control)
}

impl Hangar {
    /// O botão da barra de cima: ✦ Assistente e os cartões abertos.
    pub(super) fn render_assistant_button(&self, online: bool, cx: &mut Context<Self>) -> AnyElement {
        let on = self.assistant.open;
        let count = self.assistant_open_cards();
        let label = if count > 0 { format!("{}, {}", tr("assistant_title"), tr("assistant_open_cards").replace("{n}", &count.to_string())) }
            else { tr("assistant_title") };
        Button::new("topbar-assistant")
            .custom(ButtonCustomVariant::new(cx)
                .color(if on { theme::accent_dim() } else { transparent_black() })
                .foreground(if on { theme::accent_text() } else { theme::muted() })
                .hover(theme::hover()).active(theme::hover()))
            .h(px(26.)).px(px(8.)).rounded(px(6.)).disabled(!online).selected(on)
            .when(on, |el| el.bg(theme::accent_dim()).border_1().border_color(theme::accent().opacity(0.35)))
            .accessibility_label(label.clone()).tooltip(label)
            .child(div().flex().items_center().gap(px(5.)).text_size(px(12.))
                .child(chrome::small_icon(IconName::Sparkles, 13., if on { theme::accent_text() } else { theme::muted() }))
                .child(tr("assistant_title"))
                .when(count > 0, |el| el.child(div().min_w(px(16.)).h(px(16.)).px(px(4.)).rounded_full().bg(theme::accent())
                    .text_color(theme::on_accent()).text_size(px(10.5)).flex().items_center().justify_center().child(count.to_string()))))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_assistant(window, cx)))
            .into_any_element()
    }

    pub(super) fn render_assistant(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let view = self.assistant_view();
        let mut actions: Vec<AnyElement> = Vec::new();
        if let View::Ready(machine, status) = &view {
            let mut meta = vec![machine.label.clone()];
            if !status.machine.is_empty() && status.machine != machine.label { meta[0] = status.machine.clone(); }
            // ponytail: o horário é lido no fuso deste PC; a rodada usa o da máquina dona.
            if let Some(next) = next_round(&status.settings.times, &status.settings.weekdays, Local::now().naive_local()) {
                let at = if next.date() == Local::now().date_naive() { next.format("%H:%M").to_string() } else { next.format("%d/%m %H:%M").to_string() };
                meta.push(tr("assistant_next_round").replace("{hora}", &at));
            }
            if status.running { meta.push(tr("assistant_running")); }
            let running = status.running || self.assistant.busy.contains("run");
            actions.push(div().min_w_0().truncate().text_size(px(12.5)).text_color(theme::muted()).child(meta.join(" · ")).into_any_element());
            actions.push(Button::new("assistant-run").outline().small().icon(IconName::RefreshCw).label(tr("assistant_run_now"))
                .loading(running).disabled(running)
                .on_click(cx.listener(|this, _, _, cx| this.run_assistant(cx))).into_any_element());
            actions.push(chrome::icon_button("assistant-settings", IconName::Settings, tr("assistant_settings_title"), cx)
                .on_click(cx.listener(|this, _, window, cx| this.open_assistant_settings(window, cx))).into_any_element());
        }
        let header = self.costs_header(tr("assistant_title"), |this, window, cx| this.close_assistant(window, cx), actions, cx);
        let retry = cx.listener(|this, _, _, cx| this.discover_assistant(cx));
        let body = match &view {
            View::Loading => loading_state().into_any_element(),
            View::NoMachine => error_state(tr("assistant_err_no_machine"), retry).into_any_element(),
            View::Unreachable(labels) => error_state(tr("assistant_err_unreachable").replace("{maquinas}", &labels.join(", ")), retry).into_any_element(),
            View::Off => self.render_assistant_off(cx),
            View::Ready(..) => self.render_assistant_feed(cx),
        };
        page_frame(div().size_full().flex().flex_col().child(header).child(div().flex_1().min_h_0().flex().flex_col().child(body)))
    }

    fn render_assistant_notice(&self) -> Option<Stateful<Div>> {
        self.assistant.notice.clone().map(|notice| div().id("assistant-notice").role(Role::Alert).text_size(px(12.5))
            .text_color(theme::danger_text()).whitespace_normal().child(notice))
    }

    fn render_assistant_off(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.assistant.busy.contains("enable");
        div().size_full().flex().flex_col().items_center().justify_center().gap(px(10.)).px(px(24.))
            .child(chrome::small_icon(IconName::Sparkles, 28., theme::accent()))
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("assistant_off_title")))
            .child(div().max_w(px(420.)).text_center().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("assistant_off_body")))
            .child(Button::new("assistant-enable").primary().label(tr("assistant_enable")).loading(busy).disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.enable_assistant(window, cx))))
            .children(self.render_assistant_notice())
            .into_any_element()
    }

    fn render_assistant_feed(&self, cx: &mut Context<Self>) -> AnyElement {
        let messages = &self.assistant.messages;
        let feed = match &messages.value {
            None => loading_state().into_any_element(),
            Some(Err(error)) => error_state(error.clone(), cx.listener(|this, _, _, cx| this.load_assistant_messages(cx))).into_any_element(),
            Some(Ok(list)) if list.is_empty() => empty_state(tr("assistant_empty")).into_any_element(),
            Some(Ok(list)) => div().w_full().flex().flex_col().gap(px(10.))
                .children(list.iter().map(|m| self.render_assistant_message(m, cx))).into_any_element(),
        };
        let scroll = div().id("assistant-feed").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.assistant.scroll)
            .child(div().w_full().flex().justify_center()
                .child(div().w_full().max_w(px(760.)).px(px(24.)).py(px(20.)).child(feed)));
        let composer = self.assistant.input.clone().map(|input| {
            let empty = input.read(cx).value().trim().is_empty();
            let sending = self.assistant.busy.contains("send");
            div().w_full().flex().justify_center().pb(px(16.)).px(px(24.)).flex_shrink_0()
                .child(div().w_full().max_w(px(760.)).flex().flex_col().gap(px(6.))
                    .children(self.render_assistant_notice())
                    .child(div().flex().items_center().gap(px(8.)).p(px(8.)).rounded(px(12.)).border_1().border_color(theme::control_border())
                        .bg(theme::inset())
                        .child(div().flex_1().min_w_0().child(Input::new(&input).appearance(false).aria_label(tr("assistant_placeholder"))))
                        .child(Button::new("assistant-send").primary().small().icon(IconName::ArrowUp).accessibility_label(tr("assistant_send"))
                            .tooltip(tr("assistant_send")).loading(sending).disabled(empty || sending)
                            .on_click(cx.listener(|this, _, window, cx| this.send_assistant_message(window, cx))))))
        });
        div().size_full().flex().flex_col().child(scroll).children(composer).into_any_element()
    }

    fn render_assistant_message(&self, m: &Message, cx: &mut Context<Self>) -> AnyElement {
        match m.kind {
            MessageKind::Quiet => {
                let text = if m.text.trim().is_empty() { tr("assistant_quiet") } else { m.text.trim().to_owned() };
                let line = format!("{} · {text}", when(&m.at));
                let Some(round) = m.round.clone() else { return div().flex().justify_center().child(faint_line(line)).into_any_element() };
                let expanded = self.assistant.rounds.get(&round);
                let toggle = round.clone();
                let button = Button::new(SharedString::from(format!("assistant-quiet-{}", m.id))).ghost().xsmall().selected(expanded.is_some())
                    .label(format!("{line} · {}", tr("assistant_quiet_calls")))
                    .on_click(cx.listener(move |this, _, _, cx| { this.toggle_assistant_round(toggle.clone(), cx); cx.notify(); }));
                let calls = expanded.map(|remote| {
                    let lines: Vec<String> = match &remote.value {
                        None => vec![tr("loading")],
                        Some(Err(error)) => vec![error.clone()],
                        Some(Ok(None)) => vec![tr("assistant_round_gone")],
                        Some(Ok(Some(round))) if round.calls.is_empty() => vec![tr("assistant_round_no_calls")],
                        Some(Ok(Some(round))) => round.calls.iter().map(call_text).collect(),
                    };
                    div().max_w_full().p(px(10.)).rounded(px(8.)).bg(theme::inset()).font_family(theme::MONO).text_size(px(11.5))
                        .text_color(theme::muted()).flex().flex_col().gap(px(2.))
                        .children(lines.into_iter().map(|line| div().whitespace_normal().child(line)))
                });
                div().flex().flex_col().items_center().gap(px(6.)).child(button).children(calls).into_any_element()
            }
            MessageKind::Owner => div().flex().justify_end()
                .child(div().max_w(relative(0.8)).px(px(14.)).py(px(10.)).rounded(px(14.)).bg(theme::accent_dim()).text_color(theme::text())
                    .text_sm().whitespace_normal().child(m.text.clone()))
                .into_any_element(),
            MessageKind::System => div().flex().justify_center().child(faint_line(m.text.clone())).into_any_element(),
            MessageKind::Assistant => {
                let bubble = (!m.text.trim().is_empty()).then(|| div().max_w(relative(0.85)).px(px(14.)).py(px(10.)).rounded(px(14.)).bg(theme::boxed())
                    .border_1().border_color(theme::border()).text_sm()
                    .child(TextView::markdown(SharedString::from(format!("assistant-msg-{}", m.id)), m.text.clone()).selectable(true).scrollable(false)));
                let card = m.card.as_ref().filter(|c| c.state != CardState::Hidden).map(|c| self.render_assistant_card(c, cx));
                div().flex().flex_col().items_start().gap(px(6.))
                    .child(div().text_size(px(11.5)).text_color(theme::faint()).child(when(&m.at)))
                    .children(bubble).children(card)
                    .into_any_element()
            }
        }
    }

    fn render_assistant_card(&self, card: &Card, cx: &mut Context<Self>) -> Div {
        let busy = self.assistant.busy.contains(&card.id);
        let open = card_open(card);
        let tag = |icon: IconName, text: String| div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(theme::muted())
            .child(chrome::small_icon(icon, 13., theme::muted())).child(div().min_w_0().truncate().child(text));
        let (head, primary) = match &card.body {
            CardBody::Task { title, context, cwd, provider, links } => {
                let place: Vec<String> = cwd.iter().cloned().chain(provider.as_deref().map(|p| super::create::provider_name(p).to_owned())).collect();
                (div().flex().flex_col().gap(px(6.))
                    .child(tag(IconName::Lightbulb, tr("assistant_card_task")))
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title.clone()))
                    .child(div().text_sm().text_color(theme::body_text()).whitespace_normal().child(context.clone()))
                    .when(!place.is_empty(), |el| el.child(faint_line(place.join(" · "))))
                    .children(links.iter().map(|link| faint_line(link.clone()))),
                 tr("assistant_start"))
            }
            CardBody::Action { integration, tool, preview, .. } => (div().flex().flex_col().gap(px(6.))
                    .child(tag(IconName::MessageSquare, format!("{} · {integration} · {tool}", tr("assistant_card_action"))))
                    .child(div().p(px(10.)).rounded(px(8.)).bg(theme::inset()).font_family(theme::MONO).text_size(px(12.))
                        .text_color(theme::text()).whitespace_normal().child(preview.clone())),
                tr("assistant_approve")),
        };
        let id = card.id.clone();
        let buttons = open.then(|| {
            let (hide, act, task) = (id.clone(), id.clone(), card.clone());
            div().flex().justify_end().gap_2()
                .child(Button::new(SharedString::from(format!("assistant-hide-{id}"))).outline().small().label(tr("assistant_hide")).disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.assistant_card_action(hide.clone(), "hide", cx))))
                .child(Button::new(SharedString::from(format!("assistant-go-{id}"))).primary().small().label(primary).loading(busy).disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| match task.body {
                        CardBody::Task { .. } => this.start_assistant_card(&task, window, cx),
                        CardBody::Action { .. } => this.assistant_card_action(act.clone(), "approve", cx),
                    })))
        });
        let state = state_text(card).map(|text| {
            let color = match card.state { CardState::Failed => theme::danger_text(), CardState::Uncertain => theme::warning(), _ => theme::muted() };
            div().text_size(px(12.5)).text_color(color).whitespace_normal().child(text)
        });
        let error = self.assistant.card_errors.get(&card.id).cloned()
            .map(|e| div().id(SharedString::from(format!("assistant-card-error-{id}"))).role(Role::Alert).text_size(px(12.5))
                .text_color(theme::danger_text()).whitespace_normal().child(e));
        div().w_full().max_w(px(560.)).p(px(14.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::boxed())
            .flex().flex_col().gap(px(10.))
            .child(head).children(state).children(error).children(buttons)
    }

    fn render_assistant_settings(&mut self, cx: &mut Context<Self>) -> Div {
        let notes = self.assistant_owner().and_then(|m| match &m.status { Some(Ok(Some(s))) => Some(s.settings.notes.clone()), _ => None }).unwrap_or_default();
        let machines: Vec<(String, String)> = self.assistant.machines.iter().filter(|m| matches!(m.status, Some(Ok(Some(_)))))
            .map(|m| (m.key.clone(), m.label.clone())).collect();
        let busy = self.assistant.busy.clone();
        let Some(form) = self.assistant.form.as_ref() else { return div() };
        let enabled = Switch::new("assistant-enabled").checked(form.enabled).disabled(form.saving).accessibility_label(tr("assistant_enabled"))
            .on_click(cx.listener(|this, on: &bool, _, cx| { if let Some(form) = this.assistant.form.as_mut() { form.enabled = *on; } cx.notify(); }));
        let days = div().flex().flex_wrap().gap(px(6.)).children([1u32, 2, 3, 4, 5, 6, 0].into_iter().map(|day| {
            let key = ["scheduled_weekday_sun", "scheduled_weekday_mon", "scheduled_weekday_tue", "scheduled_weekday_wed",
                "scheduled_weekday_thu", "scheduled_weekday_fri", "scheduled_weekday_sat"][day as usize];
            let on = form.weekdays.contains(&day);
            Button::new(SharedString::from(format!("assistant-day-{day}"))).small().map(|b| if on { b } else { b.outline() }).selected(on)
                .label(tr_shared(key, &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(form) = this.assistant.form.as_mut() {
                        if form.weekdays.contains(&day) { form.weekdays.retain(|d| *d != day) } else { form.weekdays.push(day) }
                    }
                    cx.notify();
                }))
        }));
        let models = div().flex().gap(px(6.)).children([("sonnet", "Sonnet"), ("opus", "Opus"), ("haiku", "Haiku")].into_iter().map(|(id, name)| {
            let on = form.model == id;
            Button::new(SharedString::from(format!("assistant-model-{id}"))).small().map(|b| if on { b } else { b.outline() }).selected(on).label(name)
                .on_click(cx.listener(move |this, _, _, cx| { if let Some(form) = this.assistant.form.as_mut() { form.model = id.into(); } cx.notify(); }))
        }));
        let machine_row = div().flex().flex_wrap().gap(px(6.)).children(machines.into_iter().map(|(key, label)| {
            let on = form.machine == key;
            Button::new(SharedString::from(format!("assistant-machine-{key}"))).small().map(|b| if on { b } else { b.outline() }).selected(on)
                .icon(IconName::Server).label(label)
                .on_click(cx.listener(move |this, _, _, cx| { if let Some(form) = this.assistant.form.as_mut() { form.machine = key.clone(); } cx.notify(); }))
        }));
        let note_list = if notes.is_empty() { faint_line(tr("assistant_notes_empty")) } else {
            div().flex().flex_col().gap(px(4.)).children(notes.into_iter().map(|note| {
                let deleting = busy.contains(&format!("note:{}", note.id));
                let id = note.id.clone();
                div().flex().items_center().gap(px(8.)).p(px(8.)).rounded(px(8.)).bg(theme::inset())
                    .child(div().flex_1().min_w_0().text_sm().whitespace_normal().child(note.text.clone()))
                    .child(chrome::icon_button(SharedString::from(format!("assistant-note-{}", note.id)), IconName::Trash,
                        tr("assistant_note_delete"), cx).loading(deleting).disabled(deleting)
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_assistant_note(id.clone(), cx))))
            }))
        };
        div().flex().flex_col().gap(px(16.))
            .child(div().flex().items_center().justify_between().gap(px(12.))
                .child(div().flex().flex_col().gap(px(2.)).child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("assistant_enabled")))
                    .child(faint_line(tr("assistant_enabled_hint"))))
                .child(enabled))
            .child(field(tr("assistant_times"), div().flex().flex_col().gap(px(4.)).child(Input::new(&form.times).small())
                .child(faint_line(tr("assistant_times_hint")))))
            .child(field(tr("assistant_weekdays"), days))
            .child(field(tr("assistant_model"), models))
            .child(field(tr("assistant_budget"), div().w(px(120.)).child(Input::new(&form.budget).small().prefix(div().text_color(theme::faint()).child("US$")))))
            .child(field(tr("assistant_machine"), div().flex().flex_col().gap(px(4.)).child(machine_row).child(faint_line(tr("assistant_machine_hint")))))
            .child(field(tr("assistant_notes"), div().flex().flex_col().gap(px(4.)).child(note_list).child(faint_line(tr("assistant_notes_hint")))))
            .when_some(form.error.clone(), |el, error| el.child(div().id("assistant-settings-error").role(Role::Alert).text_size(px(12.5))
                .text_color(theme::danger_text()).whitespace_normal().child(error)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Card, CardBody, CardState, NaiveDateTime, Value, card_open, known_provider, next_round, parse_budget, parse_times, pick_owner, state_text, tr};
    use chrono::NaiveDate;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime { NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, 0).unwrap() }

    #[test]
    fn times_are_normalized_sorted_and_checked() {
        assert_eq!(parse_times("14:00, 8:00 14:00;20:00"), Some(vec!["08:00".into(), "14:00".into(), "20:00".into()]));
        assert_eq!(parse_times("8h"), None);
        assert_eq!(parse_times("25:00"), None);
        assert_eq!(parse_times("  "), None);
    }

    #[test]
    fn budget_takes_comma_or_dot_and_refuses_zero() {
        assert_eq!(parse_budget("0,50"), Some(0.5));
        assert_eq!(parse_budget("US$ 1.25"), Some(1.25));
        assert_eq!(parse_budget("0"), None);
        assert_eq!(parse_budget("-1"), None);
        assert_eq!(parse_budget("abc"), None);
    }

    #[test]
    fn next_round_skips_past_times_and_off_days() {
        let times = vec!["08:00".to_owned(), "17:00".to_owned()];
        let weekdays = [1, 2, 3, 4, 5];
        // 2026-12-15 é terça.
        assert_eq!(next_round(&times, &weekdays, at(2026, 12, 15, 9, 0)), Some(at(2026, 12, 15, 17, 0)));
        // Sexta depois das 17h: segunda às 8h.
        assert_eq!(next_round(&times, &weekdays, at(2026, 12, 18, 18, 0)), Some(at(2026, 12, 21, 8, 0)));
        assert_eq!(next_round(&times, &[], at(2026, 12, 15, 9, 0)), None);
    }

    #[test]
    fn owner_is_the_machine_enabled_first() {
        assert_eq!(pick_owner(&[None, Some(Some("2026-12-02T10:00:00Z")), Some(Some("2026-12-01T10:00:00Z"))]), Some(2));
        assert_eq!(pick_owner(&[Some(None), Some(None)]), Some(0), "sem data, vale a ordem da lista");
        assert_eq!(pick_owner(&[Some(None), Some(Some("2026-12-01T10:00:00Z"))]), Some(1), "com data vence quem não tem");
        assert_eq!(pick_owner(&[None, None]), None);
    }

    #[test]
    fn only_open_cards_have_buttons_and_uncertain_says_so() {
        let card = |state| Card { id: "c".into(), state, error: Some("timeout".into()),
            body: CardBody::Action { integration: "slack".into(), tool: "send_message".into(), arguments: Value::Null, preview: String::new(),
                config_fingerprint: String::new() } };
        assert!(card_open(&card(CardState::Open)));
        assert!(!card_open(&card(CardState::Uncertain)));
        assert!(state_text(&card(CardState::Open)).is_none());
        assert_eq!(state_text(&card(CardState::Uncertain)), Some(tr("assistant_card_uncertain")));
        assert!(state_text(&card(CardState::Failed)).unwrap().ends_with("timeout"));
    }

    #[test]
    fn card_provider_maps_only_known_agents() {
        assert_eq!(known_provider("codex"), Some("codex"));
        assert_eq!(known_provider("gpt"), None);
    }
}
