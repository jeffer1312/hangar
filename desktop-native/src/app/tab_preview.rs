//! Prévia da sessão sobre a aba: com o mouse parado na aba, o chat dela abre por cima, desenhado pelo mesmo código do chat
//! principal (conversa, faixa de baixo e compositor), para ler, rolar e responder sem trocar de sessão. A conversa vem do
//! `/history` na prévia de aba; em Tickets, usa o stream apenas da conversa selecionada.
//!
//! O código do chat lê os campos da sessão aberta direto do `Hangar`. A prévia guarda os dela num pacote
//! (`ConversationSlot`) e o troca com os do `Hangar` só durante o desenho dela e durante um clique ou tecla dentro dela;
//! a troca de volta sai no fim do evento (`defer`), no começo do próximo desenho e no começo de cada resposta.
use super::*;
use super::controls::Ctl;
use super::sidebar::Target;

const SHOW_DELAY: Duration = Duration::from_millis(800);
const HIDE_DELAY: Duration = Duration::from_millis(500);
const POLL_EVERY: Duration = Duration::from_secs(2);
const EVENTS: usize = 80;
/// Menor que o `overdraw` da lista: acima dele, linha ainda sem altura contaria como topo.
const OLDER_NEAR: f32 = 240.;
const WIDTH: f32 = 1200.;
const HEIGHT: f32 = 640.;
/// A lista de campos é uma só: o pacote e a troca saem dela, e campo novo entra nos dois.
macro_rules! conversation_slot {
    ($($field:ident: $ty:ty),+ $(,)?) => {
        pub(super) struct ConversationSlot { $($field: $ty),+ }
        impl Hangar {
            pub(super) fn swap_conversation(&mut self, slot: &mut ConversationSlot) { $(std::mem::swap(&mut self.$field, &mut slot.$field);)+ }
        }
    };
}

conversation_slot! {
    selected: Option<SessionInfo>,
    open_api: Option<Api>,
    chat: Chat,
    chat_online: bool,
    loading: bool,
    history_started: bool,
    history_installed: bool,
    replace_on_history: bool,
    replace_retry: u8,
    pending_chat: Vec<(ChatUpdate, Instant)>,
    history_limit: usize,
    has_older: bool,
    error: Option<String>,
    list_state: ListState,
    rail_hover: Option<usize>,
    rail_rows: Vec<(usize, usize)>,
    follow: follow::Follow,
    row_ids: Vec<String>,
    row_signatures: Vec<String>,
    conversation: conversation::incremental::Incremental,
    row_assets: Vec<row_patch::RowAssets>,
    expanded: HashSet<String>,
    capsule_filters: HashMap<String, capsule_look::CapsuleFilter>,
    capsule_scrolls: HashMap<String, capsule_look::CapsuleScroll>,
    group_anchors: HashMap<String, String>,
    orq_days: HashSet<String>,
    table_column: HashMap<String, usize>,
    tables: HashMap<String, (String, std::rc::Rc<[crate::tables::Table]>)>,
    last_message: Option<usize>,
    rich: HashMap<String, RichText>,
    prepared: HashMap<String, Prepared>,
    cites: CiteCheck,
    visible_preview: Preview,
    pages: page_card::Pages,
    turn_seen: Option<Instant>,
    arrived: HashMap<String, Instant>,
    tree_parts: HashSet<String>,
    part_arrived: HashMap<String, Instant>,
    tree_folds: HashMap<String, (bool, Option<Instant>)>,
    tree_motion: bool,
    stats: Option<Stats>,
    composer: Entity<TextareaState>,
    composer_placeholder: String,
    ask_form: AskForm,
    ask_scroll: (String, ScrollHandle),
    plan_scroll: (String, ScrollHandle),
    plan_view: Option<(String, Entity<TextViewState>)>,
    plan_review: plan_review::ReviewState,
    suggest_pick: usize,
    slash_open: bool,
    suggest_dismissed: Option<String>,
    mention: mention::Mention,
    command_panel: bool,
    context_card: bool,
    confirm: Option<Confirm>,
    confirm_no_ask: bool,
    terminal_suggestion: String,
    recent: Option<Recent>,
    plugin_band: Value,
    plugin_tasks: Vec<crate::plugin_ui::PluginTaskList>,
    plugin_context_cards: Vec<crate::plugin_ui::ContextCardSpec>,
    plugin_expanded: Option<plugin_expanded::PluginExpanded>,
    plugin_pane_trees: HashMap<String, Value>,
    footer_drawer_preview: footer_bar::FooterDrawer,
    tasks_in_footer: bool,
    plugin_panes: Vec<Value>,
    plugin_shown: Option<Option<String>>,
    plugin_columns: Option<f64>,
    plugin_source: Option<crate::plugin_ui::UiSource>,
    plugin_caps: Vec<String>,
    plugin_local_tab: Option<String>,
    plugin_external_tab: Option<String>,
    plugin_question_seen: Option<(Option<SessionKey>, String)>,
    plugin_tabs_seen: Option<String>,
    plugin_tabs_waits: u8,
    plugin_hovered: HashSet<String>,
    plugin_open_steps: HashSet<String>,
    plugin_fields: HashMap<String, crate::plugin_ui::Field>,
}

impl ConversationSlot {
    pub(super) fn new(session: SessionInfo, api: Option<Api>, composer: Entity<TextareaState>, window: &Window) -> Self {
        Self {
            selected: Some(session), open_api: api, chat: Chat::default(), chat_online: true, loading: true, history_started: true,
            history_installed: false, replace_on_history: false, replace_retry: 0, pending_chat: Vec::new(), history_limit: EVENTS, has_older: false, error: None,
            list_state: ListState::new(0, ListAlignment::Bottom, px(300.)), rail_hover: None, rail_rows: Vec::new(), follow: Default::default(),
            row_ids: Vec::new(), row_signatures: Vec::new(), conversation: Default::default(), row_assets: Vec::new(),
            expanded: HashSet::new(), capsule_filters: HashMap::new(), capsule_scrolls: HashMap::new(), group_anchors: HashMap::new(), orq_days: HashSet::new(), table_column: HashMap::new(), tables: HashMap::new(), last_message: None,
            rich: HashMap::new(), prepared: HashMap::new(), cites: CiteCheck::default(),
            visible_preview: Preview::default(), pages: page_card::Pages::new(window.window_handle()), turn_seen: None,
            arrived: HashMap::new(), tree_parts: HashSet::new(), part_arrived: HashMap::new(), tree_folds: HashMap::new(), tree_motion: false,
            stats: None, composer, composer_placeholder: String::new(), ask_form: AskForm::default(), ask_scroll: Default::default(),
            plan_scroll: Default::default(), plan_view: None, plan_review: Default::default(), suggest_pick: 0, slash_open: false,
            suggest_dismissed: None, mention: Default::default(), command_panel: false, context_card: false, confirm: None,
            confirm_no_ask: false, terminal_suggestion: String::new(), recent: None, plugin_band: Value::Null, plugin_tasks: Vec::new(), plugin_context_cards: Vec::new(), plugin_expanded: None, plugin_pane_trees: HashMap::new(), footer_drawer_preview: footer_bar::FooterDrawer::None, tasks_in_footer: true, plugin_panes: Vec::new(),
            plugin_shown: None, plugin_columns: None, plugin_source: None, plugin_caps: Vec::new(), plugin_local_tab: None, plugin_external_tab: None,
            plugin_question_seen: None, plugin_tabs_seen: None, plugin_tabs_waits: 0, plugin_hovered: HashSet::new(),
            plugin_open_steps: HashSet::new(), plugin_fields: HashMap::new(),
        }
    }

