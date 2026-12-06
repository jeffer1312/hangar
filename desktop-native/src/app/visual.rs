//! Prints de antes e depois da página aberta no navegador da sessão: a seção Telas do painel Contexto, o cartão no fim
//! do turno da conversa, o interruptor geral das Configurações e a comparação (a cortina de `work_review::compare`).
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
/// Lado da miniatura decodificada: o dobro da maior caixa (92 px), nítida em tela com escala 2.
const THUMB_SIDE: u32 = 320;
/// Teto da imagem decodificada do diálogo, a mesma da cortina da revisão.
const FULL_SIDE: u32 = 4096;
/// Largura das miniaturas da seção Telas e do cartão da conversa, como no desenho.
// O painel do Contexto tem uns 270 px úteis: com 64 px por miniatura, o "x% mudou" cabe numa linha ao lado.
const SIDE_THUMB_W: f32 = 64.;
const CARD_THUMB_W: f32 = 64.;
/// Linha do fim da conversa com os pares de um turno sem mensagem do agente.
pub(super) const VISUAL_TAIL: &str = "__visual__";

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
    /// Lugar dos cartões na conversa e a (leitura, versão dos eventos, linhas) em que foi calculado.
    placed: Option<((u64, u64, usize), Placement)>,
    /// Interruptor geral da máquina ativa; `Ok(None)`: servidor sem a rota. A conexão diz de qual máquina ele é.
    global: Remote<Option<bool>>,
    global_connection: Option<u64>,
    global_saving: bool,
    global_error: Option<String>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { owner: None, read: Remote::default(), reads: 0, round: 0, images: MediaCache::with_budget(IMAGE_BUDGET), failed: HashMap::new(),
            toggling: false, toggle_error: None, saving_masks: false, mask_error: None, placed: None, global: Remote::default(),
            global_connection: None, global_saving: false, global_error: None }
    }
}

impl Panel {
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

