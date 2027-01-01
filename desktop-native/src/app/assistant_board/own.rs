//! "Criar o meu": o diálogo que faz o personagem da pessoa, de uma imagem pronta ou desenhado pela IA na máquina dona, e o que a
//! folha Aparência guarda dele.
use super::super::*;
use super::agenda::trace;
use super::look::{CHARACTER_SIZE, read_body, release};
use super::Board;
use super::model::Change;
use crate::media::MediaState;
use gpui_kit::base::Button as Press;
use gpui_kit::component::dialog::DialogId;
use hangar_api::assistant::{CHARACTER_API, DRAWING_DESCRIPTION_MAX, Drawing, DrawingSource, DrawingState};
use hangar_assistant_look::{Character, Colors, ImageName, View as LookView};

const DRAWING: [&str; 3] = ["assistant", "look", "drawing"];
/// De quanto em quanto tempo se pergunta pelo desenho em andamento.
const EVERY: Duration = Duration::from_secs(2);
/// Começar e usar um desenho mexem em conta e arquivo na dona.
const START_TIMEOUT: u64 = 30;
/// O teto da dona para uma imagem: `MAX_IMAGE_BYTES` só vem com a parte de disco do crate.
const PICTURE_MAX_BYTES: u64 = 10 << 20;
const WIDTH: f32 = 372.;

/// O que o diálogo mostra. Os três últimos são o desenho da dona, pedido deste aparelho ou de outro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step { Pick, Photo, Describe, NoCodex, Drawing, Ready, Failed }

/// O passo que a pessoa abriu vale sobre o desenho da dona, que outro aparelho pode ter começado enquanto ela escreve.
fn step(drawing: &Drawing, chosen: Step) -> Step {
    if chosen != Step::Pick { return chosen; }
    match drawing.state { DrawingState::Idle => Step::Pick, DrawingState::Drawing => Step::Drawing, DrawingState::Ready => Step::Ready, DrawingState::Failed => Step::Failed }
}

/// O pedido de novo que o desenho pronto ou falho oferece. A foto já foi apagada, e é preciso escolher outra.
#[derive(Debug, PartialEq)]
enum Again { Photo, Describe(String) }

fn again(drawing: &Drawing) -> Option<Again> {
    match drawing.source? { DrawingSource::Photo => Some(Again::Photo), DrawingSource::Description => drawing.description.clone().map(Again::Describe) }
}

/// Por que o desenho falhou.
fn reason(drawing: &Drawing) -> String {
    drawing.error.as_ref().map_or_else(|| tr_shared("assistant_create_err_failed", &[]),
        |error| Hangar::assistant_failure(&Failure { code: Some(error.code.clone()), ..Failure::local(error.msg.clone()) }))
}

/// O texto que se manda; nenhum vazio ou acima do teto.
fn description(typed: &str) -> Option<String> {
    let text = typed.trim();
    (!text.is_empty() && text.chars().count() <= DRAWING_DESCRIPTION_MAX).then(|| text.to_owned())
}

/// Os bytes do arquivo escolhido e o tipo que eles têm, seja qual for o nome. O que a dona recusaria nem sai daqui.
fn read_picture(path: &std::path::Path) -> Result<(&'static str, Vec<u8>), Failure> {
    use image::ImageFormat::{Jpeg, Png, WebP};
    let refused = |code: &str| Failure { code: Some(code.into()), ..Failure::local(code) };
    let bytes = media::read_picture(path, PICTURE_MAX_BYTES)
        .map_err(|reason| if reason == "backdrop_too_big" { refused("look_image_too_large") } else { Failure::local(reason) })?;
    match media::sniff(&bytes) {
        Some(format @ (Png | Jpeg | WebP)) => Ok((format.to_mime_type(), bytes)),
        _ => Err(refused("look_image_unsupported")),
    }
}

/// A falha é de quem não teve resposta: o pedido pode ter entrado. A recusa feita aqui, antes do envio, tem código.
fn unanswered(error: &Failure) -> bool { error.status.is_none() && error.code.is_none() }

/// Manda com `rev` e, sem resposta, manda igual mais uma vez: a dona reconhece o repetido.
async fn send_surely<S>(rev: String, send: &impl Fn(String) -> S) -> Result<Value, Failure>
where S: Future<Output = Result<Value, Failure>> {
    let sent = send(rev.clone()).await;
    if sent.as_ref().is_err_and(unanswered) { send(rev).await } else { sent }
}

/// Manda com `rev`; se a aparência mudou em outro lugar nesse meio-tempo, lê a de agora e manda mais uma vez.
async fn with_fresh_rev<S, R>(rev: String, send: impl Fn(String) -> S, read: impl FnOnce() -> R) -> Result<Value, Failure>
where S: Future<Output = Result<Value, Failure>>, R: Future<Output = Result<String, Failure>> {
    let sent = send_surely(rev, &send).await;
    if !sent.as_ref().is_err_and(|error| error.code.as_deref() == Some("look_changed")) { return sent; }
    let rev = read().await?;
    send_surely(rev, &send).await
}

/// O passo que a pessoa abriu e o aviso embaixo dele, que o desenho da dona também muda.
struct Stage {
    /// Em `Pick`, vale o passo do desenho.
    chosen: Step,
    error: Option<String>,
    /// O último desenho lido. Vazio depois de uma recusa: a leitura que ela pede não apaga o motivo.
    last: Option<(DrawingState, Option<String>)>,
    /// O desenho de quando o último pedido saiu.
    before: Option<String>,
    /// Esse pedido ficou sem resposta e pode ter entrado.
    lost: bool,
}

impl Stage {
    fn new() -> Self { Self { chosen: Step::Pick, error: None, last: None, before: None, lost: false } }

    fn go(&mut self, step: Step) { (self.chosen, self.error, self.lost) = (step, None, false); }

    fn asking(&mut self, drawing: Option<String>) { (self.error, self.before, self.lost) = (None, drawing, false); }

