//! Rolagem da conversa: colada no fim, a lista desliza até o texto novo em vez de saltar; a roda
//! do mouse anda em passos animados; só gesto da pessoa solta o fim.
use super::*;
use super::panes::Area;

// Mola de velocidade no formato do use-stick-to-bottom, com as constantes medidas pelo Zeron.
const DAMPING: f32 = 0.7;
const STIFFNESS: f32 = 0.05;
const MASS: f32 = 1.25;
const FRAME_MS: f32 = 1000. / 60.;
const MAX_CATCHUP_FRAMES: f32 = 8.;
const GROWTH_EMA: f32 = 0.12;
const CHASE_MAX_LEAD: f32 = 32.;
/// Passo máximo por quadro de 60 Hz: bloco grande entrando desliza, não salta. 1200 px/s ainda
/// alcança qualquer texto; atraso maior que 2,5 janelas teleporta.
const MAX_STEP: f32 = 20.;
/// Parada há mais que isso, a mola esquece a velocidade do texto que chegava.
const SETTLE_GRACE: Duration = Duration::from_millis(500);
const AT_BOTTOM: f32 = 2.;
/// Descendo por gesto a menos disso do fim, a lista volta a acompanhar.
const STICK_BAND: f32 = 70.;
/// Distância do fim a partir da qual a pílula "Ir para o fim" aparece, a do Zeron.
const JUMP_MIN: f32 = 320.;
/// Salto maior que isso (em alturas da janela) teleporta até essa distância e desliza o resto.
const GLIDE_MAX_VIEWPORTS: f32 = 2.5;
/// Um entalhe da roda (3 linhas no padrão do sistema) anda 100 px, o passo dos navegadores; os 20 px por linha da
/// lista davam 60 e pediam muitos giros.
const WHEEL_LINE_PX: f32 = 100. / 3.;
/// O deslize de um entalhe leva uns 220 ms: emenda no giro seguinte em vez de parar entre um e outro.
const WHEEL_TAU_MS: f32 = 75.;

/// Só para diagnosticar a roda: `HANGAR_NATIVE_WHEEL_TRACE=1` escreve no stderr cada evento, quem ficou com ele e o
/// que sobrou para andar. Sem a variável, nada é formatado nem escrito.
fn wheel_trace(line: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("HANGAR_NATIVE_WHEEL_TRACE").is_some()) { eprintln!("wheel {}", line()); }
}

/// Passo da roda neste quadro e o que ainda falta andar. Descer zera o resto ao chegar no fim:
/// sem isso, um entalhe dado já no fim fica pendente e pede um quadro atrás do outro.
fn wheel_step(wheel: f32, ms: f32, distance: f32) -> (f32, f32) {
    let mut step = wheel * (1. - (-ms / WHEEL_TAU_MS).exp());
    if (wheel - step).abs() < 0.5 { step = wheel; }
    if wheel <= 0. { return (step, wheel - step); }
    step = step.min(distance);
    (step, if distance - step <= 0.5 { 0. } else { wheel - step })
}

/// Se a âncora da lista está no trecho trocado, o gpui a zera no começo do trecho e a tela pularia para lá.
/// `heir` diz qual linha nova tem o conteúdo de uma que trocou de id, e se ela era só um resultado solto.
fn splice_keeping_anchor(list: &ListState, old_ids: &[String], range: std::ops::Range<usize>, new_ids: &[String], heir: impl Fn(&str) -> Option<(usize, bool)>) {
    let anchor = list.logical_scroll_top();
    let top = -f32::from(list.scroll_px_offset_for_scrollbar().y);
    let id = old_ids.get(anchor.item_ix);
    let grown = id.filter(|id| !new_ids.contains(id)).and_then(|id| heir(id)).map(|(at, _)| at)
        .filter(|at| (range.start..range.start + new_ids.len()).contains(at));
    // Várias linhas podem virar uma só: conta a altura do que continua abaixo da leitura. O resultado solto que vinha
    // depois sobe para a chamada dele e sai da conta.
    let size = grown.and_then(|at| (anchor.item_ix..range.end)
        .map_while(|ix| old_ids.get(ix).and_then(|id| heir(id)).filter(|(row, _)| *row == at).map(|(_, loose)| (ix, loose)))
        .filter(|&(ix, loose)| ix == anchor.item_ix || !loose)
        .map_while(|(ix, _)| list.bounds_for_item(ix)).map(|bounds| bounds.size)
        .reduce(|all, row| gpui_kit::size(all.width, all.height + row.height)));
    list.splice(range.clone(), new_ids.len());
    if !range.contains(&anchor.item_ix) { return; }
    // A linha do topo só mudou de índice dentro do trecho: ancora nela. Pixel não serve, porque linha nunca desenhada
    // vale 0 px antes da troca e a altura real depois.
    if let Some(moved) = id.and_then(|id| new_ids.iter().position(|new| new == id)) {
        list.scroll_to(ListOffset { item_ix: range.start + moved, offset_in_item: anchor.offset_in_item });
        return;
    }
    // O grupo do topo ganhou o começo dele: cresceu para cima, e a leitura se conta do fim da linha.
    if let Some(item_ix) = grown {
        let grown = ListOffset { item_ix, offset_in_item: anchor.offset_in_item };
        match size { Some(size) => list.scroll_to_grown_item(grown, size), None => list.scroll_to(grown) }
        return;
    }
    // A própria linha foi trocada (prévia virando a resposta gravada): mesma altura, contada do começo do trecho.
    let start = -f32::from(list.scroll_px_offset_for_scrollbar().y);
    list.scroll_to(ListOffset { item_ix: range.start, offset_in_item: px((top - start).max(0.)) });
}

