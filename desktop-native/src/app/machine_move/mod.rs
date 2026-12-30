//! Continuar a sessão em outra máquina: a janela que escolhe a máquina e mostra a prévia, a fase da mudança nas linhas de
//! todas as listas e a seleção que acompanha a sessão até a outra máquina.
use super::*;
use super::sidebar::Target;
use hangar_api::session::{Handoff, HandoffState};

mod dialog;
mod plan;
mod scene;
pub(crate) use plan::{Step as MoveStep, StepKind as MoveStepKind, short_size as move_size};
pub(crate) use scene::{Anchor as MoveSpot, Place as MovePlace, Rider as MoveOrb, Stage as MoveStage, rider_card as move_rider_card, stage as move_stage, step_row as move_step_row};

/// O que o app guarda das mudanças: o tamanho do pacote das que pediu (para o "enviando 1,8 MB") e a sessão aberta que
/// segue para a outra máquina quando chegar lá.
#[derive(Default)]
pub(super) struct Moves { sizes: HashMap<String, u64>, follow: Option<Follow>, open: Option<Open> }

/// A janela aberta, com a máquina da sessão e, depois do pedido, a de destino: ela segue as linhas das duas.
struct Open { view: WeakEntity<dialog::MoveDialog>, from: String, to: Option<String> }