    fn refused(&mut self, error: &Failure) {
        match error.code.as_deref() {
            Some("look_drawing_no_codex") => self.chosen = Step::NoCodex,
            // Outro aparelho já pediu um: é ele que aparece.
            Some("look_drawing_busy") => self.chosen = Step::Pick,
            _ => {}
        }
        self.lost = unanswered(error);
        (self.error, self.last) = (Some(Hangar::assistant_failure(error)), None);
    }

    fn arrived(&mut self, drawing: &Drawing) {
        let now = (drawing.state, drawing.id.clone());
        // O pedido sem resposta entrou: o desenho de agora já é o dele.
        if self.lost && now.1 != self.before { self.go(Step::Pick); }
        if self.last.as_ref().is_some_and(|last| *last != now) { self.error = None; }
        self.last = Some(now);
    }
}

/// A casa do fim da grade.
pub(super) enum Tile { New, Drawing, Ready(Option<Arc<RenderImage>>) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy { Choosing, Sending, Other }

/// O diálogo e o desenho da dona. Entidade própria: o diálogo é desenhado com o `Hangar` em atualização. Fica entre uma abertura e
/// outra, com o texto digitado, até a dona trocar.
pub(super) struct Creator {
    hangar: WeakEntity<Hangar>,
    runtime: Arc<Runtime>,
    owner: String,
    api: Api,
    window: AnyWindowHandle,
    dialog: Option<DialogId>,
    read: Remote<Drawing>,
    stage: Stage,
    /// O último passo desenhado: na troca o foco vai para o novo.
    seen: Option<Step>,
    busy: Option<Busy>,
    /// O desenho pronto, com o id dele.
    picture: Option<(String, MediaState)>,
    field: Entity<TextareaState>,
    focus: FocusHandle,
    /// As cores das peças, onde o desenho pronto aparece.
    colors: Option<Colors>,
    /// Largar a tarefa para de perguntar.
    _poll: Option<Task<()>>,
    _typed: Subscription,
}

impl Creator {
    fn new(hangar: WeakEntity<Hangar>, runtime: Arc<Runtime>, owner: String, api: Api, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder(tr_shared("assistant_create_describe_placeholder", &[])));
        let typed = cx.observe(&field, |_, _, cx| cx.notify());
        Self { hangar, runtime, owner, api, window: window.window_handle(), dialog: None, read: Remote::default(), stage: Stage::new(), seen: None, busy: None,
            picture: None, field, focus: cx.focus_handle(), colors: None, _poll: None, _typed: typed }
    }

    fn open(&mut self, chosen: Step, colors: Option<Colors>, window: &mut Window, cx: &mut Context<Self>) {
        // Com um pedido em curso, não há aviso: ele saiu quando o pedido foi feito.
        self.stage.go(chosen);
        (self.seen, self.colors) = (None, colors);
        let view = cx.entity();
        self.dialog = Some(window.open_dialog(cx, move |dialog, _, _| popup::dialog(dialog).w(px(WIDTH)).title(tr_shared("assistant_create_title", &[])).centered().close_button(false)
            .on_ok(enter_to_focused).child(view.clone())));
        self.reread(cx);
    }

    pub(super) fn close(&mut self, cx: &mut App) {
        let (Some(id), window) = (self.dialog.take(), self.window) else { return };
        cx.defer(move |cx| { let _ = cx.update_window(window, |_, window, cx| window.close_dialog_by_id(id, cx)); });
    }

    pub(super) fn tile(&self) -> Tile {
        match self.read.ok().map(|drawing| drawing.state) {
            Some(DrawingState::Drawing) => Tile::Drawing,
            Some(DrawingState::Ready) => Tile::Ready(match &self.picture { Some((_, MediaState::Image(image))) => Some(image.clone()), _ => None }),
            _ => Tile::New,
        }
    }

    // ------------------------------------------------------------------------------------------------- pedidos

    /// Lê o desenho da dona. Com ele já lido, a falha vai só ao diário.
    fn reread(&mut self, cx: &mut Context<Self>) {
        let (api, seq) = (self.api.clone(), self.read.start());
        run_no_window(&self.runtime, async move { api.server_read(&DRAWING, &[], TIMEOUT).await }, cx, move |this: &mut Self, result, cx| {
            let drawing = result.and_then(|value| read_body::<Drawing>("drawing", value));
            let failure = drawing.as_ref().err().map(trace).unwrap_or_default();
            match this.read.refresh(seq, drawing.map_err(|error| Hangar::assistant_failure(&error))) {
                Ok(false) => return,
                Ok(true) => if let Some(drawing) = this.read.ok() { this.stage.arrived(drawing); },
                Err(_) => crate::log_line(&format!("assistant: drawing not refreshed: {failure}")),
            }
            this.settled(cx);
        });
        cx.notify();
    }

