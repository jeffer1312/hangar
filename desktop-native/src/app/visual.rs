//! Prints de antes e depois da página aberta no navegador da sessão: a seção Telas do painel Contexto (com o interruptor da
//! conversa), o cartão no fim do turno da conversa e a comparação (a cortina de `work_review::compare`).
//! Tudo vem das rotas `visual` da sessão, só do dono; o evento `visual` do chat manda reler a lista.
use super::*;
use super::device::Remote;
use super::work_review::compare;
use gpui_kit::component::switch::Switch;
use std::{collections::BTreeSet, rc::Rc};

pub(in crate::app) mod model;
use model::{Author, Listing, Pair, Placement, Shot};

/// ponytail: teto das imagens decodificadas dos prints (miniaturas e as do diálogo, ~16 prints de 1280×800 inteiros);
/// a desenhada no quadro não sai.
const IMAGE_BUDGET: usize = 64 * 1024 * 1024;
/// A ampliação local do painel reutiliza a miniatura que já está no cache.
const THUMB_SIDE: u32 = 320;
/// Teto da imagem decodificada do diálogo, a mesma da cortina da revisão.
const FULL_SIDE: u32 = 4096;
/// Miniaturas do cartão da conversa e do painel clássico.
const THUMB_W: f32 = 64.;
const PREVIEW_PAD: f32 = 12.;
const PREVIEW_GAP: f32 = 8.;
const PREVIEW_ARROW: f32 = 12.;
/// Linha do fim da conversa com os pares de um turno sem mensagem do agente.
pub(super) const VISUAL_TAIL: &str = "__visual__";

/// Idioma da página de comparação, o mesmo do app.
fn compare_lang() -> &'static str { if crate::i18n::english() { "en" } else { "pt" } }

/// O botão "No navegador" de uma linha (cartão e seção Telas): não abre a cortina junto.
fn browser_button(id: SharedString, pair_id: String, cx: &mut Context<Hangar>) -> AnyElement {
    let label = tr_shared("visual_open_browser_hint", &[]);
    div().flex_shrink_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(Button::new(id).ghost().size(px(22.)).icon(chrome::small_icon(IconName::Globe, 12., theme::muted()))
            .tooltip(label.clone()).accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| { cx.stop_propagation(); this.open_visual_in_browser(pair_id.clone(), window, cx); })))
        .into_any_element()
}

/// Imagem guardada por (par, qual, inteira, máscaras): a diferença muda com as máscaras; antes e depois, nunca.
type ImageKey = (String, Shot, bool, u64);

fn image_key(pair: &Pair, shot: Shot, full: bool) -> ImageKey {
    (pair.id.clone(), shot, full, if shot == Shot::Diff { pair.masks_tag() } else { 0 })
}

pub(super) struct Panel {
    /// Máquina e nome da sessão lida: a lista é da sessão no servidor e não muda com o transcript.
    owner: Option<(String, String)>,
    /// `Ok(None)`: servidor sem a rota ou sem acesso a ela; nada aparece.
    read: Remote<Option<Listing>>,
    /// Sobe a cada lista que chega: a imagem que falhou só é pedida de novo depois de outra leitura.
    reads: u64,
    /// Sobe a cada troca de sessão: a resposta que chega da anterior não entra.
    round: u64,
    images: MediaCache<ImageKey>,
    /// Imagem que falhou e em qual leitura; tentar a cada desenho seria um laço.
    failed: HashMap<ImageKey, u64>,
    toggling: bool,
    toggle_error: Option<String>,
    saving_masks: bool,
    mask_error: Option<String>,
    /// Pares dispensados do cartão na conversa por sessão (continuam na seção Telas do Contexto).
    dismissed: HashMap<(String, String), HashSet<String>>,
    /// Renomeação pendente `(antigo, novo)` enquanto `owner` ainda aponta para o nome antigo; migrada na troca de `owner`.
    pending_rename: Option<((String, String), (String, String))>,
    /// Sobe quando algum cartão é dispensado: recalcula `placed` na conversa.
    dismiss_gen: u64,
    /// Lugar dos cartões na conversa e a (leitura, dispensados, versão dos eventos, linhas) em que foi calculado.
    placed: Option<((u64, u64, u64, usize), Placement)>,
    /// A comparação aberta destes prints: fecha junto com a sessão.
    compare: Option<WeakEntity<compare::Compare>>,
    /// Um par por vez pode ocupar a largura da seção Telas.
    expanded_pair: Option<String>,
    /// Leitura de `GET visual` em voo: abortada ao trocar ou fechar a sessão.
    load_handle: Option<tokio::task::AbortHandle>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { owner: None, read: Remote::default(), reads: 0, round: 0, images: MediaCache::with_budget(IMAGE_BUDGET), failed: HashMap::new(),
            toggling: false, toggle_error: None, saving_masks: false, mask_error: None, dismissed: HashMap::new(), pending_rename: None,
            dismiss_gen: 0, placed: None, compare: None, expanded_pair: None, load_handle: None }
    }
}

impl Drop for Panel {
    fn drop(&mut self) { self.abort_load(); }
}

impl Panel {
    pub(super) fn abort_load(&mut self) {
        if let Some(handle) = self.load_handle.take() {
            handle.abort();
        }
    }

    pub(in crate::app) fn listing(&self) -> Option<&Listing> { self.read.ok()?.as_ref() }

    pub(in crate::app) fn pair(&self, id: &str) -> Option<&Pair> { self.listing()?.pairs.iter().find(|p| p.id == id) }

    /// Ler marca a imagem como desenhada neste quadro: o teto não a expulsa.
    pub(in crate::app) fn image(&mut self, pair: &Pair, shot: Shot, full: bool) -> Option<Arc<RenderImage>> {
        match self.images.get(&image_key(pair, shot, full)) { Some(MediaState::Image(image)) => Some(image.clone()), _ => None }
    }

    pub(in crate::app) fn failed(&self, pair: &Pair, shot: Shot, full: bool) -> bool { self.failed.contains_key(&image_key(pair, shot, full)) }