#[derive(Clone, Debug, PartialEq)]
struct Follow { from: Target, to: Target, id: Option<String> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone { Busy, Failed, Silent }

/// A fase na linha: o texto, o tom e, com a outra máquina muda, o id da mudança para o "Voltar aqui".
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RowPhase { pub(super) text: String, pub(super) tone: Tone, pub(super) back: Option<String> }

fn failed(h: &Handoff) -> bool {
    match h.move_phase.as_deref() {
        Some(phase) => matches!(phase, "failed" | "rolled_back"),
        None => h.state == HandoffState::Failed,
    }
}

/// A mudança ainda anda: nem falhou, nem terminou.
pub(super) fn moving(h: &Handoff) -> bool { h.machine.is_some() && !failed(h) && h.move_phase.as_deref() != Some("complete") }

/// Ainda dá para desistir: a sessão não parou.
pub(super) fn cancellable(h: &Handoff) -> bool { moving(h) && matches!(h.move_phase.as_deref(), None | Some("checking" | "waiting_idle")) }

fn phase_text(phase: &str, bytes: Option<u64>) -> String {
    match phase {
        "checking" => tr_shared("machine_move_phase_checking", &[]),
        "waiting_idle" => tr_shared("machine_move_phase_waiting", &[]),
        "parked" => tr("machine_move_phase_parked"),
        "packed" => tr_shared("machine_move_phase_packing", &[]),
        "sent" => match bytes {
            Some(bytes) => tr("machine_move_phase_sent_size").replace("{size}", &super::device::size_text(bytes)),
            None => tr_shared("machine_move_phase_sending", &[]),
        },
        "opening" => tr_shared("machine_move_phase_opening", &[]),
        "closing_source" => tr_shared("machine_move_phase_closing", &[]),
        "complete" => tr("machine_move_phase_complete"),
        _ => tr("machine_move_phase_other"),
    }
}

/// A frase do código, a mesma do Expo (`machine_move_code_*`); sem ela, a chave de mesmo nome do código.
fn code_phrase(code: &str) -> Option<String> {
    let key = format!("machine_move_code_{}", code.strip_prefix("machine_move_").unwrap_or(code));
    crate::i18n::tr_web(&key, &HashMap::new()).or_else(|| crate::i18n::tr_web(code, &HashMap::new()))
}

/// A frase de um código do servidor; código sem frase aparece cru, nunca some.
pub(super) fn code_text(code: &str) -> String {
    code_phrase(code).unwrap_or_else(|| tr("machine_move_failed_code").replace("{code}", code))
}

/// A fase da mudança de máquina na linha; `None` sem mudança (a troca de agente não tem `machine`). `machine` é o nome da
/// máquina de destino; `bytes`, o tamanho do pacote quando este app pediu a mudança.
pub(super) fn row_phase(h: &Handoff, machine: &str, bytes: Option<u64>) -> Option<RowPhase> {
    h.machine.as_ref()?;
    if failed(h) {
        let reason = h.code.as_deref().filter(|c| !c.is_empty()).map_or_else(|| tr_shared("machine_move_failed_unknown", &[]), code_text);
        let mut text = tr_shared("machine_move_failed", &[("reason", &reason)]);
        if !h.not_undone.is_empty() {
            text = format!("{text} · {}", tr_shared("machine_move_not_undone", &[("items", &h.not_undone.join(", "))]));
        }
        return Some(RowPhase { text, tone: Tone::Failed, back: None });
    }
    if h.uncertain {
        return Some(RowPhase { text: tr_shared("machine_move_uncertain", &[("machine", machine)]), tone: Tone::Silent, back: h.move_id.clone() });
    }
    let phase = h.move_phase.as_deref().unwrap_or("checking");
    let text = if phase == "restoring" { tr_shared("machine_move_restoring", &[]) }
        else { tr_shared("machine_move_line", &[("machine", machine), ("phase", &phase_text(phase, bytes))]) };
    Some(RowPhase { text, tone: Tone::Busy, back: None })
}

/// Recusa ou aviso da prévia: `{code, detail}`.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct Notice { pub(super) code: String, pub(super) detail: Option<String> }

impl Notice {
    /// A frase do código; sem ela, o detalhe que o servidor mandou; sem os dois, o código cru.
    pub(super) fn text(&self) -> String {
        code_phrase(&self.code)
            .or_else(|| self.detail.clone().filter(|d| !d.trim().is_empty()))
            .unwrap_or_else(|| code_text(&self.code))
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct Conversation {
    pub(super) mode: String,
    pub(super) reason: Option<String>,
    pub(super) bytes: Option<u64>,
    /// No resumo por tamanho: quanto tirar dos arquivos novos para ela ir inteira.
    pub(super) over: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct Left { pub(super) path: String, pub(super) bytes: Option<u64>, pub(super) keep: Option<bool> }

impl Left {
    /// Servidor de antes da marca: vale o nome.
    fn stays_listed(&self) -> bool { self.keep.unwrap_or_else(|| hangar_workspace::irreplaceable(&self.path)) }
}

/// O que o git ignora na pasta. `hint`: por que não vem marcado (`secret`, `rebuilt`).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct Ignored { pub(super) path: String, pub(super) bytes: u64, pub(super) keep: bool, pub(super) hint: Option<String> }

/// Um arquivo ou uma pasta nova, sem commit.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct Fresh { pub(super) path: String, pub(super) bytes: u64 }

/// `GET /api/sessions/{name}/move/preview?machine=`. Campo que falta vale o padrão e campo novo é ignorado: servidor de outra
/// versão não derruba a janela.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub(super) struct Preview {
    pub(super) ok: bool,
    pub(super) refusal: Option<Notice>,
    pub(super) branch: Option<String>,
    pub(super) local_commits: u64,
    pub(super) changed: u64,
    pub(super) staged: u64,
    pub(super) untracked: u64,
    pub(super) bytes: u64,
    pub(super) conversation: Option<Conversation>,
    pub(super) route: Option<String>,
    pub(super) clone: bool,
    pub(super) ignored_deleted: Vec<String>,
    pub(super) ignored_left: Vec<Left>,
    /// `None`: servidor de antes, que não leva arquivo fora do git nem o grupo.
    pub(super) ignored: Option<Vec<Ignored>>,
    /// O que é novo e vai com o git, se a pessoa não desmarcar.
    pub(super) fresh: Vec<Fresh>,
    /// Recusada só pelo tamanho: quanto tirar dos arquivos novos para caber lá.
    pub(super) over: Option<u64>,
    /// A pasta daqui sai quando a sessão vai.
    pub(super) deletes: bool,
    /// Quanto cabe lá dos arquivos fora do git; `None`: a outra máquina não os recebe.
    pub(super) files_room: Option<u64>,
    /// A pasta da sessão aqui.
    pub(super) folder: Option<String>,
    pub(super) warnings: Vec<Notice>,
}

/// Igual ao `LEFT_SHOWN` do core (`machineMove.ts`).
const LEFT_SHOWN: usize = 4;

impl Preview {
    pub(super) fn usable(&self) -> bool { (self.ok && self.refusal.is_none()) || self.over.is_some() }

    pub(super) fn summarized(&self) -> bool { self.conversation.as_ref().is_some_and(|c| c.mode == "summary") }

    /// O que muda na conta quando `left` bytes de arquivos novos ficam aqui.
    pub(super) fn without(&self, left: u64) -> Self {
        let mut out = self.clone();
        out.bytes = self.bytes.saturating_sub(left);
        out.over = self.over.map(|over| over.saturating_sub(left));
        out.files_room = self.files_room.map(|room| room.saturating_add(left.saturating_sub(self.over.unwrap_or(0))));
        if let Some(conversation) = out.conversation.as_mut().filter(|c| c.mode == "summary" && c.over.is_some_and(|over| over <= left)) {
            (conversation.mode, conversation.reason) = ("native".into(), None);
        }
        out
    }

    /// Por que a conversa vai em resumo: frase própria, ou o motivo como veio.
    pub(super) fn summary_reason(&self) -> Option<String> {
        let reason = self.conversation.as_ref()?.reason.as_deref()?;
        Some(crate::i18n::tr_web(&format!("machine_move_reason_{reason}"), &HashMap::new()).unwrap_or_else(|| reason.to_owned()))
    }

    /// O tamanho da conversa que vai inteira.
    pub(super) fn whole_bytes(&self) -> u64 { self.conversation.as_ref().filter(|_| !self.summarized()).and_then(|c| c.bytes).unwrap_or(0) }

    /// Por onde vai, na etiqueta do caminho.
    pub(super) fn route_name(&self) -> Option<String> {
        match self.route.as_deref()? {
            route @ ("lan" | "saved" | "connect") => Some(tr_shared(&format!("machine_move_route_{route}"), &[])),
            _ => None,
        }
    }

    /// Os ignorados que somem com a pasta (`.env`, banco local): a linha em vermelho.
    pub(super) fn deleted_line(&self) -> Option<String> {
        (!self.ignored_deleted.is_empty()).then(|| tr_shared("machine_move_deleted", &[("files", &self.ignored_deleted.join(", "))]))
    }

    /// Os ignorados que não vão, com o tamanho; além de `LEFT_SHOWN`, só a conta do resto, menos os que não se refazem lá (`keep`).
    pub(super) fn left_line(&self) -> Option<String> {
        if self.ignored_left.is_empty() { return None; }
        let shown = LEFT_SHOWN.max(self.ignored_left.iter().filter(|l| l.stays_listed()).count());
        let (shown, rest) = self.ignored_left.split_at(self.ignored_left.len().min(shown));
        let mut files = shown.iter().map(|l| match l.bytes {
            Some(bytes) => format!("{} ({})", l.path, super::device::size_text(bytes)),
            None => l.path.clone(),
        }).collect::<Vec<_>>().join(", ");
        if !rest.is_empty() {
            let size = super::device::size_text(rest.iter().filter_map(|l| l.bytes).sum());
            files = tr_shared("machine_move_left_more", &[("files", &files), ("n", &rest.len().to_string()), ("size", &size)]);
        }
        Some(tr_shared("machine_move_left", &[("files", &files)]))
    }
}

/// O estado de uma máquina na janela.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Offer { Loading, Offline, Outdated, Failed(String), Ready(Box<Preview>) }

impl Offer {
    /// O texto cinza à direita e se a máquina pode ser escolhida.
    pub(super) fn status(&self, sessions: usize) -> (String, bool) {
        match self {
            Offer::Loading => (tr_shared("machine_move_status_checking", &[]), false),
            Offer::Offline => (tr_shared("machine_move_status_offline", &[]), false),
            Offer::Outdated => (tr_shared("machine_move_status_old", &[]), false),
            Offer::Failed(text) => (text.clone(), false),
            Offer::Ready(p) if !p.usable() => (p.refusal.as_ref().map_or_else(|| tr_shared("machine_move_failed_unknown", &[]), Notice::text), false),
            Offer::Ready(p) => {
                let repo = tr_shared(if p.clone { "machine_move_status_clone" } else { "machine_move_status_has_repo" }, &[]);
                let open = match sessions { 1 => tr_shared("machine_move_sessions_one", &[]), n => tr_shared("machine_move_status_sessions", &[("n", &n.to_string())]) };
                (if sessions == 0 { repo } else { format!("{repo} · {open}") }, true)
            }
        }
    }
}

/// O que a leitura da prévia vira: rota que esta máquina não conhece pede atualizar esta máquina.
pub(super) fn offer_of(result: Result<Value, Failure>) -> Offer {
    match result {
        Ok(value) => serde_json::from_value::<Preview>(value).map_or_else(|_| Offer::Failed(tr("invalid_response")), |p| Offer::Ready(Box::new(p))),
        Err(error) if api::route_missing(&error) => Offer::Failed(tr("machine_move_here_outdated")),
        Err(error) => Offer::Failed(Hangar::fetch_failure(&error)),
    }
}

impl Hangar {
    /// Chave (`servers::norm`) da máquina pelo id que o servidor dela publica no evento `tags` (o mesmo dos peers).
    pub(super) fn machine_key_of_id(&self, id: &str) -> Option<String> {
        self.servers.iter().filter(|s| !s.disabled).map(|s| servers::norm(&s.address))
            .find(|key| self.tags.get(key).and_then(|t| t.machine_id.as_deref()) == Some(id))
    }

    /// O nome da máquina de id `id` como a lista o mostra; máquina que este app não conhece fica com o id.
    fn machine_name_of_id(&self, id: &str) -> String {
        self.machine_key_of_id(id).map_or_else(|| id.to_owned(), |key| self.machine_tag_of(&key).name)
    }

    /// A fase da mudança da linha, com o nome da máquina de destino.
    pub(super) fn move_phase(&self, session: &SessionInfo) -> Option<RowPhase> {
        let h = session.handoff.as_ref()?;
        let name = self.machine_name_of_id(h.machine.as_deref()?);
        let bytes = h.package_bytes.or_else(|| h.move_id.as_ref().and_then(|m| self.machine_moves.sizes.get(m).copied()));
        row_phase(h, &name, bytes)
    }

    /// O item do menu da sessão: abrir a janela; com a mudança esperando o turno, desistir dela; depois disso, só o aviso.
    /// Sem outra máquina ligada, ou em sessão que não é do dono (`orq`, só leitura, de fora), não há item.
    pub(super) fn machine_move_item(&self, hangar: &WeakEntity<Hangar>, target: &Target, session: &SessionInfo) -> Option<PopupMenuItem> {
        if session.orq() || session.read_only() || session.outside.is_some() || !self.server_choices().iter().any(|c| c.key != target.server) {
            return None;
        }
        let (hangar, target) = (hangar.clone(), target.clone());
        Some(match session.handoff.as_ref().filter(|h| moving(h)) {
            None => PopupMenuItem::new(tr_shared("machine_move_menu", &[]))
                .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| this.open_machine_move(target.clone(), window, cx)); }),
            Some(h) if cancellable(h) => PopupMenuItem::new(tr_shared("machine_move_cancel", &[]))
                .on_click(move |_, window, cx| { let _ = hangar.update(cx, |this, cx| this.cancel_machine_move(target.clone(), window, cx)); }),
            Some(_) => PopupMenuItem::new(tr("machine_move_menu_busy")).disabled(true),
        })
    }