    /// Depois de saber do desenho: volta a perguntar enquanto ele anda e busca a imagem do que ficou pronto.
    fn settled(&mut self, cx: &mut Context<Self>) {
        let (state, id) = self.read.ok().map_or((DrawingState::Idle, None), |drawing| (drawing.state, drawing.id.clone()));
        self._poll = (state == DrawingState::Drawing).then(|| cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EVERY).await;
            // Sem ninguém olhando, a próxima abertura lê.
            let _ = this.update(cx, |this, cx| if this.watched(cx) { this.reread(cx); });
        }));
        let ready = id.filter(|_| state == DrawingState::Ready);
        if self.picture.as_ref().map(|(id, _)| id) == ready.as_ref() { return; }
        if let Some((_, MediaState::Image(old))) = self.picture.take() { release(vec![old], cx); }
        if let Some(id) = ready { self.load_picture(id, cx); }
    }

    /// O desenho está à vista: no diálogo, mesmo com a folha encoberta, ou na casa da folha.
    fn watched(&self, cx: &mut Context<Self>) -> bool {
        let dialog = self.dialog.is_some_and(|id| cx.update_window(self.window, |_, window, cx| window.is_dialog_open(id, cx)).unwrap_or(false));
        dialog || self.hangar.upgrade().is_some_and(|hangar| hangar.read(cx).look_sheet_open())
    }

    fn load_picture(&mut self, id: String, cx: &mut Context<Self>) {
        self.picture = Some((id.clone(), MediaState::Loading));
        let (api, asked) = (self.api.clone(), id.clone());
        let request = async move {
            let bytes = api.server_bytes_query(&["assistant", "look", "drawing", "image"], &[("id", asked.as_str())], 30).await?;
            let image = tokio::task::spawn_blocking(move || media::decode(&bytes, CHARACTER_SIZE.0, CHARACTER_SIZE.1, None)).await;
            image.ok().flatten().ok_or_else(|| Failure::local("invalid_response"))
        };
        run_no_window(&self.runtime, request, cx, move |this: &mut Self, result, _| {
            let Some((_, picture)) = this.picture.as_mut().filter(|(kept, _)| *kept == id) else { return };
            *picture = result.map_or_else(|error| {
                crate::log_line(&format!("assistant: drawing picture not loaded: {}", trace(&error)));
                MediaState::Failed(Hangar::assistant_failure(&error))
            }, MediaState::Image);
        });
        cx.notify();
    }

    fn ask<F>(&mut self, busy: Busy, request: F, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static)
    where F: Future<Output = Result<Value, Failure>> + Send + 'static {
        if self.busy.is_some() { return; }
        self.busy = Some(busy);
        self.stage.asking(self.read.ok().and_then(|drawing| drawing.id.clone()));
        run_no_window(&self.runtime, request, cx, move |this: &mut Self, result, cx| {
            this.busy = None;
            match result { Ok(value) => then(this, value, cx), Err(error) => this.refused(&error, cx) }
        });
        cx.notify();
    }

    /// A resposta de um pedido sobre o desenho é mais nova que qualquer leitura a caminho.
    fn put(&mut self, value: Value, cx: &mut Context<Self>) {
        match read_body("drawing", value) {
            Ok(drawing) => {
                self.stage.go(Step::Pick);
                self.stage.arrived(&drawing);
                self.read.set(Ok(drawing));
                self.settled(cx);
            }
            Err(error) => self.refused(&error, cx),
        }
    }

    fn refused(&mut self, error: &Failure, cx: &mut Context<Self>) {
        self.stage.refused(error);
        // O pedido sem resposta pode ter entrado, e o recusado diz que o desenho daqui está velho.
        self.reread(cx);
        if error.status.is_none() || error.code.as_deref() == Some("look_changed") { let _ = self.hangar.update(cx, |hangar, cx| hangar.reload_look(cx)); }
    }

    fn draw(&mut self, text: String, cx: &mut Context<Self>) {
        let api = self.api.clone();
        self.ask(Busy::Sending, async move { api.server_send(reqwest::Method::POST, &DRAWING, Some(json!({ "description": text })), START_TIMEOUT).await }, cx, Self::put);
    }

    /// Cancela o que desenha ou descarta o que terminou. Vai com o id: outro aparelho pode já ter começado um novo.
    fn discard(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.read.ok().and_then(|drawing| drawing.id.clone()) else { return };
        let api = self.api.clone();
        self.ask(Busy::Other, async move { api.server_send_query(reqwest::Method::DELETE, &DRAWING, &[("id", id.as_str())], None, TIMEOUT).await }, cx, Self::put);
    }

    fn use_drawing(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.read.ok().and_then(|drawing| drawing.id.clone()) else { return };
        let Some(rev) = self.hangar.upgrade().map(|hangar| hangar.read(cx).assistant.board.rev()) else { return };
        let rev = match rev {
            Ok(rev) => rev,
            Err(reason) => {
                self.stage.error = Some(reason);
                let _ = self.hangar.update(cx, |hangar, cx| hangar.reload_look(cx));
                return cx.notify();
            }
        };
        let (api, reader) = (self.api.clone(), self.api.clone());
        let send = move |rev: String| {
            let (api, body) = (api.clone(), json!({ "id": id, "rev": rev }));
            async move { api.server_send(reqwest::Method::POST, &["assistant", "look", "drawing", "use"], Some(body), START_TIMEOUT).await }
        };
        let read = move || async move { read_body::<LookView>("look", reader.server_read(&["assistant", "look"], &[], TIMEOUT).await?).map(|view| view.rev) };
        let request = with_fresh_rev(rev, send, read);
        self.ask(Busy::Other, request, cx, |this, value, cx| match read_body::<LookView>("look", value) {
            Ok(view) => {
                let owner = this.owner.clone();
                let _ = this.hangar.update(cx, |hangar, cx| hangar.drawing_used(&owner, view, cx));
                this.close(cx);
                this.reread(cx);
            }
            Err(error) => this.refused(&error, cx),
        });
    }

    /// Escolhe um arquivo. `photo`: a IA desenha a partir dele; senão, ele já é o personagem.
    fn pick_file(&mut self, photo: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() { return; }
        (self.busy, self.stage.error) = (Some(Busy::Choosing), None);
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            let picked = prompt.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match picked {
                    Ok(Ok(Some(mut paths))) if !paths.is_empty() => this.send_file(paths.swap_remove(0), photo, cx),
                    Ok(Ok(_)) => {}
                    _ => this.stage.error = Some(tr("picker_failed")),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn send_file(&mut self, path: PathBuf, photo: bool, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let request = async move {
            let (mime, bytes) = tokio::task::spawn_blocking(move || read_picture(&path)).await.unwrap_or_else(|_| Err(Failure::local("backdrop_invalid")))?;
            let route = if photo { DRAWING } else { ["assistant", "look", "characters"] };
            api.server_upload_as(&route, &[], mime, bytes).await
        };
        self.ask(Busy::Sending, request, cx, move |this, value, cx| {
            if photo { return this.put(value, cx); }
            let Some(image) = value["file"].as_str().and_then(ImageName::parse) else { return this.refused(&Failure::local("invalid_response"), cx) };
            let owner = this.owner.clone();
            let _ = this.hangar.update(cx, |hangar, cx| hangar.wear_own(&owner, image, cx));
            this.close(cx);
        });
    }

    // ------------------------------------------------------------------------------------------------- desenho

    fn go(&mut self, step: Step, cx: &mut Context<Self>) {
        self.stage.go(step);
        cx.notify();
    }

    fn render_step(&self, step: Step, drawing: &Drawing, cx: &mut Context<Self>) -> Div {
        let off = self.busy.is_some();
        let sending = self.busy == Some(Busy::Sending);
        let body = div().flex().flex_col().gap(px(14.));
        let note = |key: &str| chrome::alert_description(tr_shared(key, &[]));
        let ends = || div().flex().flex_wrap().items_center().justify_end().gap(px(8.));
        let back = |cx: &mut Context<Self>| Button::new("assistant-create-back").ghost().label(tr_shared("comum_voltar", &[])).disabled(off)
            .on_click(cx.listener(|this, _, _, cx| this.go(Step::Pick, cx)));
        let codex = |cx: &mut Context<Self>| Button::new("assistant-create-codex").primary().label(tr_shared("assistant_create_connect_codex", &[])).disabled(off)
            .on_click(cx.listener(|this, _, window, cx| {
                this.dialog = None;
                window.close_dialog(cx);
                // Trocar de máquina larga a dona, e com ela este diálogo: só depois do clique.
                let hangar = this.hangar.clone();
                window.defer(cx, move |window, cx| { let _ = hangar.update(cx, |hangar, cx| hangar.open_assistant_settings(super::super::super::settings::Page::Accounts, window, cx)); });
            }));
        // Sem conta do Codex, desenhar de novo só falharia outra vez.
        let redo = |cx: &mut Context<Self>| if drawing.available {
            again(drawing).map(|again| Button::new("assistant-create-again").outline().disabled(off)
                .label(tr_shared(if again == Again::Photo { "assistant_create_pick_other" } else { "assistant_create_again" }, &[]))
                .on_click(cx.listener(move |this, _, _, cx| match &again { Again::Photo => this.go(Step::Photo, cx), Again::Describe(text) => this.draw(text.clone(), cx) })))
        } else { Some(codex(cx)) };
        let discard = |cx: &mut Context<Self>| Button::new("assistant-create-discard").ghost().label(tr_shared("assistant_create_discard", &[])).disabled(off)
            .on_click(cx.listener(|this, _, _, cx| this.discard(cx)));
        match step {
            Step::Pick => {
                let draws = |step: Step| if drawing.available { step } else { Step::NoCodex };
                let (photo, describe) = (draws(Step::Photo), draws(Step::Describe));
                body.gap(px(8.))
                    .child(pick_row("assistant-create-photo", IconName::Camera, "assistant_create_photo", "assistant_create_photo_hint", off).on_click(cx.listener(move |this, _, _, cx| this.go(photo, cx))))
                    .child(pick_row("assistant-create-image", IconName::Image, "assistant_create_image", "assistant_create_image_hint", off).on_click(cx.listener(|this, _, _, cx| this.pick_file(false, cx))))
                    .child(pick_row("assistant-create-describe", IconName::PenLine, "assistant_create_describe", "assistant_create_describe_hint", off).on_click(cx.listener(move |this, _, _, cx| this.go(describe, cx))))
            }
            Step::Photo => body.child(note("assistant_create_photo_notice")).child(ends().child(back(cx))
                .child(Button::new("assistant-create-pick-photo").primary().label(tr_shared("assistant_create_pick_photo", &[])).loading(sending).disabled(off)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_file(true, cx))))),
            Step::Describe => {
                let typed = self.field.read(cx).value();
                let (count, text) = (typed.trim().chars().count(), description(&typed));
                let over = count > DRAWING_DESCRIPTION_MAX;
                let label = tr_shared("assistant_create_describe_field", &[]);
                let field = div().w_full().px(px(10.)).py(px(8.)).rounded(px(10.)).border_1().border_color(if over { theme::warning() } else { theme::border_strong() })
                    .bg(theme::inset()).text_size(px(14.)).text_color(theme::text()).child(Textarea::new(&self.field).appearance(false).disabled(off).aria_label(label.clone()));
                let count = div().text_size(px(12.5)).text_color(if over { theme::warning_text() } else { theme::muted() }).font_features(chrome::tabular())
                    .child(tr_shared("assistant_page_count", &[("count", &count.to_string()), ("max", &DRAWING_DESCRIPTION_MAX.to_string())]));
                body.child(div().flex().flex_col().gap(px(7.))
                        .child(div().flex().items_baseline().justify_between().gap(px(10.)).child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(label)).child(count)).child(field))
                    .child(note("assistant_create_describe_notice"))
                    .child(ends().child(back(cx)).child(Button::new("assistant-create-draw").primary().label(tr_shared("assistant_create_draw", &[])).loading(sending).disabled(off || text.is_none())
                        .on_click(cx.listener(|this, _, _, cx| if let Some(text) = description(&this.field.read(cx).value()) { this.draw(text, cx); }))))
            }
            Step::NoCodex => body.child(note("assistant_create_no_codex")).child(ends().child(back(cx)).child(codex(cx))),
            Step::Drawing => body.child(div().id("assistant-create-drawing").role(Role::Status).py(px(18.)).flex().flex_col().items_center().gap(px(10.))
                    .child(chrome::Spinner::new("assistant-create-spinner", IconName::LoaderCircle, px(30.), theme::accent()))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr_shared("assistant_create_drawing", &[])))
                    .child(note("assistant_create_drawing_hint").text_center()))
                .child(ends()
                    .child(Button::new("assistant-create-cancel").ghost().label(tr("cancel")).disabled(off).on_click(cx.listener(|this, _, _, cx| this.discard(cx))))
                    .child(Button::new("assistant-create-close").outline().label(tr("close")).on_click(cx.listener(|this, _, _, cx| this.close(cx))))),
            Step::Ready => body.child(div().id("assistant-create-ready").role(Role::Status).text_size(px(14.)).text_color(theme::muted()).child(tr_shared("assistant_create_ready", &[])))
                .child(self.render_picture(cx))
                .child(Button::new("assistant-create-use").primary().w_full().label(tr_shared("assistant_create_use", &[])).loading(self.busy == Some(Busy::Other)).disabled(off)
                    .on_click(cx.listener(|this, _, _, cx| this.use_drawing(cx))))
                .child(ends().justify_between().child(discard(cx)).children(redo(cx))),
            Step::Failed => body.child(div().id("assistant-create-failed").role(Role::Alert).text_size(px(14.)).text_color(theme::text()).whitespace_normal()
                    .child(reason(drawing)))
                .child(ends().child(discard(cx)).children(redo(cx))),
        }
    }

    /// O desenho pronto sobre o fundo das peças, onde ele vai ficar.
    fn render_picture(&self, cx: &mut Context<Self>) -> AnyElement {
        let draw = || div().w_full().h(px(290.)).p(px(14.)).rounded(px(14.)).border_1().border_color(theme::border()).bg(theme::surface()).text_color(theme::text())
            .flex().flex_col().items_center().justify_center().gap(px(10.));
        // O botão do kit é nas cores do app: o aviso da falha também.
        let failed = matches!(self.picture, Some((_, MediaState::Failed(_))));
        let room = match &self.colors { Some(colors) if !failed => theme::with_page(colors, draw), _ => draw() };
        match &self.picture {
            Some((_, MediaState::Image(image))) => room.id("assistant-create-picture").role(Role::Image).aria_label(tr_shared("assistant_create_ready_alt", &[]))
                .child(img(image.clone()).size_full().object_fit(ObjectFit::Contain)).into_any_element(),
            Some((id, MediaState::Failed(reason))) => {
                let id = id.clone();
                room.child(div().id("assistant-create-picture-failed").role(Role::Alert).text_size(px(13.5)).text_center().whitespace_normal().child(reason.clone()))
                    .child(Button::new("assistant-create-picture-retry").small().outline().label(tr("retry")).on_click(cx.listener(move |this, _, _, cx| this.load_picture(id.clone(), cx)))).into_any_element()
            }
            _ => room.child(chrome::Spinner::new("assistant-create-picture-loading", IconName::LoaderCircle, px(22.), theme::muted())).into_any_element(),
        }
    }
}