    pub(in crate::app) fn next_frame(&mut self) { self.images.next_frame(); }

    pub(in crate::app) fn saving_masks(&self) -> bool { self.saving_masks }

    pub(in crate::app) fn mask_error(&self) -> Option<String> { self.mask_error.clone() }

    /// Marca os pares como dispensados na conversa atual; devolve `true` se algum entrou agora.
    pub(in crate::app) fn dismiss(&mut self, ids: &[String]) -> bool {
        let Some(owner) = self.owner.clone() else { return false };
        if ids.is_empty() { return false; }
        let entry = self.dismissed.entry(owner).or_default();
        let mut changed = false;
        for id in ids {
            if entry.insert(id.clone()) { changed = true; }
        }
        if changed { self.dismiss_gen += 1; }
        changed
    }

    /// Migra os pares dispensados quando a sessão é renomeada (os IDs dos pares seguem no servidor).
    /// Se o painel ainda estiver exibindo o nome antigo (sessão nova ainda não entrou na lista), mantém `old` em
    /// `dismissed` e migra tudo — inclusive dispensas feitas nesse intervalo — quando `owner` trocar de fato.
    pub(in crate::app) fn rename_dismissed(&mut self, server: &str, old: &str, new: &str) {
        if old == new { return; }
        let old_key = (server.to_owned(), old.to_owned());
        let new_key = (server.to_owned(), new.to_owned());
        if self.owner.as_ref() == Some(&old_key) {
            if let Some(ids) = self.dismissed.get(&old_key).cloned() {
                self.dismissed.entry(new_key.clone()).or_default().extend(ids);
            }
            self.pending_rename = Some((old_key, new_key));
            return;
        }
        if let Some((pending_old, pending_new)) = self.pending_rename.as_mut()
            && *pending_new == old_key
        {
            if *pending_old == new_key {
                self.pending_rename = None;
            } else {
                *pending_new = new_key.clone();
            }
        }
        let Some(ids) = self.dismissed.remove(&old_key) else { return };
        self.dismissed.entry(new_key.clone()).or_default().extend(ids);
        if self.owner.as_ref() == Some(&new_key) {
            self.dismiss_gen += 1;
        }
    }

    fn finish_pending_rename(&mut self, next_owner: &Option<(String, String)>) {
        if let Some((old_key, new_key)) = self.pending_rename.take() {
            if next_owner.as_ref() == Some(&old_key) {
                self.pending_rename = Some((old_key, new_key));
                return;
            }
            if let Some(ids) = self.dismissed.remove(&old_key) {
                self.dismissed.entry(new_key).or_default().extend(ids);
            }
        }
    }

    /// Recalcula onde vão os cartões quando a lista, os dispensados, os eventos ou as linhas mudaram; devolve os eventos cujo cartão mudou
    /// (a linha deles muda de altura).
    pub(in crate::app) fn place(&mut self, events: &[ChatEvent], items: &[Item], version: u64) -> Vec<usize> {
        let key = (self.reads, self.dismiss_gen, version, items.len());
        if self.placed.as_ref().is_some_and(|(placed, _)| *placed == key) { return Vec::new(); }
        let placement = match self.listing().filter(|l| !l.pairs.is_empty()) {
            Some(listing) => {
                let rows: HashSet<usize> = items.iter().filter_map(|item| match item { Item::Event(i) => Some(*i), _ => None }).collect();
                let roles: Vec<(Author, Option<f64>)> = events.iter().enumerate().map(|(i, e)| {
                    // A mensagem que ainda não chegou ao agente não abre turno.
                    let role = if e.reached_agent() && !e.id.starts_with("pending") { Author::User }
                        else if e.is_agent_speech() && rows.contains(&i) && !super::notice_line::is_notice_line(e) { Author::Agent }
                        else { Author::Other };
                    (role, e.ts)
                }).collect();
                let created: Vec<u64> = listing.pairs.iter().map(|p| p.created_at).collect();
                let mut placement = model::place(&roles, &created);
                if let Some(hidden) = self.owner.as_ref().and_then(|o| self.dismissed.get(o))
                    && !hidden.is_empty()
                {
                    for picks in placement.at.values_mut() {
                        picks.retain(|&i| !hidden.contains(&listing.pairs[i].id));
                    }
                    placement.at.retain(|_, picks| !picks.is_empty());
                    placement.tail.retain(|&i| !hidden.contains(&listing.pairs[i].id));
                }
                placement
            }
            None => Placement::default(),
        };
        let old = self.placed.take().map(|(_, old)| old).unwrap_or_default();
        let moved: BTreeSet<usize> = old.at.keys().chain(placement.at.keys()).copied().filter(|e| old.at.get(e) != placement.at.get(e)).collect();
        self.placed = Some((key, placement));
        moved.into_iter().collect()
    }

    /// Os pares do cartão sob o evento `event`.
    pub(in crate::app) fn card_at(&self, event: usize) -> Option<Vec<usize>> {
        self.placed.as_ref()?.1.at.get(&event).filter(|picks| !picks.is_empty()).cloned()
    }

    /// Assinatura da linha do fim (os pares dela); `None` sem par no fim.
    pub(in crate::app) fn tail(&self) -> Option<String> {
        let (_, placement) = self.placed.as_ref()?;
        if placement.tail.is_empty() { return None; }
        let listing = self.listing()?;
        Some(placement.tail.iter().filter_map(|&i| listing.pairs.get(i)).map(|p| p.id.as_str()).collect::<Vec<_>>().join(","))
    }
}

/// Miniatura do print com a proporção do par.
fn thumb(image: Option<Arc<RenderImage>>, w: f32, pair: &Pair) -> Div { thumb_view(image, w, (pair.width, pair.height)) }