/// A linha que hoje tem o conteúdo da linha `id`. O id do grupo é o da primeira chamada, e a página anterior pode trazer
/// uma mais antiga.
fn heir_row(items: &[Item], events: &[ChatEvent], id: &str) -> Option<(usize, bool)> {
    if id.starts_with("tasks-") { return items.iter().position(|item| matches!(item, Item::Tasks { .. })).map(|at| (at, false)); }
    let event = id.strip_prefix("g-").or_else(|| id.strip_prefix("a-")).unwrap_or(id);
    let ix = events.iter().position(|ev| ev.id == event)?;
    items.iter().position(|item| super::find::covers(item, ix)).map(|at| (at, events[ix].kind == "tool_result"))
}

#[derive(Debug, Clone, Copy, Default)]
struct StickSpring { velocity: f32, target_vel: f32, last_target: Option<f32> }

impl StickSpring {
    /// Avança `frames` quadros de 60 Hz; nunca passa do alvo e encosta nele a 0,5 px.
    fn step(&mut self, mut pos: f32, target: f32, mut frames: f32) -> f32 {
        let grew = self.last_target.map_or(0., |last| target - last);
        self.last_target = Some(target);
        if grew < -1. {
            self.target_vel = 0.;
        } else {
            let observed = grew.max(0.) / frames.max(0.25);
            self.target_vel += GROWTH_EMA * (observed - self.target_vel);
        }
        let chase = target - (self.target_vel * 9.).min(CHASE_MAX_LEAD);
        let mut v = self.velocity;
        while frames > 0. {
            let h = frames.min(1.);
            frames -= h;
            let diff = (chase - pos).max(0.);
            v += h * ((DAMPING * v + STIFFNESS * diff) / MASS - v);
            pos = (pos + ((v + self.target_vel) * h).min(MAX_STEP * h)).min(target);
        }
        self.velocity = v;
        if target - pos <= 0.5 { target } else { pos }
    }
}

/// Colar no fim em vez de deslizar: sem animação pedida pelo sistema, ou na pele Terminal, onde o texto novo aparece
/// no lugar como no terminal do Claude Code.
fn snap_to_end(cx: &App) -> bool {
    cx.reduce_motion() || appearance::get().tool_look == appearance::ToolLook::Terminal
}

pub(super) struct Follow {
    pub(super) own_message: Option<String>,
    pub(super) waiting_for_message: bool,
    pinned: bool,
    spring: StickSpring,
    tick: Option<Instant>,
    settled: Option<Instant>,
    kick: bool,
    scheduled: bool,
    /// Topo visível na última leitura: gesto se mede por ele, porque texto novo muda a distância sem mexer nele.
    last_top: f32,
    /// Pixels que a roda ainda vai andar; positivo desce.
    wheel: f32,
    wheel_tick: Option<Instant>,
    /// Rolou para cima desde o último desenho; quem responde se o topo está perto é o `older_watch`.
    rising: bool,
    last_rise: Option<Instant>,
    older: OlderGesture,
}

/// Sem pedir para subir por este tempo, o gesto acabou.
const GESTURE_PAUSE: Duration = Duration::from_millis(250);

/// Uma página anterior por gesto: a mesma subida que chega ao topo de novo não emenda a seguinte.
#[derive(Default)]
struct OlderGesture { spent: bool }

impl OlderGesture {
    /// `still`: quanto tempo desde o pedido anterior para subir.
    fn rise(&mut self, still: Duration) { if still >= GESTURE_PAUSE { self.spent = false; } }

    fn take(&mut self) -> bool { !std::mem::replace(&mut self.spent, true) }
}