/// Uma das três formas de criar: o ícone na cor do app, o nome e o que ela faz.
fn pick_row(id: &'static str, icon: IconName, title: &str, hint: &str, off: bool) -> Press {
    let title = tr_shared(title, &[]);
    Press::new(id).w_full().px(px(15.)).py(px(11.)).flex().items_center().gap(px(13.)).rounded(px(12.)).border_1().border_color(theme::border()).bg(theme::hover()).text_left()
        .opacity(if off { 0.5 } else { 1. }).cursor_pointer().disabled(off).accessibility_label(title.clone())
        .hover(|s| s.border_color(theme::border_strong())).focus_visible(|s| s.border_color(theme::accent()))
        .child(chrome::small_icon(icon, 21., theme::accent()))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
            .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared(hint, &[]))))
}

impl Render for Creator {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.read.ok().map(|drawing| step(drawing, self.stage.chosen));
        if step.is_some() && self.seen != step {
            self.seen = step;
            // O botão tocado saiu da tela: sem outro foco, o teclado ficaria fora do diálogo.
            let (focus, field) = (self.focus.clone(), (step == Some(Step::Describe)).then(|| self.field.clone()));
            window.defer(cx, move |window, cx| match field { Some(field) => field.update(cx, |field, cx| field.focus(window, cx)), None => focus.focus(window, cx) });
        }
        let body = match (self.read.ok(), step) {
            (Some(drawing), Some(step)) => self.render_step(step, drawing, cx),
            _ => match self.read.failed() {
                Some(reason) => div().flex().flex_col().items_start().gap(px(10.))
                    .child(div().id("assistant-create-unread").role(Role::Alert).text_size(px(14.)).whitespace_normal().child(reason))
                    .child(Button::new("assistant-create-reread").small().outline().label(tr("retry")).on_click(cx.listener(|this, _, _, cx| this.reread(cx)))),
                None => div().text_size(px(14.)).text_color(theme::muted()).child(tr("loading")),
            },
        };
        let shown = motion::enter(SharedString::from(format!("assistant-create-{step:?}")), motion::BOARD_SHEET, window, cx);
        let sending = (self.busy == Some(Busy::Sending)).then(|| div().id("assistant-create-sending").role(Role::Status).flex().items_center().gap(px(8.)).text_size(px(13.)).text_color(theme::muted())
            .child(chrome::Spinner::new("assistant-create-sending-spinner", IconName::LoaderCircle, px(14.), theme::muted())).child(tr_shared("assistant_create_sending", &[])));
        // Sem conta do Codex, o passo já diz isso.
        let error = self.stage.error.clone().filter(|_| step != Some(Step::NoCodex)).map(|error| div().id("assistant-create-error").role(Role::Alert)
            .text_size(px(13.)).text_color(theme::warning_text()).whitespace_normal().child(error));
        div().id("assistant-create").track_focus(&self.focus).flex().flex_col().gap(px(12.)).text_color(theme::text())
            .child(div().relative().opacity(shown).top(px(10. * (1. - shown))).child(body)).children(sending).children(error)
    }
}