    /// Conversa desenhada sem a faixa de baixo (prévia da busca): a lista de tarefas aberta fica na conversa.
    pub(super) fn without_footer(mut self) -> Self {
        self.tasks_in_footer = false;
        self
    }

    /// A chave de um clique é desta conversa: id de linha ou de evento, com ou sem o sufixo da parte.
    pub(super) fn owns(&self, key: &str) -> bool {
        let base = key.split([':', '#']).next().unwrap_or(key);
        self.row_ids.iter().any(|id| id == base || id == key || key.strip_prefix(id.as_str()).is_some_and(|rest| rest.starts_with('#')))
            || self.chat.events.iter().any(|event| event.id == base)
            || self.conversation.items.last().is_some_and(|item| matches!(item, Item::Tasks { id, .. } if id == base))
            || self.plugin_tasks.iter().any(|list| base.strip_prefix(PLUGIN_TASKS) == Some(list.id.as_str()))
    }
}

pub(super) enum TabPreviewReply {
    History(u64, u64, Result<api::History, Failure>),
    Live(u64, Update),
    Wallpaper(Result<Option<Arc<RenderImage>>, Failure>),
}

/// Papel de parede no modo Janela: o app não o desenha (o desktop aparece por trás), mas a prévia cobre a conversa e
/// precisa da foto para ficar igual ao resto da janela.
fn wallpaper_window() -> bool {
    let a = appearance::get();
    a.background == appearance::Background::Desktop && a.wallpaper == appearance::Wallpaper::Window
}

/// Onde a conversa da prévia é desenhada.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum PreviewPlace {
    /// Por cima da aba, com o mouse parado nela.
    Tab,
    Ticket,
    /// A do subagente, no painel direito, com a conversa principal na tela ao mesmo tempo.
    Side,
}

pub(super) struct TabPreview {
    place: PreviewPlace,
    server: String,
    binding: SessionInfo,
    blocked: bool,
    target: Target,
    seq: u64,
    history_epoch: u64,
    /// `None` enquanto o pacote está dentro do `Hangar` (desenho ou evento da prévia).
    slot: Option<ConversationSlot>,
    etag: Option<String>,
    loaded: bool,
    busy: bool,
    error: Option<String>,
    hovered: bool,
    /// A pessoa clicou ou digitou dentro da prévia.
    engaged: bool,
    /// Eventos pedidos ao `/history`; sobe a cada página anterior.
    limit: usize,
    /// O modo de permissão vem do SSE na principal; aqui, da leitura do ciclo, uma vez.
    mode_read: bool,
    _composer: Subscription,
    _mention: Subscription,
    _poll: Option<Task<()>>,
    _events: Option<tokio::task::JoinHandle<()>>,
}

/// Só vale depois do layout do quadro: linha acima da tela ainda sem medida conta 0 px, e o meio passaria por topo.
pub(super) fn near_top(list: &ListState) -> bool { -f32::from(list.scroll_px_offset_for_scrollbar().y) < OLDER_NEAR }

/// A primeira das linhas `held` que continua em `now`, com o lugar dela nas duas. O grupo do topo troca de id quando a
/// página anterior traz o começo dele.
fn held_row(held: &[String], now: &[String]) -> Option<(usize, usize)> {
    held.iter().enumerate().find_map(|(n, id)| Some((n, now.iter().position(|row| row == id)?)))
}

impl Drop for TabPreview {
    fn drop(&mut self) {if let Some(task)=self._events.take() {task.abort();}}
}

impl TabPreview {
    fn session_key(&self) -> Option<SessionKey> {
        SessionKey::for_open_chat(&self.server, self.slot.as_ref()?.selected.as_ref()?)
    }
}

impl Hangar {
    pub(super) fn with_bound_conversation(&mut self,key: &SessionKey,cx: &mut Context<Self>,action: impl FnOnce(&mut Self,&mut Context<Self>)) {
        let owner=self.tab_preview.as_ref().and_then(TabPreview::session_key);
        let current=self.delivery.current(key.clone());
        if owner.as_ref()==Some(&current) {self.with_tab_preview_slot(cx,action);} else {action(self,cx);}
    }

    fn embedded_conversation(&self) -> bool {self.tab_preview.as_ref().is_some_and(|p|p.place!=PreviewPlace::Tab)}

    pub(super) fn ticket_conversation(&self) -> bool {self.tab_preview.as_ref().is_some_and(|p|p.place==PreviewPlace::Ticket)}

    pub(super) fn beside_target(&self) -> Option<&Target> { self.tab_preview.as_ref().filter(|p| p.place == PreviewPlace::Side).map(|p| &p.target) }

    pub(super) fn subagent_beside(&self) -> bool { self.beside_target().is_some() }

    /// A conversa no lugar da principal é a da prévia, e não a da busca.
    pub(super) fn preview_in_place(&self) -> bool {
        self.in_tab_preview && self.tab_preview.as_ref().is_some_and(|p| p.slot.is_none())
    }

    /// A conversa no lugar da principal é a do painel. A prévia da busca também liga `in_tab_preview`, até com o painel
    /// aberto: só o pacote fora do `slot` diz qual das duas é.
    pub(super) fn side_in_place(&self) -> bool {
        self.in_tab_preview && self.tab_preview.as_ref().is_some_and(|p| p.place == PreviewPlace::Side && p.slot.is_none())
    }

    /// Entra ou sai da conversa da prévia, com as âncoras da que ficou no lugar. Devolve o valor de antes.
    pub(super) fn set_in_preview(&mut self, inside: bool) -> bool {
        let before = std::mem::replace(&mut self.in_tab_preview, inside);
        popup::anchors_beside(self.side_in_place());
        before
    }