impl Default for Follow {
    fn default() -> Self {
        Self { pinned: true, spring: StickSpring::default(), tick: None, settled: None, kick: false, scheduled: false,
            last_top: 0., wheel: 0., wheel_tick: None, rising: false, last_rise: None, older: OlderGesture::default(), own_message: None,
            waiting_for_message: false }
    }
}

/// Diz se um container rolável interno (`max_y`, `offset_y`) ainda pode rolar na direção de `delta_y`
/// (`delta_y > 0` = subir em direção ao topo `0`; `delta_y < 0` = descer em direção ao fim `-max_y`).
pub(super) fn inner_can_scroll(max_y: f32, offset_y: f32, delta_y: f32) -> bool {
    if max_y <= 1. || delta_y == 0. { return false; }
    if delta_y > 0. { offset_y < -0.5 } else { offset_y > -max_y + 0.5 }
}

impl Hangar {
    pub(super) fn watch_user_scroll(list: &ListState, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        // O handler roda com a lista emprestada: ler a posição só depois que ela soltar.
        list.set_scroll_handler(move |_, _, cx| {
            let view = view.clone();
            cx.defer(move |cx| { view.update(cx, |this, cx| this.user_scrolled(cx)).ok(); });
        });
    }

    /// Os quadros da mola só rodam no desenho da principal.
    fn snaps_to_end(&self, cx: &App) -> bool { self.preview_in_place() || snap_to_end(cx) }

    /// O gesto na lista das prévias: no fim, acompanha; fora dele, fica onde a pessoa parou.
    pub(super) fn follow_where_it_stopped(&mut self) {
        if self.distance_from_bottom() <= AT_BOTTOM { self.pin_to_end(); } else { self.release(); }
    }

    fn distance_from_bottom(&self) -> f32 {
        let max = f32::from(self.list_state.max_offset_for_scrollbar().y);
        (max + f32::from(self.list_state.scroll_px_offset_for_scrollbar().y)).max(0.)
    }

    /// Solta do fim e longe dele: a pílula "Ir para o fim" aparece. Perto do fim ela cobriria o próprio texto que falta.
    pub(super) fn follow_detached(&self) -> bool { !self.follow.pinned && self.distance_from_bottom() > JUMP_MIN }

    /// A faixa de baixo cresce `grow` px neste quadro e a janela da conversa encolhe o mesmo tanto. Colada no fim, a
    /// conversa segura o fim no mesmo quadro; sem isto ele ficaria atrás da faixa até a mola alcançar. Encolhendo
    /// (`grow` negativo) a lista já alinha pelo fim sozinha.
    pub(super) fn follow_bottom_grew(&mut self, grow: f32) {
        if grow <= 0. || !self.follow.pinned || self.follow.wheel != 0. { return; }
        // Parada no fim, cola nele; deslizando até ele, só desce o que a faixa tomou.
        if self.distance_from_bottom() <= 1. { self.list_state.scroll_to_end(); } else { self.list_state.scroll_by(px(grow)); }
    }

    /// Colada no fim: o que entra agora aparece na tela.
    pub(super) fn follow_pinned(&self) -> bool { self.follow.pinned }

    fn visible_top(&self) -> f32 { f32::from(self.list_state.max_offset_for_scrollbar().y) - self.distance_from_bottom() }

    /// Troca as linhas `range` de `row_ids` por `new_ids` mantendo o texto da tela parado. Chamar antes de gravar
    /// `row_ids`.
    pub(super) fn splice_rows(&self, range: std::ops::Range<usize>, new_ids: &[String]) {
        splice_keeping_anchor(&self.list_state, &self.row_ids, range, new_ids,
            |id| heir_row(self.prefix_items(), &self.chat.events, id));
    }

    /// Conversa aberta ou recarregada: nasce no fim, sem deslizar.
    pub(super) fn follow_reset(&mut self) { self.follow = Follow::default(); }

    /// Conversa restaurada do cache: zera animações em voo e mantém a posição (ou colada no fim).
    pub(super) fn follow_settle_restored(&mut self) {
        self.follow.waiting_for_message = false;
        self.follow.spring = StickSpring::default();
        self.follow.tick = None;
        self.follow.settled = None;
        self.follow.kick = false;
        self.follow.scheduled = false;
        self.follow.wheel = 0.;
        self.follow.wheel_tick = None;
        if self.follow.pinned {
            self.list_state.scroll_to_end();
        }
    }

    /// Histórico antigo entrou em cima com a lista colada no fim: continua no fim. Sem isto, a troca que alcança a
    /// âncora (as linhas fixas do fim mudam com mais eventos) a repunha contada do topo, no meio da conversa antiga.
    pub(super) fn follow_keep_end(&mut self) {
        if self.follow.pinned { self.list_state.scroll_to_end(); }
    }