/// O personagem da pessoa que acabou de entrar em uso pelo diálogo e, lida a aparência com ele, o Desfazer dessa mudança.
pub(super) struct Made { character: Character, undo: Option<String> }

impl Made {
    /// A primeira aparência com ele traz o Desfazer da troca; as seguintes, o de mudanças mais novas.
    pub(super) fn arrived(&mut self, view: &LookView) {
        if self.undo.is_none() && view.look.character == self.character { self.undo.clone_from(&view.undo); }
    }

    pub(super) fn undo(&self) -> Option<&str> { self.undo.as_deref() }
}

impl Board {
    /// A versão da aparência lida, que toda mudança leva; sem ela, por que não dá para mudar.
    fn rev(&self) -> Result<String, String> {
        let unread = || tr_shared("assistant_look_unread", &[("reason", self.read_error.as_deref().unwrap_or_default())]).trim_end().to_owned();
        self.view.as_ref().map(|view| view.rev.clone()).ok_or_else(unread)
    }

    /// O aviso de que um personagem não foi apagado só vale enquanto é ele que está na tela.
    pub(super) fn forget_erase_failure(&mut self) { if !self.erase.loading { self.erase.reset(); } }

    /// Por que o personagem em uso não foi apagado. A falha que chega depois da troca é de outro, e não aparece.
    pub(super) fn erase_failure(&self, worn: &Character) -> Option<String> { self.erase.failed().filter(|_| self.erasing == worn.image()) }
}