/// Nas menores larguras, ampliar as duas lado a lado mal mudaria o tamanho da imagem.
fn preview_width(inner: f32, expanded: bool) -> (f32, bool) {
    let available = (inner - 2. * (PREVIEW_PAD + 1.)).max(1.);
    let stacked = expanded && inner < 340.;
    let width = if stacked { available }
        else if expanded { (available - PREVIEW_ARROW - 2. * PREVIEW_GAP) / 2. }
        else { ((inner - 220.) / 2.).clamp(THUMB_W, 112.) };
    (width.floor().min(THUMB_SIDE as f32), stacked)
}

/// Miniatura de um print de `size` (largura, altura); sem a imagem, a caixa vazia. A novidade desenha a mesma.
pub(crate) fn thumb_view(image: Option<Arc<RenderImage>>, w: f32, (width, height): (u32, u32)) -> Div {
    preview_image(image, w, (width, height), false)
}

fn preview_height(w: f32, (width, height): (u32, u32), expanded: bool) -> f32 {
    let ratio = if width > 0 && height > 0 { height as f32 / width as f32 } else { 0.625 };
    (w * ratio.clamp(0.3, if expanded { 2.5 } else { 1. })).round()
}

fn preview_image(image: Option<Arc<RenderImage>>, w: f32, size: (u32, u32), expanded: bool) -> Div {
    let h = preview_height(w, size, expanded);
    let frame = div().relative().flex_none().w(px(w)).h(px(h)).overflow_hidden().rounded(px(4.)).border_1().border_color(theme::border_strong()).bg(theme::inset());
    match image {
        Some(image) if expanded => frame.child(img(image).size_full().object_fit(ObjectFit::Contain)),
        Some(image) => frame.child(super::work_review::cover(image, w, h, 0.)),
        None => frame,
    }
}

fn changed_text(pair: &Pair) -> String { changed_label(pair.changed) }

/// "14% mudou".
pub(crate) fn changed_label(changed: f64) -> String {
    tr_shared("visual_changed", &[("pct", &model::percent(changed, &tr("decimal")))])
}

/// "Antes e depois da tela · N telas".
pub(crate) fn card_title(count: usize) -> String {
    if count == 1 { tr_shared("visual_card_title_one", &[]) } else { tr_shared("visual_card_title", &[("count", &count.to_string())]) }
}

/// "Antes · 1280×800 · 182 kB" e "Depois · 1280×800 · 190 kB · +4%".
pub(crate) fn size_labels(width: u32, height: u32, before_bytes: u64, after_bytes: u64) -> (String, String) {
    let pair = Pair { width, height, before_bytes, after_bytes, ..Default::default() };
    let decimal = tr("decimal");
    (tr_shared("visual_before_size", &[("size", &model::before_text(&pair, &decimal))]),
        tr_shared("visual_after_size", &[("size", &model::after_text(&pair, &decimal))]))
}

/// Endereço sem o esquema: "localhost:5173/pedidos".
pub(crate) fn short_address(url: &str) -> String { model::short_url(url) }

/// Uma tela no cartão da conversa: as duas miniaturas, o endereço e quanto mudou.
pub(crate) fn card_row(id: SharedString, before: Div, after: Div, url: String, changed: String) -> Stateful<Div> {
    div().id(id).mt(px(8.)).flex().items_center().gap(px(8.)).text_size(px(12.5))
        .role(Role::Button).aria_label(format!("{url} \u{b7} {changed}"))
        .child(before)
        .child(chrome::small_icon(IconName::ArrowRight, 12., theme::faint()))
        .child(after)
        .child(div().ml(px(6.)).flex_1().min_w_0().truncate().font_family(theme::MONO).text_color(theme::muted()).child(url))
        .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(theme::warning()).child(changed))
}