    /// Chamar antes de a altura das linhas mudar. Colada no fim, a lista saltaria para o fim novo
    /// no próximo layout; ancorada num pixel logo acima dele, ela fica parada e a mola desliza.
    pub(super) fn follow_content_changed(&mut self, cx: &App) {
        if !self.follow.pinned { return; }
        // Sem animação, colada acompanha colada, como o `FollowMode::Tail` fazia. Colar aqui, e não
        // no render, deixa o gesto de subir chegar ao handler antes: no render ele seria desfeito.
        if self.snaps_to_end(cx) { self.list_state.scroll_to_end(); return; }
        self.follow.kick = true;
        self.unglue(0.75);
    }

    /// Rola a conversa `step` px a pedido de uma página dela, soltando do fim.
    pub(super) fn scroll_conversation(&mut self, step: f32, cx: &mut Context<Self>) {
        if step.abs() < 1. { return; }
        self.release();
        self.unglue(0.);
        self.list_state.scroll_by(px(step));
        self.follow.last_top = self.visible_top();
        self.redraw(Area::Conversation, cx);
    }

    /// Colada no fim, a posição lógica fica além do último item e o `scroll_by` parte da altura
    /// total, não do topo visível. Troca pela posição real (menos `lift`), que o layout mantém.
    fn unglue(&self, lift: f32) {
        if self.list_state.logical_scroll_top().item_ix < self.list_state.item_count() { return; }
        self.list_state.scroll_to_end();
        let content = -f32::from(self.list_state.scroll_px_offset_for_scrollbar().y);
        let max = f32::from(self.list_state.max_offset_for_scrollbar().y);
        if max > 0. { self.list_state.scroll_by(px(max - lift - content)); }
    }

    /// "Ir para o fim" e envio: volta a acompanhar deslizando.
    pub(super) fn follow_engage(&mut self, cx: &mut Context<Self>) {
        self.pin_to_end();
        self.follow.wheel = 0.;
        if self.snaps_to_end(cx) { self.list_state.scroll_to_end(); self.redraw(Area::Conversation, cx); return; }
        // Mais de uma janela longe do fim, deslizar vira espera: salta direto.
        let viewport = f32::from(self.list_state.viewport_bounds().size.height);
        if viewport > 0. && self.distance_from_bottom() > viewport {
            self.list_state.scroll_to_end();
            self.follow.spring = StickSpring::default();
            self.redraw(Area::Conversation, cx);
            return;
        }
        self.follow.kick = true;
        self.redraw(Area::Conversation, cx);
    }