impl Hangar {
    /// A dona guarda personagens da pessoa e os desenha.
    pub(super) fn makes_characters(&self) -> bool { self.assistant_owner().and_then(|m| m.api_level).is_some_and(|level| level >= CHARACTER_API) }

    pub(super) fn look_sheet_open(&self) -> bool { self.assistant.board.sheet && self.assistant_board_shown() }

    /// A página do Assistente saiu da tela: o "Criar o meu" aberto sobre ela sai junto.
    pub(in crate::app) fn close_creator(&self, cx: &mut App) {
        if let Some((creator, _)) = &self.assistant.board.creator { creator.update(cx, |creator, cx| creator.close(cx)); }
    }

    fn creator(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Creator>> {
        if !self.makes_characters() { return None; }
        let (owner, api) = (self.assistant.owner.clone()?, self.assistant_api()?);
        if let Some((creator, _)) = &self.assistant.board.creator {
            creator.update(cx, |creator, _| creator.api = api);
            return Some(creator.clone());
        }
        let (hangar, runtime) = (cx.entity().downgrade(), self.runtime.clone());
        let creator = cx.new(|cx| Creator::new(hangar, runtime, owner, api, window, cx));
        // A casa do fim da grade diz em que pé está o desenho, e a página é guardada.
        let moves = cx.observe(&creator, |this, _, cx| this.redraw(panes::Area::Assistant, cx));
        self.assistant.board.creator = Some((creator.clone(), moves));
        Some(creator)
    }

    /// A folha abriu: lê o desenho da dona.
    pub(super) fn read_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant.board.made = None;
        self.assistant.board.forget_erase_failure();
        if let Some(creator) = self.creator(window, cx) { creator.update(cx, |creator, cx| creator.reread(cx)); }
    }

    pub(super) fn open_creator(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let colors = self.board_paint();
        if let Some(creator) = self.creator(window, cx) { creator.update(cx, |creator, cx| creator.open(step, colors, window, cx)); }
    }

    /// A imagem mandada vira o personagem, pela fila da aparência.
    fn wear_own(&mut self, owner: &str, image: ImageName, cx: &mut Context<Self>) {
        if self.assistant.owner.as_deref() != Some(owner) { return; }
        let (board, character) = (&mut self.assistant.board, Character::own(&image));
        board.made = Some(Made { character: character.clone(), undo: None });
        // A lista da dona só vem com a resposta da gravação.
        if let Some(view) = board.view.as_mut().filter(|view| !view.own_characters.contains(&image)) { view.own_characters.push(image); }
        self.change_look(Change::Character(character), cx);
    }

    fn drawing_used(&mut self, owner: &str, view: LookView, cx: &mut Context<Self>) {
        if self.assistant.owner.as_deref() != Some(owner) { return; }
        self.assistant.board.made = Some(Made { character: view.look.character.clone(), undo: None });
        self.take_look(view, cx);
        cx.notify();
    }