    /// A fase como elemento da linha (`size`: o corpo do texto da lista), com o "Voltar aqui" quando a outra máquina não responde.
    pub(super) fn move_phase_line(&self, target: &Target, phase: RowPhase, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let color = match phase.tone { Tone::Busy => theme::accent_text(), Tone::Failed => theme::danger(), Tone::Silent => theme::warning() };
        let line = div().id(SharedString::from(format!("machine-move-{}", target.id()))).min_w_0().flex().items_center().gap(px(4.))
            .text_size(px(size)).text_color(color).role(Role::Status)
            .child(div().min_w_0().truncate().child(phase.text))
            .when_some(phase.back, |el, id| {
                let server = target.server.clone();
                el.child(div().flex_shrink_0().child("·"))
                    .child(div().id(SharedString::from(format!("machine-move-back-{}", target.id()))).flex_shrink_0().underline().cursor_pointer()
                    .role(Role::Button).child(tr_shared("machine_move_back", &[]))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.machine_move_back(server.clone(), id.clone(), false, window, cx);
                    })))
            });
        popup::anchor(line, crate::tour::anchors::MACHINE_MOVE).into_any_element()
    }

    /// Abre a janela para a sessão `target`: as outras máquinas ligadas, cada uma com a prévia lida pela máquina da sessão.
    pub(super) fn open_machine_move(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&target.server) else {
            window.push_notification(Notification::error(self.machine_error(&target.server)), cx);
            return;
        };
        let machines = self.server_choices().into_iter().filter(|c| c.key != target.server).map(|c| {
            let id = self.tags.get(&c.key).and_then(|t| t.machine_id.clone());
            let offer = if c.offline { Offer::Offline } else if id.is_none() { Offer::Outdated } else { Offer::Loading };
            dialog::Choice { name: self.machine_tag_of(&c.key).name, icon: self.machine_icon_at(&c.key), sessions: self.sessions_of(&c.key).len(), key: c.key, id, offer }
        }).collect();
        let rows = self.sessions_of(&target.server);
        let Some(own) = rows.iter().find(|row| row.name == target.name) else { return };
        let members = std::iter::once(own).chain(plan::companions(&target.name, rows)).enumerate().map(|(slot, row)| dialog::Member::new(row, slot)).collect();
        self.show_machine_move(Some(api), target, machines, members, window, cx);
    }

    fn show_machine_move(&mut self, api: Option<Api>, target: Target, machines: Vec<dialog::Choice>, members: Vec<dialog::Member>, window: &mut Window, cx: &mut Context<Self>) {
        let here = scene::Place { icon: self.machine_icon_at(&target.server), name: self.machine_tag_of(&target.server).name, lines: vec![tr_shared("machine_move_here", &[])], usable: true };
        let (hangar, runtime, from) = (cx.entity().downgrade(), self.runtime.clone(), target.server.clone());
        let view = cx.new(|cx| dialog::MoveDialog::new(hangar, api, runtime, target, here, machines, members, window, cx));
        self.machine_moves.open = Some(Open { view: view.downgrade(), from, to: None });
        dialog::show(view, window, cx);
    }

    /// Desiste da mudança que ainda espera o turno.
    pub(super) fn cancel_machine_move(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&target.server) else {
            window.push_notification(Notification::error(self.machine_error(&target.server)), cx);
            return;
        };
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move { let _ = done.send(api.act(&target.name, &["move"], None, true, 20).await); });
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = result.await.unwrap_or_else(|_| Err(Failure::local("network_error"))) {
                let _ = cx.update(|window, cx| window.push_notification(Notification::error(Self::fetch_failure(&error)), cx));
            }
        }).detach();
    }

    /// "Voltar aqui": pede à outra máquina que desfaça; sem a confirmação dela, só com a escolha explícita de ficar com duas
    /// cópias (`force`).
    fn machine_move_back(&mut self, server: String, id: String, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&server) else {
            window.push_notification(Notification::error(self.machine_error(&server)), cx);
            return;
        };
        let (done, result) = tokio::sync::oneshot::channel();
        let path_id = id.clone();
        self.runtime.spawn(async move {
            let _ = done.send(api.machine_move_back(&path_id, force, 30).await);
        });
        cx.spawn_in(window, async move |this, cx| {
            let Err((error, refusal)) = result.await.unwrap_or_else(|_| Err((Failure::local("network_error"), None))) else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let text = Self::fetch_failure(&error);
                if force || !back_can_force(refusal.as_ref()) { window.push_notification(Notification::error(text), cx); return; }
                let weak = cx.entity().downgrade();
                let machine = this.machine_move_target_name(&server, &id);
                chrome::confirm_alert(window, cx, tr_shared("machine_move_back_force_title", &[("machine", &machine)]),
                    tr("machine_move_back_force").replace("{error}", &text).replace("{machine}", &machine),
                    tr_shared("machine_move_back_force", &[]), ButtonVariant::Danger, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| this.machine_move_back(server.clone(), id.clone(), true, window, cx));
                        true
                    });
            });
        }).detach();
    }

    /// O nome da máquina de destino da mudança `id` da máquina `server`, lido da linha.
    fn machine_move_target_name(&self, server: &str, id: &str) -> String {
        self.sessions_of(server).iter().filter_map(|s| s.handoff.as_ref()).find(|h| h.move_id.as_deref() == Some(id))
            .and_then(|h| h.machine.as_deref()).map(|m| self.machine_name_of_id(m)).unwrap_or_default()
    }

    /// O pedido saiu (202): guarda o tamanho para a fase "enviando" e passa a seguir a sessão.
    pub(super) fn machine_move_started(&mut self, from: Target, to_key: String, id: Option<String>, bytes: u64) {
        if let Some(id) = &id { self.machine_moves.sizes.insert(id.clone(), bytes); }
        let to = Target::new(&to_key, &from.name);
        if let Some(open) = self.machine_moves.open.as_mut().filter(|open| open.from == from.server) { open.to = Some(to_key); }
        self.machine_moves.follow = Some(Follow { from, to, id });
    }

    /// Leva as linhas das duas máquinas à janela aberta: ela é desenhada com o app em atualização e não pode lê-las sozinha.
    fn machine_move_tell(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.machine_moves.open else { return };
        let Some(view) = open.view.upgrade() else { self.machine_moves.open = None; return };
        let here = self.sessions_of(&open.from).to_vec();
        let there = open.to.as_ref().map(|to| self.sessions_of(to).to_vec()).unwrap_or_default();
        view.update(cx, |view, cx| view.hear(&here, &there, cx));
    }

    /// A cada lista: a sessão aberta que está mudando de máquina passa a ser seguida, e quando ela sai daqui e aparece lá, a
    /// seleção vai para `máquina::nome`. Falhou ou a pessoa abriu outra, para de seguir.
    pub(super) fn machine_move_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.machine_move_tell(cx);
        let selected = self.selected_target();
        if let Some(target) = &selected
            && let Some(h) = self.target_session(target).and_then(|s| s.handoff.as_ref()).filter(|h| moving(h))
            && let Some(key) = h.machine.as_deref().and_then(|id| self.machine_key_of_id(id)) {
            let (to, id) = (Target::new(&key, &target.name), h.move_id.clone());
            self.machine_moves.follow = Some(Follow { from: target.clone(), to, id });
        }
        let Some(follow) = self.machine_moves.follow.clone() else { return };
        if selected.as_ref().is_some_and(|s| *s != follow.from) { self.machine_moves.follow = None; return; }
        let session = self.target_session(&follow.from);
        match session.and_then(|s| s.handoff.as_ref()) {
            // A linha ainda mostra a falha da tentativa anterior.
            Some(h) if failed(h) && follow.id.is_some() && h.move_id != follow.id => return,
            Some(h) if h.machine.is_some() && failed(h) => {
                let text = session.and_then(|s| self.move_phase(s)).map(|phase| format!("{}: {}", follow.from.name, phase.text));
                self.machine_moves.follow = None;
                if let Some(text) = text { window.push_notification(Notification::error(text), cx); }
                return;
            }
            Some(h) if moving(h) => return,
            _ => {}
        }
        if self.target_session(&follow.to).is_none() { return; }
        self.machine_moves.follow = None;
        self.open_target(&follow.to, window, cx);
    }

    /// `HANGAR_NATIVE_PREVIEW=machine-move` (build de debug): a janela com máquinas de amostra em cada estado e a lista com
    /// uma linha em cada fase, sem servidor.
    #[cfg(debug_assertions)]
    pub(super) fn machine_move_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sample: Preview = serde_json::from_value(json!({"ok": true, "branch": "feat/tela-nova", "local_commits": 3, "changed": 5, "staged": 2,
            "untracked": 2, "bytes": 1_887_437, "conversation": {"mode": "native", "bytes": 300_941_312u64}, "route": "lan", "clone": false, "deletes": true,
            "files_room": 4_294_967_296u64, "folder": "/r/a", "ignored": [{"path": "planos/", "bytes": 86_016}, {"path": "dados-locais.sqlite", "bytes": 12_582_912, "keep": true},
                {"path": ".env", "bytes": 512, "keep": true, "hint": "secret"}, {"path": "node_modules/", "bytes": 440_401_920u64, "hint": "rebuilt"}],
            "fresh": [{"path": "videos/", "bytes": 95_420_416u64}], "ignored_deleted": [".env"], "warnings": []})).expect("amostra");
        let cloning = Preview { clone: true, ..sample.clone() };
        let machine = |name: &str, icon: IconName, sessions: usize, offer: Offer| dialog::Choice { key: name.into(), id: Some(name.into()), name: name.into(), icon, sessions, offer };
        let machines = vec![
            machine("notebook", IconName::Laptop, 7, Offer::Ready(Box::new(sample.clone()))),
            machine("desktop-sala", IconName::Monitor, 2, Offer::Ready(Box::new(cloning))),
            machine("servidor", IconName::Laptop, 0, Offer::Offline),
            machine("vm-teste", IconName::Laptop, 0, Offer::Outdated),
        ];
        let session = |name: &str, phase: &str, extra: Value| -> SessionInfo {
            let mut handoff = json!({"state": "running", "provider": "claude", "account": "", "machine": "notebook", "move_id": format!("m-{name}"),
                "move_phase": phase});
            if let (Some(base), Some(more)) = (handoff.as_object_mut(), extra.as_object()) { base.extend(more.clone()); }
            serde_json::from_value(json!({"name": name, "state": "working", "provider": "claude", "cwd": "/tmp/projeto", "branch": "feat/tela-nova",
                "handoff": handoff})).expect("amostra")
        };
        self.machine_moves.sizes.insert("m-enviando".into(), 1_887_437);
        let sessions = vec![
            session("esperando", "waiting_idle", json!({})),
            session("enviando", "sent", json!({})),
            session("abrindo", "opening", json!({})),
            session("falhou", "rolled_back", json!({"state": "failed", "code": "machine_move_git_branch_diverged"})),
            session("sem-resposta", "opening", json!({"uncertain": true})),
        ];
        self.replace_sessions(sessions, Vec::new(), window, cx);
        self.list_online = true;
        let target = Target::new(&self.active_key(), "enviando");
        let member = |name: &str, provider: &str, slot: usize, offer: Preview| {
            let mut member = dialog::Member::new(&serde_json::from_value(json!({"name": name, "state": "idle", "provider": provider})).expect("amostra"), slot);
            member.offers = (0..2).map(|machine| (machine, Offer::Ready(Box::new(offer.clone())))).collect();
            member
        };
        let short = Preview { conversation: Some(Conversation { mode: "summary".into(), reason: Some("too_big".into()), ..Default::default() }), folder: Some("/r/c".into()), ignored: Some(Vec::new()), ..sample.clone() };
        let members = vec![member("enviando", "claude", 0, sample.clone()), member("revisao", "codex", 1, sample), member("testes", "claude", 2, short)];
        self.show_machine_move(None, target, machines, members, window, cx);
        cx.notify();
    }
}