    /// A conversa de `target` ligada no painel direito; a que perdeu a sessão (reaberta, outra conta) liga de novo.
    pub(super) fn ensure_beside(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_preview.as_ref().is_some_and(|p| p.place == PreviewPlace::Side && p.target == *target && !p.blocked) { return; }
        // Sem conexão com a máquina ela não liga, e o desenho do painel tentaria de novo a cada quadro.
        if self.machine_api(&target.server).is_none() { return; }
        self.open_embedded_conversation(target.clone(), PreviewPlace::Side, window, cx);
    }

    /// A prévia é da raiz; a do painel, de uma área guardada, que só redesenha chamada.
    fn notify_preview(&self, cx: &mut Context<Self>) {
        if self.subagent_beside() { self.notify_areas(panes::AreaSet::SIDE, cx); } else { cx.notify(); }
    }

    pub(super) fn open_embedded_conversation(&mut self,target: Target,place: PreviewPlace,window: &mut Window,cx: &mut Context<Self>) {
        if let Some(preview)=self.tab_preview.as_mut().filter(|p|p.place!=PreviewPlace::Tab && p.target==target && !p.blocked) {
            preview.place=place;
            if preview.error.is_some() { self.retry_preview_history(cx); }
            return;
        }
        self.close_tab_preview(cx);
        self.open_tab_preview(target.clone(),window,cx);
        let Some(api)=self.machine_api(&target.server) else {return;};
        if let Some(preview)=self.tab_preview.as_mut() {
            preview.place=place;
            preview._poll=None;
            let (seq,connection,tx)=(preview.seq,self.connection,self.tx.clone());
            preview._events=Some(self.runtime.spawn(super::forward_stream_to(api,Some(target.name),connection,None,tx,
                move |update|Payload::TabPreview(TabPreviewReply::Live(seq,update)))));
        }
        self.fetch_tab_preview(cx);
    }

    pub(super) fn apply_preview_update(&mut self,update: ChatUpdate,window: &mut Window,cx: &mut Context<Self>) {
        match update {
            ChatUpdate::Message(event)=>{self.confirm_chat_message(&event,window,cx);self.chat.apply(event);}
            // Como na conversa aberta: só troca a nota que a prévia já mostra.
            ChatUpdate::NoticeUpdate(event)=>{if self.chat.events.iter().any(|known|known.id==event.id) {self.chat.apply(event);}}
            ChatUpdate::Preview(preview)=>{self.chat.update_preview(preview);self.visible_preview=self.chat.preview.clone();}
            ChatUpdate::State(state)=>{
                // Sem o cronômetro da conversa aberta: o que o registro não cobriu sai com o fim do turno (pedido de
                // permissão não é fim: o registro ainda vem).
                if !matches!(state.state.as_str(),"working"|"awaiting_input") {
                    self.chat.live_thinking.clear();
                    self.chat.drop_unawaited_preview();
                }
                self.chat.update_state(state);if self.chat.ask.is_none() {self.ask_form=AskForm::default();}
            }
            ChatUpdate::Question(ask)=>{if self.chat.update_ask(ask) {self.ask_form=AskForm::default();}}
            ChatUpdate::Thinking(text)=>{
                self.chat.update_live_thinking(text);
                // Quadro que chega depois do fim do turno não tem outro estado para tirá-lo.
                if !matches!(self.chat.state.state.as_str(),"working"|"awaiting_input") {self.chat.live_thinking.clear();}
            }
            ChatUpdate::CommandOutput(output)=>self.chat.command_output=output,
            // A conversa incorporada também tem pergunta aberta: o mock publicado no mesmo script aparece já.
            ChatUpdate::Page(page,ts)=>{self.chat.add_pending_page(page,ts);}
            ChatUpdate::Reset=>{},
        }
        if self.chat.preview.text.is_empty() {self.visible_preview=Preview::default();}
        self.sync_tab_preview_rows(cx);
    }

    fn watch_preview_scroll(list: &ListState, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        // O handler roda com a lista emprestada: ler a posição só depois que ela soltar.
        list.set_scroll_handler(move |_, _, cx| {
            let view = view.clone();
            cx.defer(move |cx| { view.update(cx, |this, cx| this.in_tab_preview_slot(cx, |this, _| this.follow_where_it_stopped())).ok(); });
        });
    }