    /// Recalcula onde vão os cartões quando a lista, os eventos ou as linhas mudaram; devolve os eventos cujo cartão mudou
    /// (a linha deles muda de altura).
    pub(in crate::app) fn place(&mut self, events: &[ChatEvent], items: &[Item], version: u64) -> Vec<usize> {
        let key = (self.reads, version, items.len());
        if self.placed.as_ref().is_some_and(|(placed, _)| *placed == key) { return Vec::new(); }
        let placement = match self.listing().filter(|l| !l.pairs.is_empty()) {
            Some(listing) => {
                let rows: HashSet<usize> = items.iter().filter_map(|item| match item { Item::Event(i) => Some(*i), _ => None }).collect();
                let roles: Vec<(Author, Option<f64>)> = events.iter().enumerate().map(|(i, e)| {
                    // A mensagem da fila ainda não chegou ao agente: não abre turno.
                    let role = if e.kind == "user_msg" && !e.queued() && !e.id.starts_with("pending") { Author::User }
                        else if e.kind == "assistant_msg" && rows.contains(&i) && !super::notice_line::is_notice_line(e) { Author::Agent }
                        else { Author::Other };
                    (role, e.ts)
                }).collect();
                let created: Vec<u64> = listing.pairs.iter().map(|p| p.created_at).collect();
                model::place(&roles, &created)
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

/// Miniatura de um print de `size` (largura, altura); sem a imagem, a caixa vazia. A novidade desenha a mesma.
pub(crate) fn thumb_view(image: Option<Arc<RenderImage>>, w: f32, (width, height): (u32, u32)) -> Div {
    let ratio = if width > 0 && height > 0 { (height as f32 / width as f32).clamp(0.3, 1.) } else { 0.625 };
    let h = (w * ratio).round();
    let frame = div().relative().flex_none().w(px(w)).h(px(h)).overflow_hidden().rounded(px(4.)).border_1().border_color(theme::border_strong()).bg(theme::inset());
    match image { Some(image) => frame.child(super::work_review::cover(image, w, h, 0.)), None => frame }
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

/// O cartão do fim do turno: o título com "abrir ›" e as linhas das telas.
pub(crate) fn card_frame(id: SharedString, title: String, rows: Vec<Stateful<Div>>) -> Stateful<Div> {
    let head = div().flex().items_center().gap(px(8.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
        .child(chrome::small_icon(IconName::Image, 14., theme::muted()))
        .child(div().flex_1().min_w_0().truncate().child(title.clone()))
        .child(div().flex_shrink_0().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(theme::muted())
            .child(format!("{} \u{203a}", tr_shared("visual_open", &[]))));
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

    /// Lê a lista uma vez ao abrir outra sessão; chamada ao abrir a conversa e no desenho do painel.
    pub(super) fn sync_visual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.visual_owner();
        if self.visual.owner == owner { return; }
        self.reset_visual(owner, window, cx);
        self.load_visual(window, cx);
    }

    /// A conversa fechou: as imagens e o lugar dos cartões eram dela.
    pub(super) fn visual_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.reset_visual(None, window, cx); }

    fn reset_visual(&mut self, owner: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        let panel = &mut self.visual;
        for image in panel.images.clear() { cx.drop_image(image, Some(window)); }
        panel.failed.clear();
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
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(api) = self.api_for(&server) else { return };
        let seq = self.visual.read.start();
        let round = self.visual.round;
        let request = async move {
            let value = api.read(&name, &["visual"], &[], 20).await?;
            serde_json::from_value::<Listing>(value).map_err(|_| Failure::local("invalid_response"))
        };
        run(&self.runtime, request, window, cx, move |this: &mut Hangar, result, window, cx| this.receive_visual(round, seq, result, window, cx));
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

    /// O interruptor da conversa: troca o estado efetivo; igual ao geral, volta a seguir o geral.
    fn toggle_visual_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.toggling { return; }
        let Some((server, name)) = self.visual.owner.clone() else { return };
        let Some(listing) = self.visual.listing() else { return };
        let choice = model::session_choice(listing.enabled, listing.global);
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
                Ok(listing) => {
                    let seq = this.visual.read.start();
                    this.install_visual(seq, Some(listing), window, cx);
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

    /// Abre a comparação nos pares `ids` (na ordem dada), começando no `at`.
    fn open_visual_compare(&mut self, ids: &[String], at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listing) = self.visual.listing() else { return };
        let pairs: Vec<compare::Pair> = ids.iter().filter_map(|id| listing.pairs.iter().find(|p| p.id == *id)).map(|p| compare::Pair {
            title: model::short_url(&p.url), before: p.id.clone(), after: p.id.clone(),
            size: (p.width > 0 && p.height > 0).then_some((p.width, p.height)), shot: Some(p.clone()),
        }).collect();
        let labels = (tr_shared("visual_before", &[]), tr_shared("visual_after", &[]));
        compare::open(compare::Images::Visual, pairs, at, labels, false, window, cx);
    }

    /// Painel Contexto › Repositório: "TELAS · N", o interruptor da conversa e os pares, do mais novo para o mais velho.
    /// `None` quando o servidor não tem a rota, enquanto a primeira leitura não chegou, ou sem sessão do dono.
    pub(super) fn render_visual_section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.sync_visual(window, cx);
        let value = self.visual.read.value.clone()?;
        let title = |count: Option<usize>| {
            let label = tr_shared("visual_section", &[]).to_uppercase();
            div().flex_1().min_w_0().truncate().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::faint())
                .child(match count { Some(n) => format!("{label} \u{b7} {n}"), None => label })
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
        let switch = div().flex_shrink_0().flex().items_center().gap(px(7.)).text_size(px(12.)).text_color(theme::muted())
            .child(tr_shared("visual_switch", &[]))
            .child(Switch::new("visual-session").checked(listing.enabled).disabled(toggling).tooltip(tr_shared("visual_switch_hint", &[]))
                .accessibility_label(tr_shared("visual_switch", &[]))
                .on_click(cx.listener(|this, _: &bool, window, cx| this.toggle_visual_session(window, cx))));
        let head = super::popup::anchor(div().relative().flex().items_center().gap_2(), crate::tour::anchors::VISUAL_SCREENS)
            .child(title(Some(listing.pairs.len()))).child(switch);
        let mut body = div().flex().flex_col().child(head);
        if let Some(error) = self.visual.toggle_error.clone() {
            body = body.child(div().id("visual-toggle-error").role(Role::Alert).mt(px(8.)).text_size(px(12.5)).text_color(theme::danger()).whitespace_normal().child(error));
        }
        if !listing.enabled {
            return Some(body.child(div().mt(px(10.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("visual_off", &[]))));
        }
        if listing.pairs.is_empty() {
            return Some(body.child(div().mt(px(10.)).text_size(px(12.5)).text_color(theme::faint()).whitespace_normal().child(tr_shared("visual_empty", &[]))));
        }
        let ids: Rc<Vec<String>> = Rc::new(listing.pairs.iter().map(|p| p.id.clone()).collect());
        for pair in &listing.pairs {
            for shot in [Shot::Before, Shot::After] { self.want_visual_image(pair, shot, false, window, cx); }
        }
        let rows = listing.pairs.iter().enumerate().map(|(n, pair)| {
            let (before, after) = (self.visual.image(pair, Shot::Before, false), self.visual.image(pair, Shot::After, false));
            let changed = changed_text(pair);
            let ids = ids.clone();
            div().id(SharedString::from(format!("visual-pair-{n}"))).mt(px(4.)).ml(px(-6.)).p(px(6.)).rounded(px(8.)).flex().items_center().gap(px(8.))
                .cursor_pointer().hover(|el| el.bg(theme::hover()))
                .role(Role::Button).aria_label(format!("{} \u{b7} {changed}", model::short_url(&pair.url)))
                .child(thumb(before, SIDE_THUMB_W, pair))
                .child(chrome::small_icon(IconName::ArrowRight, 12., theme::faint()))
                .child(thumb(after, SIDE_THUMB_W, pair))
                .child(div().ml(px(6.)).flex_1().min_w_0().flex().flex_col().gap(px(3.)).text_size(px(12.5))
                    .child(div().min_w_0().truncate().font_family(theme::MONO).child(model::url_path(&pair.url)))
                    .child(div().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).text_color(theme::warning()).child(changed)))
                .on_click(cx.listener(move |this, _, window, cx| this.open_visual_compare(&ids, n, window, cx)))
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
        let rows = pairs.iter().enumerate().map(|(n, pair)| {
            let (before, after) = (self.visual.image(pair, Shot::Before, false), self.visual.image(pair, Shot::After, false));
            let ids = ids.clone();
            card_row(SharedString::from(format!("visual-card-{key}-{n}")), thumb(before, CARD_THUMB_W, pair), thumb(after, CARD_THUMB_W, pair),
                model::short_url(&pair.url), changed_text(pair))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_visual_compare(&ids, n, window, cx);
                }))
        }).collect::<Vec<_>>();
        let all = ids.clone();
        Some(card_frame(SharedString::from(format!("visual-card-{key}")), title, rows)
            .on_click(cx.listener(move |this, _, window, cx| this.open_visual_compare(&all, 0, window, cx)))
            .into_any_element())
    }

    /// Configurações › Geral aberta: lê o interruptor geral da máquina ativa.
    pub(super) fn visual_settings_opened(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        if self.visual.global.loading && self.visual.global_connection == Some(connection) { return; }
        let seq = self.visual.global.start();
        (self.visual.global_connection, self.visual.global_error) = (Some(connection), None);
        let task = self.runtime.spawn(async move { api.server_read(&["visual", "settings"], &[], 15).await });
        cx.spawn(async move |this, cx| {
            // A tarefa que some é falha como outra, com aviso.
            let result = task.await.unwrap_or_else(|error| Err(Failure::local(error.to_string())));
            let _ = this.update(cx, |this: &mut Hangar, cx| {
                if this.visual.global_connection != Some(connection) { return; }
                let value = match result {
                    Ok(value) => value.get("enabled").and_then(Value::as_bool).map(Some).ok_or_else(|| tr("invalid_response")),
                    Err(error) if matches!(error.status, Some(403 | 404 | 405)) => Ok(None),
                    Err(error) => Err(Hangar::read_failure(&error)),
                };
                this.visual.global.finish(seq, value);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn set_visual_global(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visual.global_saving { return; }
        let Some(api) = self.api.clone() else { return };
        let connection = self.connection;
        (self.visual.global_saving, self.visual.global_error) = (true, None);
        let request = async move { api.server_send(reqwest::Method::PUT, &["visual", "settings"], Some(json!({"enabled": on})), 15).await };
        run(&self.runtime, request, window, cx, move |this: &mut Hangar, result, window, cx| {
            this.visual.global_saving = false;
            if this.connection != connection { return; }
            match result.map(|value| value.get("enabled").and_then(Value::as_bool)) {
                Ok(Some(on)) => {
                    this.visual.global.set(Ok(Some(on)));
                    // A conversa sem escolha própria segue o geral: o painel relê o estado efetivo.
                    if this.visual.owner.is_some() { this.load_visual(window, cx); }
                }
                Ok(None) => this.visual.global_error = Some(tr("invalid_response")),
                Err(error) => this.visual.global_error = Some(Self::read_failure(&error)),
            }
        });
        cx.notify();
    }

    /// A linha do interruptor geral, na caixa da conversa de Configurações › Geral; servidor sem a rota não mostra nada.
    pub(super) fn render_visual_setting(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.api.as_ref()?;
        let state = &self.visual.global;
        let on = match &state.value {
            Some(Ok(None)) => return None,
            Some(Ok(Some(on))) => Some(*on),
            _ => None,
        };
        let mut description = div().flex().flex_col().gap(px(4.)).child(tr_shared("visual_settings_hint", &[]));
        if let Some(Err(error)) = &state.value {
            description = description.child(div().id("visual-settings-read-error").role(Role::Alert).text_color(theme::warning()).child(error.clone()));
        }
        if let Some(error) = &self.visual.global_error {
            description = description.child(div().id("visual-settings-error").role(Role::Alert).text_color(theme::danger()).child(error.clone()));
        }
        let title = tr_shared("visual_settings_title", &[]);
        // Padrão ligado: até a leitura chegar a chave mostra ligado, sem deixar mexer.
        let toggle = Switch::new("visual-settings").checked(on.unwrap_or(true)).disabled(on.is_none() || self.visual.global_saving)
            .accessibility_label(title.clone())
            .on_click(cx.listener(|this, on: &bool, window, cx| this.set_visual_global(*on, window, cx)));
        Some(super::settings::setting_row(self.settings_ui.live, IconName::Image, title, description, true, toggle.into_any_element()))
    }
}