    pub(super) fn ask_delete_character(&mut self, image: ImageName, window: &mut Window, cx: &mut Context<Self>) {
        let hangar = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr_shared("assistant_create_delete_title", &[]), tr_shared("assistant_create_delete_body", &[]), tr_shared("assistant_create_delete_confirm", &[]),
            ButtonVariant::Danger, move |_, cx| { let _ = hangar.update(cx, |this, cx| this.delete_character(&image, cx)); true });
    }

    fn delete_character(&mut self, image: &ImageName, cx: &mut Context<Self>) {
        let (Some(owner), Some(api)) = (self.assistant.owner.clone(), self.assistant_api()) else { return };
        self.assistant.board.erasing = Some(image.clone());
        let (seq, name) = (self.assistant.board.erase.start(), image.as_str().to_owned());
        let request = async move { api.server_send(reqwest::Method::DELETE, &["assistant", "look", "images", &name], None, TIMEOUT).await };
        run_no_window(&self.runtime, request, cx, move |this: &mut Self, result, cx| {
            if this.assistant.owner.as_deref() != Some(owner.as_str()) { return; }
            match result.and_then(|value| read_body::<LookView>("look", value)) {
                Ok(view) => {
                    this.assistant.board.erase.finish(seq, Ok(()));
                    this.take_look(view, cx);
                }
                Err(error) => {
                    this.assistant.board.erase.finish(seq, Err(Self::assistant_failure(&error)));
                    this.reload_look(cx);
                }
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Again, Api, Board, Character, Creator, DRAWING_DESCRIPTION_MAX, Drawing, Failure, Hangar, LookView, Made, PICTURE_MAX_BYTES, Stage, Step, again, description, read_picture, reason, step,
        tr_shared, with_fresh_rev};
    use gpui_kit::{AppContext as _, Context, IntoElement, Render, WeakEntity, Window, component::WindowExt as _, div};
    use hangar_assistant_look::{ImageName, Look};
    use serde_json::{Value, json};
    use std::{cell::RefCell, sync::Arc};

    fn drawing(state: &str, more: Value) -> Drawing {
        let mut body = json!({ "state": state, "id": null, "source": null, "description": null, "error": null, "available": true });
        body.as_object_mut().expect("objeto").extend(more.as_object().expect("objeto").clone());
        serde_json::from_value(body).expect("desenho válido")
    }

    #[test]
    fn the_drawing_of_the_machine_opens_its_own_step() {
        assert_eq!(step(&drawing("idle", json!({})), Step::Pick), Step::Pick);
        for (state, at) in [("drawing", Step::Drawing), ("ready", Step::Ready), ("failed", Step::Failed)] {
            let drawing = drawing(state, json!({ "id": "d1" }));
            assert_eq!(step(&drawing, Step::Pick), at);
            assert_eq!(step(&drawing, Step::Describe), Step::Describe, "quem está escrevendo não sai do campo");
        }
    }

    #[test]
    fn drawing_again_repeats_the_description_and_asks_for_another_photo() {
        let described = drawing("ready", json!({ "id": "d1", "source": "description", "description": "Um gato de astronauta" }));
        assert_eq!(again(&described), Some(Again::Describe("Um gato de astronauta".into())));
        assert_eq!(again(&drawing("failed", json!({ "source": "photo" }))), Some(Again::Photo));
        assert_eq!(again(&drawing("failed", json!({}))), None);
    }

    #[test]
    fn a_failed_drawing_says_why() {
        let reason = |code: &str| reason(&drawing("failed", json!({ "error": { "code": code, "msg": "sem espaço" } })));
        assert_eq!(reason("look_drawing_limit"), tr_shared("assistant_create_err_limit", &[]));
        assert_eq!(reason("look_drawing_refused"), tr_shared("assistant_create_err_refused", &[]));
        assert!(reason("look_drawing_failed").ends_with("sem espaço"), "o que a máquina disse também aparece");
    }

    #[test]
    fn only_a_description_that_fits_is_sent() {
        assert_eq!(description("  Um gato  ").as_deref(), Some("Um gato"));
        assert_eq!(description(" \n "), None);
        assert!(description(&"é".repeat(DRAWING_DESCRIPTION_MAX)).is_some());
        assert!(description(&"é".repeat(DRAWING_DESCRIPTION_MAX + 1)).is_none());
    }

    #[test]
    fn a_picture_is_known_by_its_bytes() {
        let folder = tempfile::tempdir().expect("pasta temporária");
        let path = folder.path().join("foto.txt");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n").expect("arquivo");
        assert_eq!(read_picture(&path).expect("imagem").0, "image/png");
        std::fs::write(&path, b"oi").expect("arquivo");
        let code = || read_picture(&path).expect_err("recusada").code;
        assert_eq!(code().as_deref(), Some("look_image_unsupported"));
        std::fs::write(&path, b"GIF89a").expect("arquivo");
        assert_eq!(code().as_deref(), Some("look_image_unsupported"), "abre aqui, mas não na dona");
        std::fs::File::create(&path).and_then(|file| file.set_len(PICTURE_MAX_BYTES + 1)).expect("arquivo");
        assert_eq!(code().as_deref(), Some("look_image_too_large"));
        assert_eq!(read_picture(&folder.path().join("outra.png")).expect_err("sumiu").detail, "backdrop_missing");
    }

    #[test]
    fn a_refused_picture_says_what_the_machine_takes() {
        for code in ["look_image_unsupported", "look_image_too_large", "look_image_dimensions"] {
            let said = Hangar::assistant_failure(&Failure { code: Some(code.into()), ..Failure::local("x") });
            assert_eq!(said, tr_shared(&format!("assistant_{code}"), &[]));
        }
    }

    #[test]
    fn the_warning_leaves_when_the_drawing_moves_on_or_the_dialog_opens_again() {
        let mut stage = Stage::new();
        stage.arrived(&drawing("drawing", json!({ "id": "d1" })));
        stage.asking(Some("d1".into()));
        stage.refused(&Failure { status: Some(503), ..Failure::local("fora do ar") });
        stage.arrived(&drawing("drawing", json!({ "id": "d1" })));
        assert!(stage.error.is_some(), "a leitura que a recusa pediu não apaga o motivo");
        stage.arrived(&drawing("ready", json!({ "id": "d1" })));
        assert_eq!(stage.error, None);
        stage.refused(&Failure { status: Some(503), ..Failure::local("fora do ar") });
        stage.go(Step::Pick);
        assert_eq!(stage.error, None);
    }

    #[test]
    fn a_request_without_an_answer_that_went_in_shows_its_drawing() {
        let lost = Failure::local("network_error");
        let mut stage = Stage::new();
        stage.go(Step::Describe);
        stage.asking(Some("d1".into()));
        stage.refused(&lost);
        stage.arrived(&drawing("failed", json!({ "id": "d1" })));
        assert!(stage.chosen == Step::Describe && stage.error.is_some(), "o de antes: o pedido não entrou");
        stage.arrived(&drawing("drawing", json!({ "id": "d2" })));
        assert_eq!((stage.chosen, stage.error.as_deref()), (Step::Pick, None));
        // Recusado com resposta, o desenho novo é de outro aparelho: quem escreve fica no campo.
        stage.go(Step::Describe);
        stage.asking(Some("d2".into()));
        stage.refused(&Failure { status: Some(503), ..lost });
        stage.arrived(&drawing("drawing", json!({ "id": "d3" })));
        assert_eq!(stage.chosen, Step::Describe);
    }

    #[tokio::test]
    async fn a_look_changed_elsewhere_is_read_again_once() {
        let changed = || Failure { status: Some(409), code: Some("look_changed".into()), ..Failure::local("mudou") };
        let sent = RefCell::new(Vec::new());
        let send = |good: &'static str| {
            let sent = &sent;
            move |rev: String| {
                let answer = if rev == good { Ok(json!({ "rev": rev })) } else { Err(changed()) };
                sent.borrow_mut().push(rev);
                async move { answer }
            }
        };
        assert!(with_fresh_rev("r1".into(), send("r2"), || async { Ok("r2".to_owned()) }).await.is_ok());
        assert_eq!(sent.take(), ["r1", "r2"]);
        let refused = with_fresh_rev("r1".into(), send("r9"), || async { Ok("r2".to_owned()) }).await.expect_err("mudou de novo");
        assert_eq!((refused.code.as_deref(), sent.take().len()), (Some("look_changed"), 2), "uma repetição só");
        let unread = with_fresh_rev("r1".into(), send("r2"), || async { Err(Failure::local("network_error")) }).await.expect_err("sem a versão nova");
        assert_eq!((unread.detail.as_str(), sent.take().len()), ("network_error", 1));
    }

    #[tokio::test]
    async fn using_a_drawing_without_an_answer_is_sent_again_once() {
        let sent = RefCell::new(Vec::new());
        let send = |answers: Vec<Result<Value, Failure>>| {
            let (sent, answers) = (&sent, RefCell::new(answers.into_iter()));
            move |rev: String| {
                sent.borrow_mut().push(rev);
                let answer = answers.borrow_mut().next().expect("pedido a mais");
                async move { answer }
            }
        };
        let lost = || Err(Failure::local("network_error"));
        let changed = || Err(Failure { status: Some(409), code: Some("look_changed".into()), ..Failure::local("mudou") });
        let read = || async { Ok("r2".to_owned()) };
        assert!(with_fresh_rev("r1".into(), send(vec![lost(), Ok(json!({}))]), read).await.is_ok());
        assert_eq!(sent.take(), ["r1", "r1"], "o mesmo pedido");
        let error = with_fresh_rev("r1".into(), send(vec![lost(), lost()]), read).await.expect_err("sem resposta de novo");
        assert_eq!((error.detail.as_str(), sent.take().len()), ("network_error", 2));
        assert!(with_fresh_rev("r1".into(), send(vec![lost(), changed(), Ok(json!({}))]), read).await.is_ok());
        assert_eq!(sent.take(), ["r1", "r1", "r2"]);
        let gone = Err(Failure { status: Some(404), code: Some("look_drawing_gone".into()), ..Failure::local("sumiu") });
        assert!(with_fresh_rev("r1".into(), send(vec![gone]), read).await.is_err(), "a recusa com resposta não se repete");
    }

    #[test]
    fn a_failed_delete_is_told_only_with_that_character_on() {
        let image = |name: &str| ImageName::parse(name).expect("nome válido");
        let mut board = Board { erasing: Some(image("gato.png")), ..Board::default() };
        let seq = board.erase.start();
        assert!(board.erase.finish(seq, Err("sem resposta".into())));
        assert_eq!(board.erase_failure(&Character::own(&image("gato.png"))).as_deref(), Some("sem resposta"));
        assert_eq!(board.erase_failure(&Character::own(&image("cachorro.png"))), None);
        assert_eq!(board.erase_failure(&Character::default()), None, "o pronto não é da pessoa");
    }

    #[test]
    fn a_change_without_the_look_read_says_why() {
        let mut board = Board::default();
        assert!(!board.rev().expect_err("nada lido").is_empty());
        board.read_error = Some("A máquina não respondeu.".into());
        assert!(board.rev().expect_err("leitura falha").ends_with("A máquina não respondeu."));
    }

    #[test]
    fn a_failed_delete_is_forgotten_but_not_the_one_under_way() {
        let mut board = Board::default();
        let seq = board.erase.start();
        board.forget_erase_failure();
        assert!(board.erase.loading && board.erase.finish(seq, Err("sem resposta".into())), "a resposta ainda vale");
        assert!(board.erase.failed().is_some());
        board.forget_erase_failure();
        assert_eq!(board.erase.failed(), None);
    }

    #[::gpui::test]
    fn the_drawing_is_watched_while_the_dialog_is_open(cx: &mut gpui::TestAppContext) {
        struct Host;
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
        }
        cx.update(|cx| { gpui_kit::init(cx); cx.set_reduce_motion(true); });
        let (_, cx) = cx.add_window_view(|window, cx| { let view = cx.new(|_| Host); gpui_kit::component::Root::new(view, window, cx) });
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("runtime"));
        let api = Api::new("http://127.0.0.1:1", "senha").expect("endereço válido");
        // Sem o `Hangar`, a folha não está à vista: só o diálogo conta.
        let creator = cx.update(|window, cx| cx.new(|cx| Creator::new(WeakEntity::new_invalid(), runtime, "casa".into(), api, window, cx)));
        assert!(!creator.update(cx, |creator, cx| creator.watched(cx)));
        let dialog = cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog));
        creator.update(cx, |creator, _| creator.dialog = Some(dialog));
        assert!(creator.update(cx, |creator, cx| creator.watched(cx)));
        creator.update(cx, |creator, cx| creator.close(cx));
        assert!(!creator.update(cx, |creator, cx| creator.watched(cx)));
    }

    #[test]
    fn the_undo_is_the_one_of_the_change_that_put_the_character_on() {
        let character = Character::own(&ImageName::parse("character-0123456789abcdef.png").expect("nome válido"));
        let view = |character: &Character, undo: &str| LookView { look: Look { character: character.clone(), ..Look::default() }, rev: undo.into(), error: None,
            characters: Vec::new(), images: Vec::new(), own_characters: Vec::new(), undo: Some(undo.into()) };
        let mut made = Made { character: character.clone(), undo: None };
        made.arrived(&view(&Character::default(), "u1"));
        assert_eq!(made.undo(), None, "ainda a de antes");
        made.arrived(&view(&character, "u2"));
        made.arrived(&view(&character, "u3"));
        assert_eq!(made.undo(), Some("u2"), "a cor trocada depois não é dele");
    }
}