/// O cartão do fim do turno: o título com "abrir ›", o botão opcional de dispensar e as linhas das telas.
pub(crate) fn card_frame(id: SharedString, title: String, rows: Vec<Stateful<Div>>, dismiss: Option<AnyElement>) -> Stateful<Div> {
    let head = div().flex().items_center().gap(px(8.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
        .child(chrome::small_icon(IconName::Image, 14., theme::muted()))
        .child(div().flex_1().min_w_0().truncate().child(title.clone()))
        .child(div().flex_shrink_0().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(theme::muted())
            .child(format!("{} \u{203a}", tr_shared("visual_open", &[]))))
        .children(dismiss);
    div().id(id).mt(px(10.)).w_full().max_w(px(560.)).px(px(12.)).py(px(10.))
        .rounded(px(12.)).border_1().border_color(theme::border_strong()).cursor_pointer().hover(|el| el.border_color(theme::accent()))
        .role(Role::Button).aria_label(title)
        .child(head)
        .children(rows)
}

impl Hangar {
    /// A sessão aberta cujos prints o painel mostra: só o dono, e só de sessão que se lê.
    fn visual_owner(&self) -> Option<(String, String)> {
        let session = self.selected.as_ref()?;
        if !session.readable() || session.read_only() { return None; }
        Some((self.session_server()?, session.name.clone()))
    }

    /// Limpa prints e aborta leitura da sessão anterior antes de adiar `sync_visual` para após o primeiro quadro.
    pub(super) fn prepare_visual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.owner != self.visual_owner() {
            self.reset_visual(None, window, cx);
        }
    }

    /// Lê a lista uma vez ao abrir outra sessão; chamada após o primeiro quadro da conversa e no desenho do painel.
    pub(super) fn sync_visual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.visual_owner();
        if self.visual.owner == owner { return; }
        self.reset_visual(owner, window, cx);
        self.load_visual(window, cx);
    }

    /// A conversa fechou: as imagens, o lugar dos cartões e a comparação aberta eram dela.
    pub(super) fn visual_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.visual.compare.take().and_then(|c| c.upgrade()).and_then(|c| c.read(cx).dialog) { window.close_dialog_by_id(dialog, cx); }
        self.reset_visual(None, window, cx);
    }

    fn reset_visual(&mut self, owner: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &mut self.visual;
        panel.abort_load();
        panel.finish_pending_rename(&owner);
        for image in panel.images.clear() { cx.drop_image(image, Some(window)); }
        panel.failed.clear();
        panel.expanded_pair = None;
        panel.round += 1;
        panel.read.reset();
        (panel.owner, panel.placed, panel.toggling, panel.toggle_error, panel.saving_masks, panel.mask_error) = (owner, None, false, None, false, None);
    }

    /// Evento `visual` do chat: a lista da sessão mudou (par novo, máscara, interruptor).
    pub(super) fn visual_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.owner.is_none() || self.visual.owner != self.visual_owner() { self.sync_visual(window, cx); return; }
        self.load_visual(window, cx);
    }

    fn load_visual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visual.abort_load();
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(api) = self.api_for(&server) else { return };
        let seq = self.visual.read.start();
        let round = self.visual.round;
        let (done, result) = tokio::sync::oneshot::channel();
        let handle = self.runtime.spawn(async move {
            let outcome = async {
                let value = api.read(&name, &["visual"], &[], 20).await?;
                serde_json::from_value::<Listing>(value).map_err(|_| Failure::local("invalid_response"))
            }.await;
            let _ = done.send(outcome);
        }).abort_handle();
        self.visual.load_handle = Some(handle);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = result.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.visual.round == round && this.visual.read.seq == seq {
                    this.visual.load_handle = None;
                }
                this.receive_visual(round, seq, result, window, cx);
                cx.notify();
            });
        }).detach();
    }

    fn receive_visual(&mut self, round: u64, seq: u64, result: Result<Listing, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.round != round || self.visual.read.seq != seq { return; }
        let listing = match result {
            Ok(listing) => Some(listing),
            // Servidor anterior às rotas ou sem acesso a elas (convidado): nada aparece.
            Err(error) if matches!(error.status, Some(403 | 404 | 405)) => None,
            // Releitura de fundo que falhou: fica a lista de antes; a falha vai ao log, sem aviso.
            Err(error) if matches!(self.visual.read.value, Some(Ok(_))) => {
                crate::log_line(&format!("visual.read_failed status={:?} code={}", error.status, error.code.as_deref().unwrap_or("-")));
                self.visual.read.loading = false;
                return;
            }
            Err(error) => {
                let msg = Self::read_failure(&error);
                self.visual.read.finish(seq, Err(tr_shared("visual_load_error", &[("msg", &msg)])));
                self.visual_changed(cx);
                return;
            }
        };
        self.install_visual(seq, listing, window, cx);
    }

    fn install_visual(&mut self, seq: u64, listing: Option<Listing>, window: &mut Window, cx: &mut Context<Self>) {
        // Só ficam as imagens dos pares e das máscaras de agora.
        let current: HashMap<String, u64> = listing.iter().flat_map(|l| &l.pairs).map(|p| (p.id.clone(), p.masks_tag())).collect();
        let keep = |(id, shot, _, tag): &ImageKey| current.get(id).is_some_and(|t| *shot != Shot::Diff || t == tag);
        let panel = &mut self.visual;
        for image in panel.images.retain(keep) { cx.drop_image(image, Some(window)); }
        panel.failed.retain(|key, _| keep(key));
        if panel.expanded_pair.as_ref().is_some_and(|id| !current.contains_key(id))
            || !listing.as_ref().is_some_and(|l| l.enabled)
        {
            panel.expanded_pair = None;
        }
        if let Some(owner) = &panel.owner
            && !self.sidebar.renaming.contains(&super::sidebar::Target::new(&owner.0, &owner.1))
            && panel.pending_rename.as_ref().is_none_or(|(old, _)| old != owner)
            && let Some(hidden) = panel.dismissed.get_mut(owner)
        {
            hidden.retain(|id| current.contains_key(id));
            if hidden.is_empty() { panel.dismissed.remove(owner); }
        }
        panel.reads += 1;
        panel.read.finish(seq, Ok(listing));
        self.visual_changed(cx);
    }

    /// A lista mudou: o lugar dos cartões é refeito com as linhas, e a conversa e o painel redesenham.
    fn visual_changed(&mut self, cx: &mut Context<Self>) {
        if !self.in_tab_preview { self.sync_tail_rows(cx); }
        cx.notify();
    }

    /// Busca a imagem uma vez (a que falhou, de novo depois da próxima leitura); `full` decodifica no tamanho do diálogo,
    /// senão a miniatura.
    pub(in crate::app) fn want_visual_image(&mut self, pair: &Pair, shot: Shot, full: bool, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &self.visual;
        let Some((server, name)) = panel.owner.clone() else { return };
        let key = image_key(pair, shot, full);
        if panel.images.contains(&key) && panel.failed.get(&key).is_none_or(|read| *read == panel.reads) { return; }
        let Some(api) = self.api_for(&server) else { return };
        let (round, read) = (self.visual.round, self.visual.reads);
        self.visual.images.start(key.clone());
        let (id, file) = (pair.id.clone(), shot.file());
        let request = async move {
            let bytes = api.session_bytes(&name, &["visual", &id, file], &[], 60).await?;
            let size = bytes.len();
            let side = if full { FULL_SIDE } else { THUMB_SIDE };
            let decoded = tokio::task::spawn_blocking(move || media::decode(&bytes, side, side, None)).await;
            // O lugar fica vazio; sem a linha no log, nada diria que a imagem veio e não abriu.
            if !matches!(decoded, Ok(Some(_))) { crate::log_line(&format!("visual.image_decode_failed file={file} bytes={size} full={full}")); }
            Ok(decoded.ok().flatten())
        };
        run(&self.runtime, request, window, cx, move |this: &mut Hangar, result: Result<Option<Arc<RenderImage>>, Failure>, window, cx| {
            // A sessão mudou no meio: a imagem não tem mais onde ficar.
            if this.visual.round != round {
                if let Ok(Some(image)) = result { cx.drop_image(image, Some(window)); }
                return;
            }
            let state = match result {
                Ok(Some(image)) => { this.visual.failed.remove(&key); MediaState::Image(image) }
                Ok(None) => { this.visual.failed.insert(key.clone(), read); MediaState::Failed(String::new()) }
                Err(error) => {
                    crate::log_line(&format!("visual.image_failed status={:?} code={}", error.status, error.code.as_deref().unwrap_or("-")));
                    this.visual.failed.insert(key.clone(), read);
                    MediaState::Failed(error.code.unwrap_or_default())
                }
            };
            for old in this.visual.images.insert(key, state) { cx.drop_image(old, Some(window)); }
        });
    }

    /// O interruptor da conversa: desligar grava a escolha; ligar volta ao padrão (ligado).
    fn toggle_visual_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.toggling { return; }
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(listing) = self.visual.listing() else { return };
        let choice = model::session_choice(listing.enabled);
        let Some(api) = self.api_for(&server) else { return };
        (self.visual.toggling, self.visual.toggle_error) = (true, None);
        let round = self.visual.round;
        let request = async move {
            let value = api.request(&name, reqwest::Method::PUT, &["visual"], None, Some(json!({"enabled": choice})), 15).await?;
            serde_json::from_value::<Listing>(value).map_err(|_| Failure::local("invalid_response"))
        };
        run(&self.runtime, request, window, cx, move |this: &mut Hangar, result, window, cx| {
            if this.visual.round != round { return; }
            this.visual.toggling = false;
            match result {
                // Uma leitura ou máscara que chegou durante o PUT é mais nova que os pares da resposta: dela fica só o
                // interruptor, e a releitura traz os pares de depois dele.
                Ok(answer) => {
                    if !answer.enabled { this.visual.expanded_pair = None; }
                    if let Some(Ok(Some(listing))) = this.visual.read.value.as_mut() { listing.take_switch(&answer); }
                    this.load_visual(window, cx);
                    this.visual_changed(cx);
                }
                Err(error) => this.visual.toggle_error = Some(Self::read_failure(&error)),
            }
        });
        cx.notify();
    }

    /// Grava as máscaras do par `id`: o servidor refaz a diferença e devolve o par com a mudança nova.
    pub(in crate::app) fn save_visual_masks(&mut self, id: String, masks: Vec<model::Rect>, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.saving_masks { return; }
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(api) = self.api_for(&server) else { return };
        (self.visual.saving_masks, self.visual.mask_error) = (true, None);
        let round = self.visual.round;
        let request = async move {
            let value = api.request(&name, reqwest::Method::PUT, &["visual", &id, "masks"], None, Some(json!({"masks": masks})), 30).await?;
            serde_json::from_value::<Pair>(value).map_err(|_| Failure::local("invalid_response"))
        };
        run(&self.runtime, request, window, cx, move |this: &mut Hangar, result, window, cx| {
            if this.visual.round != round { return; }
            this.visual.saving_masks = false;
            match result {
                Ok(pair) => {
                    let Some(Ok(Some(listing))) = this.visual.read.value.clone() else { return };
                    let mut listing = listing;
                    if let Some(slot) = listing.pairs.iter_mut().find(|p| p.id == pair.id) { *slot = pair; }
                    let seq = this.visual.read.start();
                    this.install_visual(seq, Some(listing), window, cx);
                }
                Err(error) => this.visual.mask_error = Some(Self::read_failure(&error)),
            }
        });
        cx.notify();
    }

    /// A comparação em HTML abre no navegador da sessão só quando a sessão é desta máquina: o endereço que o servidor
    /// resolve é o 127.0.0.1 dele.
    pub(in crate::app) fn visual_browser_here(&self) -> bool {
        self.visual.owner.as_ref().and_then(|(server, _)| self.api_for(server)).is_some_and(|api| api.is_loopback())
    }

    /// A comparação em HTML do par (página inteira, o que mudou marcado) no diálogo grande de página viva.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(in crate::app) fn open_visual_page(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(api) = self.api_for(&server) else { return };
        let title = self.visual.pair(&id).map(|p| model::short_url(&p.url)).unwrap_or_default();
        let request = { let (api, name) = (api.clone(), name.clone()); async move {
            api.session_bytes(&name, &["visual", &id, "compare"], &[("lang", compare_lang())], 60).await
        } };
        run(&self.runtime, request, window, cx, move |this: &mut Hangar, result: Result<Vec<u8>, Failure>, window, cx| match result {
            Ok(bytes) => {
                let html: Rc<str> = String::from_utf8_lossy(&bytes).into();
                let host = super::page_fullscreen::Host { hangar: cx.entity().downgrade(), api, name, runtime: this.runtime.clone(),
                    window: window.window_handle() };
                let page = super::page_card::PageRef { id: String::new(), title, height: None, heights: Default::default(), own_theme: true, url: None };
                super::page_fullscreen::open(host, super::page_fullscreen::Source { page, html: Some(html), live: true, start: None, plain: true }, window, cx);
            }
            Err(error) => {
                crate::log_line(&format!("visual.page_failed status={:?} code={}", error.status, error.code.as_deref().unwrap_or("-")));
                this.visual.mask_error = Some(tr_shared("visual_page_failed", &[]));
            }
        });
    }

    /// A mesma comparação numa aba nova do navegador da sessão (aparece também com ele destacado).
    pub(in crate::app) fn open_visual_in_browser(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(api) = self.api_for(&server).filter(|api| api.is_loopback()) else { return };
        let path = format!("/api/sessions/{}/visual/{id}/compare?lang={}", crate::composer::encode_component(&name), compare_lang());
        let request = async move { api.server_send(reqwest::Method::POST, &["sessions", &name, "nav"], Some(serde_json::json!({"url": path})), 15).await };
        run(&self.runtime, request, window, cx, |this: &mut Hangar, result, _, _| if let Err(e) = result {
            crate::log_line(&format!("visual.open_browser_failed status={:?} code={}", e.status, e.code.as_deref().unwrap_or("-")));
            // A falha aparece onde a pessoa clicou: no diálogo da comparação e no aviso da seção Telas.
            this.visual.mask_error = Some(if e.detail.is_empty() { tr_shared("visual_page_failed", &[]) } else { e.detail });
        });
    }

    /// Abre a comparação nos pares `ids` (na ordem dada), começando no `at`.
    fn open_visual_compare(&mut self, ids: &[String], at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listing) = self.visual.listing() else { return };
        let pairs: Vec<compare::Pair> = ids.iter().filter_map(|id| listing.pairs.iter().find(|p| p.id == *id)).map(|p| compare::Pair {
            title: model::short_url(&p.url), before: p.id.clone(), after: p.id.clone(),
            size: (p.width > 0 && p.height > 0).then_some((p.width, p.height)), shot: Some(p.clone()),
        }).collect();
        let labels = (tr_shared("visual_before", &[]), tr_shared("visual_after", &[]));
        self.visual.compare = compare::open(compare::Images::Visual, pairs, at, labels, false, window, cx);
    }

    /// Painel Contexto › Repositório: "TELAS · N", o interruptor da conversa e os pares, do mais novo para o mais velho.
    /// `None` quando o servidor não tem a rota, enquanto a primeira leitura não chegou, ou sem sessão do dono.
    pub(super) fn render_visual_section(&mut self, beta_width: Option<f32>, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.loading && !self.deferred_session.visual_deferred(self.selection) {
            self.sync_visual(window, cx);
        }
        let classic = theme::classic();
        let title = |count: Option<usize>| {
            let label = tr_shared("visual_section", &[]);
            if classic || beta_width.is_some() {
                return match count {
                    Some(n) => super::side::beta_count_title(label, n),
                    None => super::side::beta_title(label).mb_0(),
                };
            }
            let label = label.to_uppercase();
            div().flex_1().min_w_0().truncate().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint())
                .child(match count { Some(n) => format!("{label} \u{b7} {n}"), None => label })
        };
        let Some(value) = self.visual.read.value.clone() else {
            if !self.visual.read.loading { return None }
            return Some(div().flex().items_center().gap_2()
                .child(title(None))
                .child(chrome::Spinner::new("visual-loading", IconName::LoaderCircle, px(14.), theme::accent())));
        };
        let listing = match value {
            Ok(None) => return None,
            Err(error) => return Some(div().flex().flex_col().gap(px(8.))
                .child(div().flex().items_center().child(title(None)))
                .child(div().id("visual-load-error").role(Role::Alert).text_size(px(12.5)).text_color(theme::warning()).whitespace_normal().child(error))),
            Ok(Some(listing)) => listing,
        };
        self.visual.images.next_frame();
        let toggling = self.visual.toggling;
        let switch = div().flex().items_center().text_color(theme::muted())
            .map(|el| if classic { el.min_w_0().gap(px(10.)).text_size(px(12.5)).whitespace_normal() }
                else { el.flex_shrink_0().gap(px(7.)).text_size(px(12.)) })
            .child(tr_shared("visual_switch", &[]))
            .child(Switch::new("visual-session").checked(listing.enabled).disabled(toggling).tooltip(tr_shared("visual_switch_hint", &[]))
                .accessibility_label(tr_shared("visual_switch", &[]))
                .on_click(cx.listener(|this, _: &bool, window, cx| this.toggle_visual_session(window, cx))));
        let head = super::popup::anchor(div().relative().flex().items_center().gap_2()
            .when(classic || beta_width.is_some(), |el| el.flex_wrap().justify_between()), crate::tour::anchors::VISUAL_SCREENS)
            .child(title(Some(listing.pairs.len()))).child(switch);
        let mut body = div().flex().flex_col().child(head);
        if let Some(error) = self.visual.toggle_error.clone() {
            body = body.child(div().id("visual-toggle-error").role(Role::Alert).mt(px(8.)).text_size(px(12.5)).text_color(theme::danger()).whitespace_normal().child(error));
        }
        if !listing.enabled {
            return Some(body.child(div().mt(px(10.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("visual_off", &[]))));
        }
        if listing.pairs.is_empty() {
            let empty = tr_shared("visual_empty", &[]);
            let note = div().text_size(px(12.5)).text_color(theme::faint()).whitespace_normal();
            let note = if classic {
                let end = empty.find('.').map_or(empty.len(), |at| at + 1);
                let lead = HighlightStyle { color: Some(theme::muted()), font_weight: Some(FontWeight::MEDIUM), ..Default::default() };
                note.mt(px(8.)).line_height(px(18.)).child(StyledText::new(empty).with_highlights([(0..end, lead)]))
            } else { note.mt(px(10.)).child(empty) };
            return Some(body.child(note));
        }
        let ids: Rc<Vec<String>> = Rc::new(listing.pairs.iter().map(|p| p.id.clone()).collect());
        for pair in &listing.pairs {
            for shot in [Shot::Before, Shot::After] { self.want_visual_image(pair, shot, false, window, cx); }
        }
        let here = self.visual_browser_here();
        let rows = listing.pairs.iter().enumerate().map(|(n, pair)| {
            let (before, after) = (self.visual.image(pair, Shot::Before, false), self.visual.image(pair, Shot::After, false));
            let changed = changed_text(pair);
            let ids = ids.clone();
            let row = div().id(SharedString::from(format!("visual-pair-{}", pair.id))).flex().items_center()
                .cursor_pointer().hover(|el| el.bg(theme::hover()))
                .role(Role::Button).aria_label(format!("{} \u{b7} {changed}", model::short_url(&pair.url)))
                .on_click(cx.listener(move |this, _, window, cx| this.open_visual_compare(&ids, n, window, cx)));
            let details = div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).text_size(px(12.5))
                .child(div().min_w_0().truncate().font_family(theme::MONO).child(model::url_path(&pair.url)))
                .child(div().when(beta_width.is_none(), |el| el.whitespace_nowrap())
                    .font_weight(FontWeight::SEMIBOLD).text_color(theme::warning()).child(changed));
            let browser = (pair.html && here).then(|| browser_button(SharedString::from(format!("visual-pair-browser-{}", pair.id)), pair.id.clone(), cx));
            let Some(inner) = beta_width else {
                return row.mt(px(4.)).ml(px(-6.)).p(px(6.)).rounded(px(8.)).gap(px(8.))
                    .child(thumb(before, THUMB_W, pair))
                    .child(chrome::small_icon(IconName::ArrowRight, 12., theme::faint()))
                    .child(thumb(after, THUMB_W, pair))
                    .child(details.ml(px(6.))).children(browser);
            };
            let id = pair.id.clone();
            let expanded = self.visual.expanded_pair.as_ref() == Some(&id);
            let (width, stacked) = preview_width(inner, expanded);
            let image = |shot, label| div().flex_none().flex().flex_col().items_center().gap(px(6.))
                .child(preview_image(shot, width, (pair.width, pair.height), expanded))
                .child(div().text_size(px(12.)).text_color(theme::muted()).child(tr_shared(label, &[])));
            let previews = div().flex_shrink_0().flex().items_center().gap(px(PREVIEW_GAP)).when(stacked, |el| el.flex_col())
                .child(image(before, "visual_before"))
                .child(chrome::small_icon(if stacked { IconName::ArrowDown } else { IconName::ArrowRight }, PREVIEW_ARROW, theme::faint()))
                .child(image(after, "visual_after"));
            let zoom = div().flex_shrink_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(chrome::icon_button(SharedString::from(format!("visual-pair-zoom-{id}")),
                    if expanded { IconName::Minimize } else { IconName::Maximize }, tr(if expanded { "viewer_zoom_out" } else { "viewer_zoom_in" }), cx)
                    .toggled(expanded)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.visual.expanded_pair = (!expanded).then(|| id.clone());
                        this.redraw(panes::Area::Side, cx);
                    })));
            let info = div().min_w_0().flex().items_center().gap(px(6.)).child(details).child(zoom).children(browser);
            let row = row.mt(px(8.)).w_full().p(px(PREVIEW_PAD)).rounded(px(12.)).border_1().border_color(theme::border_strong());
            if expanded || inner < 380. {
                row.flex_col().gap(px(10.)).child(info.w_full()).child(previews)
            } else {
                row.gap(px(16.)).child(previews).child(info.flex_1())
            }
        }).collect::<Vec<_>>();
        Some(body.child(div().mt(px(6.)).flex().flex_col().children(rows)))
    }

    /// O cartão sob a mensagem do agente `event`, quando o turno dela teve pares.
    pub(super) fn render_visual_card(&mut self, event: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.in_tab_preview { return None; }
        let picks = self.visual.card_at(event)?;
        self.visual_card(format!("e{event}"), &picks, window, cx)
    }

    /// A linha do fim: os pares de turno sem mensagem do agente.
    pub(super) fn render_visual_tail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let picks = self.visual.placed.as_ref().map(|(_, placement)| placement.tail.clone()).unwrap_or_default();
        self.visual_card("tail".into(), &picks, window, cx).unwrap_or_else(|| div().into_any_element())
    }

    /// "Antes e depois da tela · N telas" e uma linha por tela; o clique no cartão abre a primeira, o na linha, ela.
    fn visual_card(&mut self, key: String, picks: &[usize], window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pairs: Vec<Pair> = {
            let listing = self.visual.listing()?;
            picks.iter().filter_map(|&i| listing.pairs.get(i).cloned()).collect()
        };
        if pairs.is_empty() { return None; }
        for pair in &pairs {
            for shot in [Shot::Before, Shot::After] { self.want_visual_image(pair, shot, false, window, cx); }
        }
        let ids: Rc<Vec<String>> = Rc::new(pairs.iter().map(|p| p.id.clone()).collect());
        let title = card_title(pairs.len());
        let here = self.visual_browser_here();
        let rows = pairs.iter().enumerate().map(|(n, pair)| {
            let (before, after) = (self.visual.image(pair, Shot::Before, false), self.visual.image(pair, Shot::After, false));
            let ids = ids.clone();
            card_row(SharedString::from(format!("visual-card-{key}-{n}")), thumb(before, THUMB_W, pair), thumb(after, THUMB_W, pair),
                model::short_url(&pair.url), changed_text(pair))
                .when(pair.html && here, |el| el.child(browser_button(SharedString::from(format!("visual-card-{key}-{n}-browser")), pair.id.clone(), cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_visual_compare(&ids, n, window, cx);
                }))
        }).collect::<Vec<_>>();
        let dismiss_ids = ids.clone();
        let dismiss_label = tr_shared("visual_card_dismiss", &[]);
        let dismiss = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new(SharedString::from(format!("visual-card-{key}-dismiss")))
                    .ghost()
                    .size(px(22.))
                    .icon(chrome::small_icon(IconName::Close, 12., theme::muted()))
                    .tooltip(dismiss_label.clone())
                    .accessibility_label(dismiss_label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.visual.dismiss(&dismiss_ids) { this.visual_changed(cx); }
                    })),
            )
            .into_any_element();
        let all = ids.clone();
        Some(card_frame(SharedString::from(format!("visual-card-{key}")), title, rows, Some(dismiss))
            .on_click(cx.listener(move |this, _, window, cx| this.open_visual_compare(&all, 0, window, cx)))
            .into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn event(kind: &str, ts: f64) -> ChatEvent {
        ChatEvent { kind: kind.into(), id: format!("{kind}-{ts}"), ts: Some(ts), ..Default::default() }
    }

    fn pair(id: &str, created_at: u64) -> Pair {
        Pair { id: id.into(), url: format!("http://localhost:5173/{id}"), created_at, ..Default::default() }
    }

    #[test]
    fn expanding_a_phone_capture_preserves_its_portrait_ratio() {
        let size = (390, 844);
        assert_eq!(preview_height(195., size, true), 422.);
        assert_eq!(preview_height(64., size, false), 64.);
    }

    #[test]
    fn panel_thumbnails_grow_without_exceeding_the_available_width() {
        for inner in [193., 253., 339.9, 340., 379., 380., 400., 616., 1400.] {
            let (small, _) = preview_width(inner, false);
            let (large, stacked) = preview_width(inner, true);
            assert!(small < large && large <= THUMB_SIDE as f32);
            let pair = if stacked { large } else { large * 2. + PREVIEW_ARROW + 2. * PREVIEW_GAP };
            assert!(pair + (PREVIEW_PAD + 1.) * 2. <= inner, "{inner}: {pair}");
        }
    }

    #[test]
    fn dismiss_hides_card_from_conversation_without_removing_pairs_from_listing() {
        let mut panel = Panel::default();
        panel.owner = Some(("srv".into(), "sess".into()));
        let seq = panel.read.start();
        panel.read.finish(seq, Ok(Some(Listing {
            enabled: true,
            pairs: vec![pair("p2", 250_000), pair("p1", 150_000)],
        })));
        panel.reads = 1;
        let events = vec![event("user_msg", 100.), event("assistant_msg", 101.), event("user_msg", 200.)];
        let items = vec![Item::Event(0), Item::Event(1), Item::Event(2)];

        assert_eq!(panel.place(&events, &items, 1), vec![1]);
        assert_eq!(panel.card_at(1), Some(vec![1]));
        assert_eq!(panel.tail(), Some("p2".into()));

        assert!(panel.dismiss(&["p1".into()]));
        assert!(!panel.dismiss(&["p1".into()]), "dispensar o mesmo par de novo não força recálculo");
        assert_eq!(panel.place(&events, &items, 1), vec![1], "linha da mensagem recalcula altura");
        assert_eq!(panel.card_at(1), None);
        assert_eq!(panel.tail(), Some("p2".into()));

        assert!(panel.dismiss(&["p2".into()]));
        assert!(panel.place(&events, &items, 1).is_empty());
        assert_eq!(panel.tail(), None);
        assert_eq!(panel.listing().unwrap().pairs.len(), 2, "a seção Telas continua com todos os pares");
    }

    #[test]
    fn new_pair_in_same_turn_still_appears_after_previous_card_was_dismissed() {
        let mut panel = Panel::default();
        panel.owner = Some(("srv".into(), "sess".into()));
        let seq = panel.read.start();
        panel.read.finish(seq, Ok(Some(Listing { enabled: true, pairs: vec![pair("p1", 150_000)] })));
        panel.reads = 1;
        let events = vec![event("user_msg", 100.), event("assistant_msg", 101.)];
        let items = vec![Item::Event(0), Item::Event(1)];

        panel.place(&events, &items, 1);
        assert!(panel.dismiss(&["p1".into()]));
        panel.place(&events, &items, 1);
        assert_eq!(panel.card_at(1), None);

        let seq = panel.read.start();
        panel.read.finish(seq, Ok(Some(Listing {
            enabled: true,
            pairs: vec![pair("p2", 160_000), pair("p1", 150_000)],
        })));
        panel.reads = 2;
        assert_eq!(panel.place(&events, &items, 1), vec![1]);
        assert_eq!(panel.card_at(1), Some(vec![0]));
    }

    #[test]
    fn rename_dismissed_moves_hidden_pairs_to_new_session_name() {
        let mut panel = Panel::default();
        panel.owner = Some(("srv".into(), "old".into()));
        let seq = panel.read.start();
        panel.read.finish(seq, Ok(Some(Listing { enabled: true, pairs: vec![pair("p1", 150_000)] })));
        panel.reads = 1;
        let events = vec![event("user_msg", 100.), event("assistant_msg", 101.)];
        let items = vec![Item::Event(0), Item::Event(1)];
        assert!(panel.dismiss(&["p1".into()]));
        panel.place(&events, &items, 1);
        assert_eq!(panel.card_at(1), None);

        // Enquanto `owner` continua no nome antigo, a dispensa não desaparece e uma nova dispensa feita
        // nesse intervalo também é migrada quando `owner` troca para o nome novo.
        panel.rename_dismissed("srv", "old", "new");
        assert!(panel.dismissed.get(&("srv".into(), "old".into())).is_some_and(|s| s.contains("p1")));
        assert!(panel.dismissed.get(&("srv".into(), "new".into())).is_some_and(|s| s.contains("p1")));
        panel.place(&events, &items, 2);
        assert_eq!(panel.card_at(1), None);
        assert!(panel.dismiss(&["p2".into()]));

        // Ao efetivar a troca de owner para o nome novo, o nome antigo sai de `dismissed` levando p1 e p2.
        panel.finish_pending_rename(&Some(("srv".into(), "new".into())));
        assert!(!panel.dismissed.contains_key(&("srv".into(), "old".into())));
        let migrated = panel.dismissed.get(&("srv".into(), "new".into())).unwrap();
        assert!(migrated.contains("p1") && migrated.contains("p2"));
    }

    #[test]
    fn chained_rename_before_owner_switch_routes_pending_dismissed_to_final_name() {
        let mut panel = Panel::default();
        panel.owner = Some(("srv".into(), "a".into()));
        assert!(panel.dismiss(&["p1".into()]));

        // A -> B antes de owner trocar; dispensa p2 sob A; depois B -> C ainda com owner == A.
        panel.rename_dismissed("srv", "a", "b");
        assert!(panel.dismiss(&["p2".into()]));
        panel.rename_dismissed("srv", "b", "c");

        panel.finish_pending_rename(&Some(("srv".into(), "c".into())));
        assert!(!panel.dismissed.contains_key(&("srv".into(), "a".into())));
        assert!(!panel.dismissed.contains_key(&("srv".into(), "b".into())));
        let migrated = panel.dismissed.get(&("srv".into(), "c".into())).unwrap();
        assert!(migrated.contains("p1") && migrated.contains("p2"));

        // Ida e volta C -> D -> C enquanto owner ainda é C limpa pending_rename e mantém tudo em C.
        panel.owner = Some(("srv".into(), "c".into()));
        panel.rename_dismissed("srv", "c", "d");
        panel.rename_dismissed("srv", "d", "c");
        assert!(panel.pending_rename.is_none());
        let kept = panel.dismissed.get(&("srv".into(), "c".into())).unwrap();
        assert!(kept.contains("p1") && kept.contains("p2"));
    }
}