    /// Marcador lateral: solta do fim e põe a linha no topo. O `scroll_to` da lista vale para linha ainda não medida.
    pub(super) fn jump_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.follow.own_message = None;
        self.follow.waiting_for_message = false;
        self.release();
        self.follow.wheel = 0.;
        self.list_state.scroll_to(ListOffset { item_ix: row, offset_in_item: px(0.) });
        self.redraw(Area::Conversation, cx);
    }

    fn pin_to_end(&mut self) {
        self.follow.own_message = None;
        self.follow.waiting_for_message = false;
        self.follow.pinned = true;
    }

    fn release(&mut self) {
        self.follow.pinned = false;
        self.follow.spring = StickSpring::default();
        self.follow.tick = None;
        self.follow.settled = None;
    }

    /// Gesto que a própria lista tratou (trackpad, toque): afastar do fim solta; voltar perto dele cola.
    fn user_scrolled(&mut self, cx: &mut Context<Self>) {
        wheel_trace(|| format!("list scrolled by itself: pending {} dropped, pinned={}", self.follow.wheel, self.follow.pinned));
        self.follow.wheel = 0.;
        let distance = self.distance_from_bottom();
        let top = self.visible_top();
        let previous = std::mem::replace(&mut self.follow.last_top, top);
        if top < previous - 1. && distance > AT_BOTTOM {
            self.release();
        } else if !self.follow.pinned && (distance <= AT_BOTTOM || distance <= STICK_BAND && top > previous) {
            self.pin_to_end();
            self.follow.kick = true;
        }
        // Parado em zero, o gesto só pode ser para cima.
        if top < previous || top <= 0. {
            self.follow.rising = true;
            self.rise();
        }
        self.redraw(Area::Conversation, cx);
    }

    /// Subindo perto do topo e o servidor tem mais: busca sozinho, sem esperar o botão. Vale para todo caminho que rola
    /// (gesto, roda, tecla), uma página por gesto. Fica depois da lista na árvore por causa do `near_top`.
    pub(super) fn older_watch(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let rising = std::mem::take(&mut self.follow.rising);
        let (view, list) = (cx.weak_entity(), self.list_state.clone());
        canvas(|_, _, _| (), move |_, _, _, cx| {
            if !rising || !super::tab_preview::near_top(&list) { return; }
            cx.defer(move |cx| { view.update(cx, |this, cx| if this.has_older && !this.loading && this.follow.older.take() { this.load_older(cx); }).ok(); });
        }).absolute().size_0()
    }

    /// Comando da pessoa para cima. A pausa se conta entre comandos, não entre quadros: o deslize de um giro dura mais que ela.
    fn rise(&mut self) {
        let now = Instant::now();
        let last = self.follow.last_rise.replace(now);
        self.follow.older.rise(last.map_or(Duration::MAX, |last| now.saturating_duration_since(last)));
    }

    /// Entalhe da roda do mouse: vira distância a percorrer em alguns quadros, não um salto.
    fn wheel_lines(&mut self, lines: f32, cx: &mut Context<Self>) {
        let down = -lines * WHEEL_LINE_PX;
        if down < 0. { self.rise(); }
        // Conversa que cabe na janela não rola: soltar ali deixaria o texto acompanhar aos saltos.
        if down < 0. && f32::from(self.list_state.max_offset_for_scrollbar().y) > 0. { self.release(); }
        if self.follow.wheel != 0. && self.follow.wheel.signum() != down.signum() { self.follow.wheel = 0.; }
        if self.follow.wheel == 0. { self.follow.wheel_tick = None; }
        self.follow.wheel += down;
        self.pages.wheel_latch.set(Some(Instant::now()));
        wheel_trace(|| format!("step lines={lines} pending={} pinned={} from_bottom={}", self.follow.wheel, self.follow.pinned, self.distance_from_bottom()));
        self.redraw(Area::Conversation, cx);
    }

    /// As teclas de página valem só com a conversa na tela: sem página, busca, seletor ou diálogo por cima. O seletor de
    /// modelo tem lista longa própria, que precisa delas.
    pub(super) fn chat_keys_apply(&self, window: &mut Window, cx: &mut App) -> bool {
        let page_open = self.page_open();
        !page_open && !self.search.open && !self.connection_dialog && !self.controls.picker_open() && self.selected.is_some()
            && !window.has_active_dialog(cx)
    }

    /// Page Up/Down rolam uma janela da conversa, mesmo com o cursor no compositor, que não usa essas teclas. Home e End
    /// vão ao começo e ao fim só fora de campo de texto: dentro dele movem o cursor.
    pub(super) fn chat_page_key(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) -> bool {
        let viewport = f32::from(self.list_state.viewport_bounds().size.height);
        if viewport <= 0. { return false; }
        let page = (viewport - 60.).max(viewport * 0.5);
        match key {
            "pageup" | "pagedown" => {
                let up = key == "pageup";
                if cx.reduce_motion() || self.in_tab_preview {
                    if up { self.release(); self.unglue(0.); self.list_state.scroll_by(px(-page)); }
                    else if self.distance_from_bottom() - page <= STICK_BAND { self.follow_engage(cx); return true; }
                    else { self.list_state.scroll_by(px(page)); }
                    self.follow.last_top = self.visible_top();
                    if up {
                        self.follow.rising = true;
                        self.rise();
                    }
                    self.redraw(Area::Conversation, cx);
                } else {
                    self.wheel_lines(if up { page } else { -page } / WHEEL_LINE_PX, cx);
                }
                true
            }
            "home" if !window.text_input_focused() => {
                self.jump_to_row(0, cx);
                if self.has_older && !self.loading { self.load_older(cx); }
                true
            }
            // Salta e cola: depois do Home as linhas de baixo ainda não têm medida, e a distância que a mola usaria sai curta.
            "end" if !window.text_input_focused() => {
                self.pin_to_end();
                self.follow.wheel = 0.;
                self.follow.spring = StickSpring::default();
                self.list_state.scroll_to_end();
                self.redraw(Area::Conversation, cx);
                true
            }
            _ => false,
        }
    }

    /// Camada sobre a lista que pega a roda antes dela; trackpad (pixels) segue direto para a lista.
    pub(super) fn wheel_layer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    wheel_trace(|| format!("event delta={:?} ours={} reduce_motion={} at={:?}", event.delta, hitbox.should_handle_scroll(window), cx.reduce_motion(), window.mouse_position()));
                }
                if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) { return; }
                let ScrollDelta::Lines(lines) = event.delta else {
                    // Touchpad rola em pixels e a lista anda sozinha, mas o gesto começado na conversa é dela.
                    view.update(cx, |this, _| this.pages.wheel_latch.set(Some(Instant::now()))).ok();
                    return;
                };
                if lines.y == 0. { return; }
                // Quando o cursor está sobre uma caixa rolável da cápsula que ainda tem folga nessa direção,
                // cancela eventual rolagem pendente da conversa e deixa a roda seguir para a cápsula.
                if view.read_with(cx, |this, _| this.capsule_scroll_handles_wheel(event.position, lines.y)).unwrap_or(false) {
                    view.update(cx, |this, _| { this.follow.wheel = 0.; this.follow.wheel_tick = None; }).ok();
                    return;
                }
                if cx.reduce_motion() {
                    // Sem deslize a lista rola sozinha, mas o gesto começado na conversa continua sendo dela.
                    view.update(cx, |this, _| this.pages.wheel_latch.set(Some(Instant::now()))).ok();
                    return;
                }
                cx.stop_propagation();
                view.update(cx, |this, cx| this.wheel_lines(lines.y, cx)).ok();
            });
        }).absolute().inset_0()
    }

    /// Chamado no render: um quadro por vez enquanto houver mola ou roda andando.
    pub(super) fn schedule_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow.last_top = self.visible_top();
        if cx.reduce_motion() { self.follow.wheel = 0.; return; }
        if self.follow.scheduled { return; }
        // Na pele Terminal o fim cola sem mola; só a roda anda em quadros.
        let spring = !snap_to_end(cx) && self.follow.pinned && (self.follow.kick || self.distance_from_bottom() > 0.5);
        if !spring && self.follow.wheel == 0. { return; }
        self.follow.scheduled = true;
        let view = cx.weak_entity();
        window.on_next_frame(move |_, cx| { view.update(cx, |this, cx| this.scroll_frame(cx)).ok(); });
    }

    fn scroll_frame(&mut self, cx: &mut Context<Self>) {
        self.follow.scheduled = false;
        self.follow.kick = false;
        let detached = self.follow_detached();
        let now = Instant::now();
        if self.follow.wheel != 0. { self.follow.rising |= self.follow.wheel < 0.; self.wheel_frame(now); }
        if self.follow.pinned && self.follow.wheel == 0. { self.spring_frame(now); }
        // O último passo da roda não pede quadro; se ele cruzou a distância da pílula, a conversa redesenha para mostrá-la.
        if self.follow.wheel != 0. || self.follow.pinned && self.distance_from_bottom() > 0.5 || detached != self.follow_detached() {
            self.redraw(Area::Conversation, cx);
        }
    }

    fn wheel_frame(&mut self, now: Instant) {
        let ms = self.follow.wheel_tick.map_or(FRAME_MS, |t| now.duration_since(t).as_secs_f32() * 1000.).min(4. * FRAME_MS);
        self.follow.wheel_tick = Some(now);
        let down = self.follow.wheel > 0.;
        let step;
        (step, self.follow.wheel) = wheel_step(self.follow.wheel, ms, self.distance_from_bottom());
        if step < 0. { self.unglue(0.); }
        if step != 0. { self.list_state.scroll_by(px(step)); }
        let distance = self.distance_from_bottom();
        self.follow.last_top = self.visible_top();
        if down && !self.follow.pinned && distance <= STICK_BAND {
            self.pin_to_end();
            self.follow.wheel = 0.;
        }
        if self.follow.wheel == 0. { self.follow.wheel_tick = None; }
    }

    fn spring_frame(&mut self, now: Instant) {
        if self.follow.settled.is_some_and(|t| now.duration_since(t) >= SETTLE_GRACE) {
            self.follow.spring = StickSpring::default();
            self.follow.tick = None;
            self.follow.settled = None;
        }
        let frames = self.follow.tick.map_or(1., |t| now.duration_since(t).as_secs_f32() * 1000. / FRAME_MS).min(MAX_CATCHUP_FRAMES);
        self.follow.tick = Some(now);
        let target = f32::from(self.list_state.max_offset_for_scrollbar().y);
        let mut distance = self.distance_from_bottom();
        let glide_max = GLIDE_MAX_VIEWPORTS * f32::from(self.list_state.viewport_bounds().size.height);
        if glide_max > 0. && distance > glide_max {
            self.list_state.scroll_by(px(distance - glide_max));
            distance = glide_max;
        }
        let pos = target - distance;
        let next = self.follow.spring.step(pos, target, frames);
        if next > pos { self.list_state.scroll_by(px(next - pos)); }
        self.follow.last_top = next;
        if target - next <= 0.5 {
            // Pousa num pixel, sem colar no fim: linha nova que entrou antes deste layout saltaria colada.
            self.follow.settled.get_or_insert(now);
            // Parada, o próximo crescimento parte de um quadro, não do tempo inteiro em que ficou parada.
            self.follow.tick = None;
        } else {
            self.follow.settled = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OlderGesture, StickSpring, GESTURE_PAUSE};

    #[test]
    fn one_rise_asks_for_a_single_older_page_until_it_pauses() {
        let mut gesture = OlderGesture::default();
        assert!(gesture.take());
        for _ in 0..100 {
            gesture.rise(GESTURE_PAUSE / 10);
            assert!(!gesture.take(), "a mesma subida pediu outra página");
        }
        gesture.rise(GESTURE_PAUSE);
        assert!(gesture.take(), "subida nova depois da pausa");
    }

    #[test]
    fn spring_glides_monotonically_and_lands_on_the_target() {
        let mut spring = StickSpring::default();
        let (mut pos, target) = (0., 300.);
        let mut frames = 0;
        while pos < target {
            let next = spring.step(pos, target, 1.);
            assert!(next > pos && next <= target, "{pos} -> {next}");
            assert!(next - pos <= super::MAX_STEP, "salto de {} px num quadro", next - pos);
            pos = next;
            frames += 1;
            assert!(frames < 120, "não pousou em 2 s");
        }
        assert!(frames > 6, "pousou em {frames} quadros: salto, não deslize");
    }

    #[test]
    fn spring_follows_steady_growth_without_falling_behind() {
        let mut spring = StickSpring::default();
        let (mut pos, mut target) = (0., 0.);
        for _ in 0..240 {
            target += 4.;
            pos = spring.step(pos, target, 1.);
            assert!(pos <= target);
        }
        assert!(target - pos < 40., "ficou {} px atrás do texto", target - pos);
    }

    #[test]
    fn late_frames_move_proportionally_but_never_past_the_target() {
        let mut spring = StickSpring::default();
        let next = spring.step(0., 2000., 4.);
        assert!(next <= 4. * super::MAX_STEP + 0.01, "{next} px em 4 quadros");
        let mut spring = StickSpring::default();
        assert_eq!(spring.step(29.8, 30., 8.), 30.);
    }

    /// Agente de fundo que termina volta do fim para o meio: o trecho trocado vai dele até o fim e engole a linha do
    /// topo da tela, que só mudou de índice.
    #[test]
    fn splice_keeps_the_anchor_row_that_moved_inside_the_range() {
        use gpui_kit::{ListAlignment, ListOffset, ListState, px};
        let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let old = ids(&["a", "b", "c", "d", "e", "pin"]);
        let list = ListState::new(old.len(), ListAlignment::Bottom, px(300.));
        list.scroll_to(ListOffset { item_ix: 3, offset_in_item: px(12.) });
        super::splice_keeping_anchor(&list, &old, 1..6, &ids(&["agent", "b", "c", "d", "e"]), |_| None);
        let top = list.logical_scroll_top();
        assert_eq!((top.item_ix, top.offset_in_item), (4, px(12.)));
    }

    /// A página anterior traz o começo do grupo do topo, que troca de id: a leitura fica nele, e não no topo da página nova.
    #[test]
    fn older_page_keeps_the_top_group_that_changed_id() {
        use crate::{api::dto::ChatEvent, conversation::{Item, Tool}};
        use gpui_kit::{ListAlignment, ListOffset, ListState, px};
        let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let events: Vec<ChatEvent> = ["pedido", "c1", "c2", "fala"].iter().map(|id| ChatEvent { id: (*id).into(), ..Default::default() }).collect();
        let items = [Item::Event(0), Item::Group { id: "g-c1".into(), tools: vec![Tool { call: 1, result: None }, Tool { call: 2, result: None }] }, Item::Event(3)];
        let old = ids(&["g-c2", "fala"]);
        let anchored = |new: &[&str], heir: &dyn Fn(&str) -> Option<(usize, bool)>| {
            let list = ListState::new(old.len(), ListAlignment::Bottom, px(300.));
            list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(12.) });
            super::splice_keeping_anchor(&list, &old, 0..1, &ids(new), heir);
            let top = list.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        };
        assert_eq!(anchored(&["pedido", "g-c1"], &|id| super::heir_row(&items, &events, id)), (1, px(12.)));
        // Histórico trocado por outro: nada herda a linha, e a tela não vai para o fim.
        assert_eq!(anchored(&["outro", "g-x", "y"], &|id| super::heir_row(&[], &[], id)).0, 0);
    }

    /// O grupo do topo, aberto, cresce para cima com a página anterior: o que estava na tela fica, com a roda andando ou não.
    #[gpui::test]
    fn an_open_group_that_grows_upwards_keeps_the_reading_place(cx: &mut gpui::TestAppContext) {
        use gpui_kit::{div, list, point, prelude::*, px, size, Context, ListAlignment, ListOffset, ListState, Window};
        struct Conversation(ListState, Vec<f32>);
        impl Render for Conversation {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let heights = self.1.clone();
                list(self.0.clone(), move |ix, _, _| div().h(px(heights[ix])).w_full().into_any_element()).size_full()
            }
        }
        let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let cx = cx.add_empty_window();
        // Duas linhas virando uma: o resultado solto antes do grupo, e depois dele.
        let (loose_first, loose_last) = ([("r1", true), ("g-c2", false)], [("g-c2", false), ("r1", true)]);
        for (merged, wheel, offset) in [(None, 0., 350.), (None, -20., 330.), (Some(loose_first), 0., 250.), (Some(loose_last), 0., 350.)] {
            let state = ListState::new(4, ListAlignment::Bottom, px(300.));
            state.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(50.) });
            let mut draw = |heights: &[f32]| {
                let (state, heights) = (state.clone(), heights.to_vec());
                cx.draw(point(px(0.), px(0.)), size(px(100.), px(200.)), move |_, cx| cx.new(|_| Conversation(state, heights)).into_any_element());
            };
            draw(&[100.; 4]);
            let old = merged.map_or(ids(&["g-c2", "a", "b", "c"]), |rows| ids(&[rows[0].0, rows[1].0, "b", "c"]));
            super::splice_keeping_anchor(&state, &old, 0..merged.map_or(1, |rows| rows.len()), &ids(&["x", "y", "g-c1"]),
                |id| merged.map_or(vec![("g-c2", false)], |rows| rows.to_vec()).iter().find(|row| row.0 == id).map(|row| (2, row.1)));
            state.scroll_by(px(wheel));
            draw(if merged.is_some() { &[100., 100., 400., 100., 100.] } else { &[100., 100., 400., 100., 100., 100.] });
            let top = state.logical_scroll_top();
            assert_eq!((top.item_ix, top.offset_in_item), (2, px(offset)));
            if merged.is_some() { continue; }
            // Um salto pedido antes do desenho vai ao começo da linha, não ao lugar guardado.
            super::splice_keeping_anchor(&state, &ids(&["x", "y", "g-c2", "a", "b", "c"]), 0..3, &ids(&["g-c1"]), |_| Some((0, false)));
            state.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
            draw(&[500., 100., 100., 100.]);
            assert_eq!(state.logical_scroll_top().offset_in_item, px(0.));
        }
    }

    /// A conversa guarda no fim o espaço da pílula de coordenação: rolar até o máximo deixa a última linha acima dele.
    #[gpui::test]
    fn scrolling_to_the_maximum_clears_the_space_kept_at_the_end(cx: &mut gpui::TestAppContext) {
        use gpui_kit::{div, list, point, prelude::*, px, size, Context, ListAlignment, ListState, Window};
        struct Conversation(ListState);
        impl Render for Conversation {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                list(self.0.clone(), |_, _, _| div().h(px(40.)).w_full().into_any_element()).size_full().pb(px(46.))
            }
        }
        let cx = cx.add_empty_window();
        let state = ListState::new(5, ListAlignment::Bottom, px(300.));
        let draw = |cx: &mut gpui::VisualTestContext| {
            let state = state.clone();
            cx.draw(point(px(0.), px(0.)), size(px(100.), px(100.)), move |_, cx| cx.new(|_| Conversation(state)).into_any_element());
        };
        draw(cx);
        state.scroll_to_end();
        let content = -state.scroll_px_offset_for_scrollbar().y;
        state.scroll_by(state.max_offset_for_scrollbar().y - content);
        draw(cx);
        assert_eq!(state.bounds_for_item(4).map(|row| row.bottom()), Some(px(54.)));
    }

    #[test]
    fn wheel_down_at_the_bottom_leaves_nothing_pending() {
        assert_eq!(super::wheel_step(780., super::FRAME_MS, 0.), (0., 0.));
        let (step, left) = super::wheel_step(100., super::FRAME_MS, 10.);
        assert_eq!((step, left), (10., 0.));
        let (step, left) = super::wheel_step(-100., super::FRAME_MS, 0.);
        assert!(step < 0. && left < 0. && left > -100.);
    }

    #[test]
    fn inner_can_scroll_respects_bounds_and_chains_at_edges() {
        // Sem overflow ou delta zero: nunca consome a roda.
        assert!(!super::inner_can_scroll(0., 0., 1.));
        assert!(!super::inner_can_scroll(200., -50., 0.));
        // No topo: subir passa para a conversa; descer rola a caixa interna.
        assert!(!super::inner_can_scroll(200., 0., 1.));
        assert!(super::inner_can_scroll(200., 0., -1.));
        // No fim: descer passa para a conversa; subir rola a caixa interna.
        assert!(!super::inner_can_scroll(200., -200., -1.));
        assert!(super::inner_can_scroll(200., -200., 1.));
        // No meio: consome nos dois sentidos.
        assert!(super::inner_can_scroll(200., -80., 1.));
        assert!(super::inner_can_scroll(200., -80., -1.));
    }
}