/// Voltar sem a confirmação de lá só quando a máquina da sessão admite: `params.force` na recusa, com a outra muda ou
/// sem saber se abriu.
fn back_can_force(refusal: Option<&Value>) -> bool {
    refusal.is_some_and(|body| body["detail"]["params"]["force"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn back_offers_the_forced_return_only_when_the_server_marks_it() {
        let refusal = |code: &str, params: Value| json!({"detail": {"code": code, "msg": "x", "params": params}});
        for forced in [refusal("machine_move_peer_unreachable", json!({"force": true})), refusal("machine_move_back_refused", json!({"force": true}))] {
            assert!(back_can_force(Some(&forced)), "{forced}");
        }
        for refused in [refusal("machine_move_back_refused", json!({})), refusal("machine_move_already_opened", json!({})), json!({"detail": "x"})] {
            assert!(!back_can_force(Some(&refused)), "{refused}");
        }
        assert!(!back_can_force(None), "sem corpo (rede, 503)");
    }

    fn row(handoff: Value) -> SessionInfo {
        serde_json::from_value(json!({"name": "s", "state": "working", "provider": "claude", "handoff": handoff})).unwrap()
    }

    fn phase_of(handoff: Value, bytes: Option<u64>) -> Option<RowPhase> {
        crate::i18n::english_in_this_thread(false);
        row_phase(row(handoff).handoff.as_ref().unwrap(), "notebook", bytes)
    }

    #[test]
    fn machine_move_row_shows_the_phase_with_the_destination() {
        let sending = phase_of(json!({"state": "running", "provider": "claude", "account": "", "machine": "b", "move_id": "m1", "move_phase": "sent"}),
            Some(1_887_437)).unwrap();
        assert_eq!(sending.text, "⇢ notebook · enviando 1,8 MB");
        assert_eq!(sending.tone, Tone::Busy);
        let waiting = phase_of(json!({"state": "waiting", "provider": "claude", "account": "", "machine": "b", "move_phase": "waiting_idle"}), None).unwrap();
        assert_eq!(waiting.text, "⇢ notebook · esperando o turno terminar");
        // Fase que este app não conhece (servidor mais novo) ainda mostra que a sessão está mudando.
        let newer = phase_of(json!({"state": "running", "provider": "claude", "account": "", "machine": "b", "move_phase": "teleporting"}), None).unwrap();
        assert_eq!(newer.text, "⇢ notebook · mudando");
    }

    #[test]
    fn machine_move_row_ignores_the_agent_switch() {
        assert_eq!(phase_of(json!({"state": "running", "provider": "codex", "account": "c"}), None), None, "troca de agente não tem máquina");
    }

    #[test]
    fn machine_move_row_failure_says_why_and_what_did_not_come_back() {
        let failed = phase_of(json!({"state": "failed", "provider": "claude", "account": "", "machine": "b", "move_phase": "rolled_back",
            "code": "erro_sem_codigo_conhecido_x", "not_undone": ["worktree", "fila"]}), None).unwrap();
        assert_eq!(failed.tone, Tone::Failed);
        assert_eq!(failed.text, "✕ não foi: falha (erro_sem_codigo_conhecido_x) · continua aqui · não voltou: worktree, fila");
        assert_eq!(failed.back, None);
    }

    #[test]
    fn machine_move_known_code_has_its_phrase_and_unknown_stays_raw() {
        let failed = |code: &str| phase_of(json!({"state": "failed", "provider": "claude", "account": "", "machine": "b", "move_phase": "rolled_back",
            "code": code}), None).unwrap().text;
        assert_eq!(failed("machine_move_git_branch_diverged"), "✕ não foi: a branch divergiu lá · continua aqui");
        assert_eq!(failed("group_move_pending"), "✕ não foi: a mudança anterior desta sessão ainda não chegou ao grupo · continua aqui");
        assert_eq!(failed("machine_move_codigo_novo"), "✕ não foi: falha (machine_move_codigo_novo) · continua aqui");
        let refused = Notice { code: "machine_move_name_taken".into(), detail: Some("já existe uma sessão s nesta máquina".into()) };
        assert_eq!(refused.text(), "já existe uma sessão com esse nome lá", "a frase vem antes do detalhe do servidor");
    }

    #[test]
    fn machine_move_row_silent_destination_offers_back() {
        let silent = phase_of(json!({"state": "running", "provider": "claude", "account": "", "machine": "b", "move_id": "m9", "move_phase": "opening",
            "uncertain": true}), None).unwrap();
        assert_eq!(silent.tone, Tone::Silent);
        assert_eq!(silent.text, "? notebook não responde");
        assert_eq!(silent.back.as_deref(), Some("m9"));
    }

    #[test]
    fn machine_move_cancel_only_before_the_session_stops() {
        let h = |phase: &str| row(json!({"state": "running", "provider": "claude", "account": "", "machine": "b", "move_phase": phase})).handoff.unwrap();
        assert!(cancellable(&h("waiting_idle")) && cancellable(&h("checking")));
        assert!(!cancellable(&h("parked")) && !cancellable(&h("opening")));
        assert!(moving(&h("opening")) && !moving(&h("complete")) && !moving(&h("rolled_back")));
    }

    #[test]
    fn machine_move_preview_is_tolerant_and_says_where_it_goes() {
        crate::i18n::english_in_this_thread(false);
        let offer = offer_of(Ok(json!({"machine": "b", "ok": true, "branch": "main", "clone": true, "future_field": [1, 2]})));
        let Offer::Ready(preview) = &offer else { panic!("{offer:?}") };
        assert_eq!(preview.local_commits, 0, "campo ausente vale zero");
        assert_eq!(offer.status(2), ("vai clonar o repositório · 2 sessões abertas".to_owned(), true));
        let has = offer_of(Ok(json!({"ok": true, "clone": false})));
        assert_eq!(has.status(7), ("tem o repositório · 7 sessões abertas".to_owned(), true));
        let refused = offer_of(Ok(json!({"ok": false, "refusal": {"code": "codigo_sem_frase_y", "detail": "a branch divergiu lá"}})));
        assert_eq!(refused.status(1), ("a branch divergiu lá".to_owned(), false));
        assert!(!Offer::Offline.status(0).1 && !Offer::Outdated.status(0).1 && !Offer::Loading.status(0).1);
        assert_eq!(offer_of(Ok(json!({"ok": "sim"}))), Offer::Failed(tr("invalid_response")), "tipo errado é erro, não prévia vazia");
        let missing = Failure { status: Some(404), detail: "Not Found".into(), retry_after: None, uncertain: false, code: None };
        assert_eq!(offer_of(Err(missing)).status(0).0, "atualize esta máquina para usar");
    }

    #[test]
    fn machine_move_preview_lines_say_what_stays_and_how_the_conversation_goes() {
        crate::i18n::english_in_this_thread(false);
        let p: Preview = serde_json::from_value(json!({"ok": true, "conversation": {"mode": "native", "bytes": 300_941_312u64}, "route": "lan",
            "ignored_deleted": [".env", "dados.sqlite"], "ignored_left": [{"path": "node_modules", "bytes": 440_401_920u64}]})).unwrap();
        assert_eq!((p.ignored.clone(), p.files_room), (None, None), "servidor de antes não oferece os arquivos nem o grupo");
        assert_eq!((p.whole_bytes(), p.summary_reason()), (300_941_312, None));
        assert!(p.route_name().is_some());
        assert_eq!(p.deleted_line().as_deref(), Some("Somem desta máquina junto com a pasta: .env, dados.sqlite"));
        assert_eq!(p.left_line().as_deref(), Some("Não vão: node_modules (420,0 MB)"));
        let many = Preview { ignored_left: (0..300).map(|i| Left { path: format!("f{i}"), bytes: Some(1024), keep: None }).collect(), ..Preview::default() };
        assert_eq!(many.left_line().as_deref(), Some("Não vão: f0 (1,0 KB), f1 (1,0 KB), f2 (1,0 KB), f3 (1,0 KB) e mais 296 (296,0 KB)"));
        let secrets = Preview { ignored_left: (0..9).map(|i| Left { path: format!("f{i}"), bytes: Some(1024), keep: Some(i < 6) }).collect(), ..Preview::default() };
        let line = secrets.left_line().unwrap();
        assert!(line.contains("f5") && !line.contains("f6"), "o que não se refaz lá aparece sempre: {line}");
        let old = Preview { ignored_left: (0..5).map(|i| Left { path: format!(".env.{i}"), bytes: Some(1024), keep: None }).collect(), ..Preview::default() };
        assert!(old.left_line().unwrap().contains(".env.4"), "servidor sem a marca: vale o nome");
        let summary = |r: &str| Preview { conversation: Some(Conversation { mode: "summary".into(), reason: Some(r.into()), bytes: Some(9), over: None }), ..Preview::default() };
        assert_eq!(summary("no_space").whole_bytes(), 0, "o resumo não pesa como a conversa");
        let heavy: Preview = serde_json::from_value(json!({"ok": false, "refusal": {"code": "machine_move_package_too_big"}, "over": 50, "bytes": 150, "files_room": 0,
            "conversation": {"mode": "summary", "reason": "too_big", "bytes": 20, "over": 70}})).unwrap();
        assert!(heavy.usable(), "desmarcar resolve");
        let (some, enough) = (heavy.without(40), heavy.without(80));
        assert_eq!((some.over, some.bytes, some.files_room, some.summarized()), (Some(10), 110, Some(0), true));
        assert_eq!((enough.over, enough.bytes, enough.files_room, enough.whole_bytes()), (Some(0), 70, Some(30), 20));
        assert_eq!(summary("other_path").summary_reason().as_deref(), Some("a pasta lá tem outro caminho"));
        assert_eq!(summary("motivo_novo").summary_reason().as_deref(), Some("motivo_novo"), "motivo novo aparece como veio");
    }
}