    fn reset_preview_history(&mut self,window: &Window,cx: &mut Context<Self>) {
        let Some(preview)=self.tab_preview.as_mut() else {return;};
        let Some(slot)=preview.slot.take() else {return;};
        let Some(session)=slot.selected else {return;};
        let slot=ConversationSlot::new(session,slot.open_api,slot.composer,window);
        Self::watch_preview_scroll(&slot.list_state,cx);
        preview.slot=Some(slot);
        preview.history_epoch+=1;
        (preview.busy,preview.loaded,preview.etag)=(false,false,None);
        self.fetch_tab_preview(cx);
    }
    /// Roda `f` com a conversa da prévia no lugar da principal e destroca antes de devolver.
    pub(super) fn with_tab_preview_slot<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Context<Self>) -> R) -> Option<R> {
        let mut slot = self.tab_preview.as_mut()?.slot.take()?;
        self.swap_conversation(&mut slot);
        let inside = self.set_in_preview(true);
        let result = f(self, cx);
        self.swap_conversation(&mut slot);
        if let Some(preview) = self.tab_preview.as_mut() { preview.slot = Some(slot); }
        self.set_in_preview(inside);
        Some(result)
    }

    /// Como `with_tab_preview_slot`, mas também dentro de um evento da prévia, quando a conversa dela já está no lugar.
    fn in_tab_preview_slot<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Context<Self>) -> R) -> Option<R> {
        if self.tab_preview_parked.is_some() { return Some(f(self, cx)); }
        self.with_tab_preview_slot(cx, f)
    }

    /// Clique ou tecla dentro da prévia: a conversa dela entra no lugar até o fim deste evento, para todo handler do chat
    /// (enviar, colar, anexar, modelo, permissão, histórico) agir na sessão dela.
    pub(super) fn enter_tab_preview_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_preview_parked.is_some() { return; }
        let Some(mut slot) = self.tab_preview.as_mut().and_then(|p| p.slot.take()) else { return; };
        self.swap_conversation(&mut slot);
        self.tab_preview_parked = Some(slot);
        self.set_in_preview(true);
        cx.defer_in(window, |this, _, _| this.leave_tab_preview_event());
    }

    /// Ação que a raiz captura antes da prévia: com o cursor no campo dela, vale para a conversa dela.
    pub(super) fn enter_typed_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.tab_preview.as_ref().and_then(|p| p.slot.as_ref()).is_some_and(|slot| slot.composer.read(cx).focus_handle(cx).is_focused(window));
        if typing { self.enter_tab_preview_event(window, cx); }
    }

    /// Devolve a conversa principal ao lugar; sem evento da prévia em curso, não faz nada.
    pub(super) fn leave_tab_preview_event(&mut self) {
        let Some(mut parked) = self.tab_preview_parked.take() else { return; };
        self.swap_conversation(&mut parked);
        self.set_in_preview(false);
        // A prévia pode ter fechado no meio do evento: o pacote dela vai junto.
        if let Some(preview) = self.tab_preview.as_mut() { preview.slot = Some(parked); }
    }

    /// Clique de linha que veio da prévia: abrir e fechar mexe na conversa dela, não na principal.
    pub(super) fn tab_preview_owns(&self, key: &str) -> bool {
        self.tab_preview.as_ref().and_then(|p| p.slot.as_ref()).is_some_and(|slot| slot.owns(key))
    }

    pub(super) fn toggle_in_tab_preview(&mut self, key: String, cx: &mut Context<Self>) -> bool {
        if self.in_tab_preview || !self.tab_preview_owns(&key) { return false; }
        self.with_tab_preview_slot(cx, |this, cx| this.toggle_here(key, cx));
        true
    }

    pub(super) fn set_capsule_filter_in_tab_preview(&mut self, row: String, filter: capsule_look::CapsuleFilter, cx: &mut Context<Self>) -> bool {
        if self.in_tab_preview || !self.tab_preview_owns(&row) { return false; }
        self.with_tab_preview_slot(cx, |this, cx| this.set_capsule_filter_here(row, filter, cx));
        true
    }

    pub(super) fn capsule_reasoning_in_tab_preview(&mut self, row: &str, cx: &mut Context<Self>) -> Option<String> {
        if self.in_tab_preview || !self.tab_preview_owns(row) { return None; }
        let row = row.to_owned();
        self.in_tab_preview_slot(cx, |this, _| this.capsule_reasoning_here(&row))
    }

    /// Dono que o ditado teria dentro da prévia aberta (a sessão dela).
    pub(super) fn tab_preview_dictation_owner(&mut self, cx: &mut Context<Self>) -> Option<SessionOwner> {
        self.tab_preview.as_ref()?;
        self.in_tab_preview_slot(cx, |this, cx| this.dictation_owner(cx)).flatten()
    }

    pub(super) fn tab_preview_copy_text(&self, id: &str) -> Option<String> {
        let slot = self.tab_preview.as_ref()?.slot.as_ref()?;
        slot.chat.events.iter().find(|event| event.id == id).map(ChatEvent::body)
    }

    /// Painel do compositor aberto pela prévia: o da raiz é desenhado com a conversa dela.
    pub(super) fn tab_preview_owns_popup(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(slot) = self.tab_preview.as_ref().and_then(|p| p.slot.as_ref()) else { return false; };
        if slot.command_panel || slot.context_card || slot.recent.is_some() || slot.plan_review.is_expanded() { return true; }
        let Some(open) = self.ctl_snapshot() else { return false; };
        let key = self.with_tab_preview_slot(cx, |this, _| this.selected_key()).flatten();
        key.as_ref() == Some(open.session())
    }

    /// O painel aberto pela prévia é desenhado na raiz, fora da caixa dela: a camada cobre a janela para que todo clique
    /// enquanto ele está aberto (nele ou no fundo que o fecha) troque para a conversa da prévia antes de agir.
    pub(super) fn render_tab_preview_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let popup = self.with_tab_preview_slot(cx, |this, cx| this.render_popup(window, cx)).flatten()?;
        Some(div().absolute().inset_0()
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| this.enter_tab_preview_event(window, cx)))
            .capture_any_mouse_up(cx.listener(|this, _, window, cx| this.enter_tab_preview_event(window, cx)))
            .child(popup).into_any_element())
    }

    pub(super) fn render_owned_plan_review_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let expanded = self.with_tab_preview_slot(cx, |this, _| this.plan_review.is_expanded()).unwrap_or(false);
        if !expanded { return self.render_plan_review_overlay(window, cx); }
        self.with_tab_preview_slot(cx, |this, cx| this.render_plan_review_overlay(window, cx)).flatten()
    }

    /// Foco no campo só segura a prévia depois que a pessoa clicou ou digitou nela: foco que chegou sozinho não conta.
    fn tab_preview_typing(&self, window: &Window, cx: &App) -> bool {
        let Some(preview) = self.tab_preview.as_ref() else { return false; };
        preview.slot.as_ref().is_some_and(|slot| {
            let input = slot.composer.read(cx);
            (preview.engaged && input.focus_handle(cx).is_focused(window)) || !input.value().trim().is_empty()
        })
    }

    fn tab_preview_held(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.tab_preview_typing(window, cx) || self.tab_preview_owns_popup(cx) || self.dictation_in_tab_preview(cx)
    }

    /// Roda do mouse ou clique na faixa: a prévia sai e só volta depois de mexer e parar sobre uma aba.
    pub(super) fn cancel_tab_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.embedded_conversation() {return;}
        self.tab_hover_epoch += 1;
        self.tab_hover = None;
        if !self.tab_preview.as_ref().is_some_and(|p| !p.hovered) { return; }
        // Segurada (texto, painel, ditado), ela fica; o prazo de fechar volta a contar para ela sair quando soltar.
        if self.tab_preview_held(window, cx) { self.schedule_tab_preview_close(self.tab_hover_epoch, window, cx); }
        else { self.close_tab_preview(cx); }
    }

    /// A aba sob o mouse na faixa mudou (`None`: saiu das abas). Pela posição, não por entrar e sair de cada aba: o que é
    /// pintado por cima da aba (o avatar animado) não a faz perder o mouse, e voltar à mesma aba depois de fechar reabre.
    pub(super) fn tab_pointer(&mut self, target: Option<Target>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = target.as_ref().filter(|t| self.selected_target().as_ref() != Some(*t)) {
            self.maybe_prefetch_hover(t);
        }
        if self.embedded_conversation() {return;}
        if !appearance::get().tab_preview { return; }
        self.tab_hover_moved = Instant::now();
        if self.tab_hover == target { return; }
        self.tab_hover_epoch += 1;
        let epoch = self.tab_hover_epoch;
        self.tab_hover = target.clone();
        // Fora das abas, ou na sessão aberta (que já está na tela): a prévia aberta fecha pelo prazo de sempre.
        let Some(target) = target.filter(|t| self.selected_target().as_ref() != Some(t)) else {
            self.schedule_tab_preview_close(epoch, window, cx);
            return;
        };
        let open = self.tab_preview.as_ref().map(|preview| preview.target == target);
        match open {
            Some(true) => {}
            // Com uma aberta, passar para outra aba troca na hora.
            // Segurada, ela não troca: passar por outra aba no caminho levaria o rascunho ou o ditado dela.
            Some(false) if self.tab_preview_held(window, cx) => {}
            Some(false) => self.open_tab_preview(target, window, cx),
            // Abre só com o mouse parado sobre a aba: passar por ela, mesmo devagar, não abre.
            None => {
                cx.spawn_in(window, async move |this, cx| {
                    let mut wait = SHOW_DELAY;
                    loop {
                        cx.background_executor().timer(wait).await;
                        let Ok(Some(rest)) = this.update_in(cx, |this, window, cx| {
                            if this.tab_hover_epoch != epoch || this.tab_hover.as_ref() != Some(&target)
                                || this.selected_target().as_ref() == Some(&target) { return None; }
                            let still = this.tab_hover_moved.elapsed();
                            if still < SHOW_DELAY { return Some(SHOW_DELAY - still); }
                            this.open_tab_preview(target.clone(), window, cx);
                            None
                        }) else { return };
                        wait = rest;
                    }
                }).detach();
            }
        }
    }

    fn schedule_tab_preview_close(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.embedded_conversation() {return;}
        if self.tab_preview.is_none() { return; }
        // Segurada (texto, painel ou ditado da prévia), confere de novo: fecha assim que soltar, com o mouse ainda fora.
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(HIDE_DELAY).await;
            let again = this.update_in(cx, |this, window, cx| {
                if this.tab_hover_epoch != epoch { return false; }
                let Some(preview) = &this.tab_preview else { return false; };
                if preview.hovered || this.tab_hover.as_ref() == Some(&preview.target) { return false; }
                if this.tab_preview_held(window, cx) { return true; }
                this.close_tab_preview(cx);
                false
            }).unwrap_or(false);
            if !again { break; }
        }).detach();
    }

    pub(super) fn close_tab_preview(&mut self, cx: &mut Context<Self>) {
        // Fechar no meio de um evento da prévia: a principal volta antes, e o pacote da prévia sai com ela.
        self.leave_tab_preview_event();
        if let Some(preview)=self.tab_preview.as_ref() && let Some(slot)=preview.slot.as_ref()
            && let Some(key)=preview.session_key() {
            let draft=slot.composer.read(cx).value().to_string();
            if draft.trim().is_empty() {self.drafts.remove(&key);} else {self.drafts.insert(key,draft);}
        }
        if let Some(image) = self.tab_preview_wallpaper.take() { cx.drop_image(image, None); }
        self.tab_preview_wallpaper_loading = false;
        if self.tab_preview.take().is_some() { cx.notify(); }
    }

    fn open_tab_preview(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.target_session(&target).cloned() else { return; };
        self.leave_tab_preview_event();
        // Como a principal: `open_api` só existe para sessão de outra máquina.
        let api = (!self.is_active_key(&target.server)).then(|| self.machine_api(&target.server)).flatten();
        let server=self.machine_api(&target.server).map(|api|api.identity()).unwrap_or_else(||target.server.clone());
        let composer = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true));
        let key=SessionKey::for_open_chat(&server,&session);
        if let Some(key)=&key {self.adopt_renamed_field(key);}
        if let Some(draft)=key.and_then(|key|self.drafts.get(&key).cloned()) {
            composer.update(cx,|input,cx|input.set_value(draft,window,cx));
        }
        let composer_sub = cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| {
            this.in_tab_preview_slot(cx, |this, cx| this.composer_event(event, window, cx));
        });
        let mention = cx.observe(&composer, |this, _, cx| { this.in_tab_preview_slot(cx, |this, cx| this.refresh_mention(cx)); });
        let binding = session.clone();
        let slot = ConversationSlot::new(session, api, composer, window);
        Self::watch_preview_scroll(&slot.list_state, cx);
        self.tab_preview_seq += 1;
        let poll = cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, cx| this.fetch_tab_preview(cx)).is_err() { break; }
            cx.background_executor().timer(POLL_EVERY).await;
        });
        self.tab_preview = Some(TabPreview {
            place: PreviewPlace::Tab,
            server,
            binding, blocked:false,
            history_epoch:0,
            target, seq: self.tab_preview_seq, slot: Some(slot), etag: None, loaded: false, busy: false, error: None, hovered: false, engaged: false,
            limit: EVENTS, mode_read: false,
            _composer: composer_sub, _mention: mention, _poll: Some(poll), _events:None,
        });
        self.load_tab_preview_wallpaper();
        cx.notify();
    }

    /// O ciclo de permissão da sessão da prévia, pela leitura sem sonda da pílula: a resposta entra no `controls.known`
    /// pela chave da sessão, e a pílula da prévia mostra o modo.
    fn read_tab_preview_mode(&self, api: Api, key: SessionKey) {
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.read(&key.name, &["permission-modes"], &[], 45).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Reply(key, Reply::Catalog(Ctl::Mode), result) }).await;
        });
    }

    /// A foto do papel de parede, uma vez, pela mesma rota do modo Vidro.
    fn load_tab_preview_wallpaper(&mut self) {
        if !wallpaper_window() || self.tab_preview_wallpaper.is_some() || self.tab_preview_wallpaper_loading { return; }
        let Some(api) = self.desktop_api() else { return; };
        self.tab_preview_wallpaper_loading = true;
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = match api.desktop_wallpaper().await {
                Ok(bytes) => tokio::task::spawn_blocking(move || crate::media::backdrop(&bytes)).await.ok().flatten()
                    .map(Some).ok_or_else(|| Failure::local("backdrop_invalid")),
                Err(error) => Err(error),
            };
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::TabPreview(TabPreviewReply::Wallpaper(result)) }).await;
        });
    }

    /// Uma batida da consulta; com um pedido em voo, a batida não pede outro.
    fn fetch_tab_preview(&mut self, cx: &mut Context<Self>) {
        if !self.validate_preview_binding() { return; }
        let Some((target, seq, epoch, etag, limit)) = self.tab_preview.as_ref().filter(|p| !p.busy && !p.blocked)
            .map(|p| (p.target.clone(), p.seq, p.history_epoch, p.etag.clone(), p.limit)) else { return; };
        let Some(api) = self.machine_api(&target.server) else {
            let error = self.machine_error(&target.server);
            if let Some(preview) = self.tab_preview.as_mut() { (preview.error, preview.loaded) = (Some(error), true); }
            cx.notify();
            return;
        };
        if let Some(preview) = self.tab_preview.as_mut() { preview.busy = true; }
        let (connection, tx) = (self.connection, self.tx.clone());
        self.runtime.spawn(async move {
            let result = api.history(&target.name, limit, etag.as_deref()).await;
            let _ = tx.send(Envelope { connection, selection: None, payload: Payload::TabPreview(TabPreviewReply::History(seq, epoch, result)) }).await;
        });
    }

    pub(super) fn retry_preview_history(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = self.tab_preview.as_mut().filter(|p| !p.busy && !p.blocked) {
            preview.error = None;
            preview.loaded = false;
            preview.etag = None;
        }
        self.fetch_tab_preview(cx);
        cx.notify();
    }

    fn validate_preview_binding(&mut self) -> bool {
        let Some(preview) = self.tab_preview.as_ref() else { return false; };
        if preview.blocked { return false; }
        let valid = self.target_session(&preview.target).is_some_and(|session| {
            match preview.binding.lifecycle_id.as_ref() {
                Some(life) => session.lifecycle_id.as_ref() == Some(life),
                None => session.jsonl == preview.binding.jsonl && session.provider == preview.binding.provider,
            }
        });
        if !valid && let Some(preview) = self.tab_preview.as_mut() {
            preview.blocked = true;
            preview.loaded = true;
            preview.error = Some(tr("request_changed"));
            if let Some(slot) = preview.slot.as_mut() { slot.chat_online = false; }
            if let Some(task) = preview._events.take() { task.abort(); }
        }
        valid
    }

    /// As linhas da conversa da prévia pelo mesmo caminho da principal, sem o que é da sessão aberta (Atividade,
    /// conferência de citações).
    pub(super) fn sync_tab_preview_rows(&mut self, cx: &mut Context<Self>) {
        let a = appearance::get();
        self.chat.settle_pending_pages();
        let stable = self.chat.take_unsynced();
        let delta = self.conversation.update(&self.chat.events, stable, conversation::View::for_look(a.tool_look, a.task_list));
        reconcile_group_keys(&self.conversation.items, &self.chat.events, &mut self.expanded, &mut self.capsule_filters, &mut self.group_anchors);
        self.sync_row_ids(Some(delta), cx);
        self.sync_transcript_question();
    }

    pub(super) fn receive_tab_preview(&mut self, reply: TabPreviewReply, window: &mut Window, cx: &mut Context<Self>) {
        let (seq, epoch, result) = match reply {
            TabPreviewReply::History(seq, epoch, result) => (seq, epoch, result),
            TabPreviewReply::Live(seq,update)=> {
                if self.tab_preview.as_ref().is_none_or(|p|p.seq!=seq) {return;}
                if !self.validate_preview_binding() { self.notify_preview(cx); return; }
                match update {
                    Update::Online=>{
                        let installed=self.with_tab_preview_slot(cx,|this,_|{this.chat_online=true;this.chat.new_connection();this.history_installed}).unwrap_or(false);
                        if installed {if let Some(preview)=self.tab_preview.as_mut() {preview.error=None;}}
                        else {self.fetch_tab_preview(cx);}
                    }
                    // A prévia mostra a conversa como chegar; não espera o stream assentar.
                    Update::CaughtUp=>{}
                    Update::Offline(error)=>{
                        if let Some(preview)=self.tab_preview.as_mut().filter(|p|!p.loaded) {preview.error=Some(Hangar::fetch_failure(&error));}
                        self.with_tab_preview_slot(cx,|this,_|this.chat_online=false);
                    }
                    Update::Frames(batch)=>{
                        let applied=self.with_tab_preview_slot(cx,|this,cx|{
                            let mut ok=true;
                            for crate::api::sse::Wire{event,data,id} in batch.frames { if !this.accept_chat_frame(&event,data,&id,window,cx).0 {ok=false; break;} }
                            ok
                        }).unwrap_or(false);
                        let _=batch.applied.send(applied);
                    }
                    Update::Frame(frame)=>{
                        if frame.event=="reset" {self.reset_preview_history(window,cx);let _=frame.applied.send(true);}
                        else {
                            let applied=self.with_tab_preview_slot(cx,|this,cx|this.accept_chat_frame(&frame.event,frame.data,&frame.id,window,cx).0).unwrap_or(false);
                            let _=frame.applied.send(applied);
                        }
                    }
                }
                self.notify_preview(cx);return;
            }
            TabPreviewReply::Wallpaper(result) => {
                self.tab_preview_wallpaper_loading = false;
                // Sem a foto, a prévia fica no fundo cheio do tema; o motivo vai ao log, a tela não muda por ele.
                match result {
                    Ok(Some(image)) if self.tab_preview.is_none() => cx.drop_image(image, Some(window)),
                    Ok(image) => {
                        if let Some(old) = std::mem::replace(&mut self.tab_preview_wallpaper, image) { cx.drop_image(old, Some(window)); }
                    }
                    Err(error) => eprintln!("prévia da aba sem papel de parede: {}", Self::fetch_failure(&error)),
                }
                cx.notify();
                return;
            }
        };
        if !self.validate_preview_binding() { self.notify_preview(cx); return; }
        let Some(target) = self.tab_preview.as_ref().map(|p| p.target.clone()) else { return; };
        let session = self.target_session(&target).cloned();
        let Some(preview) = self.tab_preview.as_mut() else { return; };
        if seq != preview.seq || epoch!=preview.history_epoch { return; }
        preview.busy = false;
        match result {
            Ok(history) => {
                (preview.etag, preview.error, preview.loaded) = (history.etag, None, true);
                let (limit, embedded) = (preview.limit, preview.place != PreviewPlace::Tab);
                let read_mode = !std::mem::replace(&mut preview.mode_read, true);
                // A lista é a fonte do estado ao vivo da sessão (trabalhando, aguardando), sem SSE próprio.
                let mode = self.with_tab_preview_slot(cx, |this, cx| {
                    if let Some(session) = session {
                        if let Some(old) = this.selected.clone() { this.follow_transcript(&old, &session, cx); }
                        if !embedded {
                            this.chat.update_state(api::dto::SessionState {session:session.name.clone(),state:session.state.clone(),
                                question:session.question.clone(),options:session.options.clone(),interaction_id:session.interaction_id.clone(),
                                problema:session.problema.clone(),label:session.label.clone(),..Default::default()});
                            let ask=session.ask_form.as_ref().and_then(|raw|serde_json::from_value(raw.clone()).ok().map(|payload|Ask::new(payload,raw)));
                            if this.chat.update_ask(ask) {this.ask_form=AskForm::default();}
                        }
                        this.selected = Some(session);
                    }
                    // As linhas do topo da tela para baixo, para a página anterior entrar sem tirar a leitura do lugar.
                    let held = (std::mem::replace(&mut this.history_limit, limit) < limit && !this.follow_pinned())
                        .then(|| this.row_ids.get(this.list_state.logical_scroll_top().item_ix..).unwrap_or_default().to_vec());
                    if let Some(events) = history.events {
                        this.has_older = events.len() >= limit;
                        if let Some(key) = this.selected_key() && let Some(arrived) = this.delivery.confirm_history(&key, &events) {
                            this.uncertain_arrived(&key, arrived, window, cx);
                        }
                        this.seed_input_history(&events, !this.has_older);
                        this.chat.merge_history(events);
                    }
                    (this.loading, this.history_installed) = (false, true);
                    for (update, _) in std::mem::take(&mut this.pending_chat) {this.apply_preview_update(update,window,cx);}
                    this.sync_tab_preview_rows(cx);
                    // A linha do topo que continua já fica no lugar pela troca de linhas; a que saiu dá lugar à seguinte.
                    if let Some((1.., item_ix)) = held.and_then(|rows| held_row(&rows, &this.row_ids)) {
                        this.list_state.scroll_to(ListOffset { item_ix, offset_in_item: px(0.) });
                    }
                    // Só o Claude tem o ciclo lido sem mexer no terminal; o modo do Codex vem só do SSE.
                    read_mode.then(|| this.session_api().zip(this.selected_key()).filter(|_| this.provider().0 == "claude")).flatten()
                }).flatten();
                if let Some((api, key)) = mode { self.read_tab_preview_mode(api, key); }
            }
            Err(error) => (preview.error, preview.loaded) = (Some(Self::fetch_failure(&error)), true),
        }
        self.notify_preview(cx);
    }

    /// A Aparência mudou o desenho das linhas: refaz as da prévia e remede todas, como a principal.
    pub(super) fn restyle_tab_preview(&mut self, cx: &mut Context<Self>) {
        self.with_tab_preview_slot(cx, |this, cx| {
            this.chat.invalidate();
            this.sync_tab_preview_rows(cx);
            this.list_state.remeasure();
        });
    }

    /// A conversa da prévia como a da área principal: a folha da Leitura e a mesma lista, cada linha desenhada pelo
    /// `render_row` com o pacote da prévia no lugar.
    fn render_tab_preview_conversation(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list_state = self.tab_preview.as_ref()?.slot.as_ref()?.list_state.clone();
        let (older_view, older_list) = (cx.entity().downgrade(), list_state.clone());
        // Depois da lista na árvore: só com as linhas deste quadro medidas dá para saber quanto há acima da tela.
        let older = canvas(|_, _, _| (), move |_, _, _, cx| {
            if !near_top(&older_list) { return; }
            let view = older_view.clone();
            cx.defer(move |cx| { view.update(cx, |this, cx| this.fetch_older_preview(cx)).ok(); });
        }).absolute();
        let view = cx.entity().downgrade();
        let sheet = (appearance::get().effective_reading() == appearance::Reading::Sheet).then(|| div().absolute().inset_0()
            .px(px(16.)).pt(px(4.)).pb(px(8.)).flex().justify_center()
            .child(column_box().h_full().rounded(px(14.)).border_1().border_color(theme::border())
                .bg(theme::sheet()).shadow(theme::sheet_shadow())));
        Some(div().relative().size_full().flex().flex_col()
            .children(sheet)
            .child(list(list_state, move |i, window, cx| {
                view.update(cx, |this, cx| this.with_tab_preview_slot(cx, |this, cx| this.render_row(i, window, cx)))
                    .ok().flatten().unwrap_or_else(|| div().into_any_element())
            }).flex_1().min_h_0())
            .child(older)
            .into_any_element())
    }

    /// A página anterior. O pedido dobra: um turno inteiro de ferramentas vira uma linha só, e páginas fixas pediriam
    /// dezenas de leituras até a conversa encher a tela.
    pub(super) fn fetch_older_preview(&mut self, cx: &mut Context<Self>) {
        let in_place = self.preview_in_place().then_some((self.has_older, self.history_limit));
        let Some(preview) = self.tab_preview.as_mut().filter(|p| !p.busy && !p.blocked && p.error.is_none()) else { return; };
        let Some((true, loaded)) = in_place.or_else(|| preview.slot.as_ref().map(|slot| (slot.has_older, slot.history_limit))) else { return; };
        // A página que falhou é pedida de novo do mesmo tamanho.
        if loaded >= preview.limit { preview.limit *= 2; }
        preview.etag = None;
        self.fetch_tab_preview(cx);
    }

    fn render_preview_body(&mut self,cx: &mut Context<Self>) -> AnyElement {
        let faint=|text: String|div().size_full().flex().items_center().justify_center().text_sm().text_color(theme::faint()).child(text).into_any_element();
        // A página anterior que falhou não apaga a conversa já lida: o aviso fica acima dela.
        let kept=self.tab_preview.as_ref().is_some_and(|p|!p.blocked && p.slot.as_ref().is_some_and(|slot|!slot.row_ids.is_empty()));
        match self.tab_preview.as_ref().map(|p|(p.loaded||kept,p.error.clone())) {
            None|Some((false,_))=>faint(tr("loading")),
            Some((true,Some(error))) if kept=>div().size_full().flex().flex_col()
                .child(div().flex_shrink_0().px_4().py_2().flex().items_center().gap_3().text_sm().text_color(theme::warning())
                    .child(div().flex_1().min_w_0().child(error))
                    .child(Button::new("preview-older-retry").outline().small().label(tr("retry"))
                        .on_click(cx.listener(|this,_,_,cx|this.retry_preview_history(cx)))))
                .child(div().flex_1().min_h_0().children(self.render_tab_preview_conversation(cx))).into_any_element(),
            Some((true,Some(error)))=>div().size_full().p_4().flex().flex_col().items_start().gap_3().text_sm().text_color(theme::warning()).child(error)
                .when(self.tab_preview.as_ref().is_some_and(|p|!p.blocked),|el|el.child(Button::new("tickets-history-retry").outline().small().label(tr("retry"))
                    .on_click(cx.listener(|this,_,_,cx|this.retry_preview_history(cx))))).into_any_element(),
            Some((true,None))=>self.render_tab_preview_conversation(cx).unwrap_or_else(||faint(tr("loading"))),
        }
    }

    fn preview_event_surface(&self,cx: &mut Context<Self>) -> Stateful<Div> {
        div().id("preview-events").relative().overflow_hidden().flex().flex_col()
            .capture_any_mouse_down(cx.listener(|this,_,window,cx| {
                if let Some(preview)=this.tab_preview.as_mut() {preview.engaged=true;}
                this.enter_tab_preview_event(window,cx);
            }))
            .capture_any_mouse_up(cx.listener(|this,_,window,cx|this.enter_tab_preview_event(window,cx)))
            .capture_key_down(cx.listener(|this,event: &KeyDownEvent,window,cx| {
                if event.keystroke.key=="escape" && !this.tab_preview_owns_popup(cx) {
                    if !this.leave_subagent_field(window,cx) {
                        if this.ticket_conversation() {this.mission.conversation=false;} else {this.close_tab_preview(cx);}
                    }
                    cx.stop_propagation();cx.notify();return;
                }
                if let Some(preview)=this.tab_preview.as_mut() {preview.engaged=true;}
                this.enter_tab_preview_event(window,cx);
            }))
    }

    pub(super) fn render_embedded_conversation(&mut self,window: &mut Window,cx: &mut Context<Self>) -> AnyElement {
        if self.validate_preview_binding() {
            let session=self.tab_preview.as_ref().and_then(|preview|self.target_session(&preview.target)).cloned();
            if let Some(session)=session {
                self.with_tab_preview_slot(cx,|this,cx| {
                    if let Some(old)=this.selected.clone() {this.follow_transcript(&old,&session,cx);}
                    this.selected=Some(session);
                });
            }
        }
        let body=self.render_preview_body(cx);
        let bottom=self.with_tab_preview_slot(cx,|this,cx|this.render_bottom_content(window,cx));
        self.preview_event_surface(cx).size_full()
            .child(div().relative().flex_1().min_h_0().child(body))
            .children(bottom.map(|area|div().flex_shrink_0().child(area))).into_any_element()
    }

    pub(super) fn render_tab_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.embedded_conversation() {return None;}
        if !appearance::get().tab_preview { return None; }
        // Diálogo aberto (o visor de imagem que a prévia abriu, por exemplo): a prévia, por cima de tudo, o esconderia.
        if window.has_active_dialog(cx) { return None; }
        let preview = self.tab_preview.as_ref()?;
        let target=preview.target.clone();
        let (left, top, bottom) = self.tab_anchor(&target)?;
        let below = appearance::get().navigation != appearance::Navigation::BottomTabs;

        let body=self.render_preview_body(cx);
        // A mesma faixa de baixo do chat (barra do plano, perguntas, fila, compositor), com a conversa da prévia no lugar.
        let bottom_area = self.with_tab_preview_slot(cx, |this, cx| this.render_bottom_content(window, cx));

        let viewport = window.viewport_size();
        let width = px(WIDTH).min(viewport.width - px(32.));
        let height = px(HEIGHT).min(viewport.height - px(140.));
        // Posição calculada aqui, não pelo `snap` do `anchored`: o papel de parede de dentro precisa dela para alinhar.
        let x = left.min(viewport.width - width - px(8.)).max(px(8.));
        let y = if below { bottom + px(8.) } else { top - px(8.) - height }.max(px(8.));
        // A foto do fundo (arquivo, vidro ou o papel de parede do modo Janela) do tamanho da janela e deslocada pela
        // posição da prévia: dentro dela aparece o mesmo pedaço que aparece atrás do app, sob o mesmo tom da janela.
        // Sem foto, fundo cheio: a conversa de trás não atravessa.
        let image = self.backdrop.as_ref().map(|(_, image)| image.clone())
            .or_else(|| wallpaper_window().then(|| self.tab_preview_wallpaper.clone()).flatten());
        let backdrop = match image {
            // As mesmas camadas da janela sobre o desktop: o tom dela, o véu e o grão do fundo por cima da foto.
            Some(image) => div().absolute().inset_0().overflow_hidden()
                .child(img(image).absolute().left(-x).top(-y).w(viewport.width).h(viewport.height).object_fit(ObjectFit::Cover))
                .child(div().absolute().inset_0().bg(theme::window_fill()))
                .child(div().absolute().inset_0().bg(theme::veil()))
                .child(self.grain_layer(size(width, height))),
            None => div().absolute().inset_0().bg(theme::background().alpha(1.)),
        };
        let content = self.preview_event_surface(cx).id("tab-preview").w(width).h(height)
            .rounded(px(14.)).border_1().border_color(theme::glass_border()).shadow(theme::popover_shadow())
            .occlude()
            .child(backdrop)
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                if let Some(preview) = this.tab_preview.as_mut() { preview.hovered = *hovered; }
                this.tab_hover_epoch += 1;
                if !*hovered { let epoch = this.tab_hover_epoch; this.schedule_tab_preview_close(epoch, window, cx); }
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| if !this.tab_preview_owns_popup(cx) { this.close_tab_preview(cx); }))
            .child(div().relative().flex_1().min_h_0().pt(px(8.)).child(body))
            .children(bottom_area.map(|area| div().relative().flex_shrink_0().child(area)));
        Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(x, y)).child(content)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{div, list, point, prelude::*, px, size, Context, ListAlignment, ListOffset, ListState, Window};

    struct Conversation(ListState);
    impl Render for Conversation {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            list(self.0.clone(), |_, _, _| div().h(px(40.)).w_full().into_any_element()).size_full()
        }
    }

    /// Página inteira de ferramentas vira poucas linhas, que cabem na tela e nunca rolam: ainda assim pede a anterior.
    #[gpui::test]
    fn a_page_that_does_not_fill_the_view_asks_for_the_previous_one(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let mut near_top = |rows: usize, scroll: Option<usize>| {
            let state = ListState::new(rows, ListAlignment::Bottom, px(300.));
            if let Some(item_ix) = scroll { state.scroll_to(ListOffset { item_ix, offset_in_item: px(0.) }); }
            let drawn = state.clone();
            cx.draw(point(px(0.), px(0.)), size(px(100.), px(400.)), move |_, cx| cx.new(|_| Conversation(drawn)).into_any_element());
            super::near_top(&state)
        };
        assert!(near_top(4, None));
        assert!(near_top(200, Some(0)));
        assert!(!near_top(200, None));
        assert!(!near_top(200, Some(100)));
    }

    /// Página anterior recém-chegada ainda não tem altura: a linha que ficou na tela não está no topo.
    #[gpui::test]
    fn a_page_just_added_above_does_not_count_as_the_top(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let state = ListState::new(40, ListAlignment::Bottom, px(300.));
        state.scroll_to(ListOffset { item_ix: 2, offset_in_item: px(0.) });
        let mut near_top = |state: &ListState| {
            let drawn = state.clone();
            cx.draw(point(px(0.), px(0.)), size(px(100.), px(400.)), move |_, cx| cx.new(|_| Conversation(drawn)).into_any_element());
            super::near_top(state)
        };
        assert!(near_top(&state));
        state.splice(0..0, 100);
        assert!(!near_top(&state));
    }

    #[test]
    fn the_reading_place_survives_a_top_group_that_changed_id() {
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let now = ids(&["pedido", "g-1", "fala", "fim"]);
        assert_eq!(super::held_row(&ids(&["fala", "fim"]), &now), Some((0, 2)));
        assert_eq!(super::held_row(&ids(&["g-9", "fala", "fim"]), &now), Some((1, 2)));
        assert_eq!(super::held_row(&[], &now), None);
    }
}
