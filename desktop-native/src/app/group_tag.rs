//! Etiqueta do grupo (texto curto e cor), gravada no grupo pela máquina dona e vista em todas as máquinas: o diálogo do ⋯
//! e do clique direito no cabeçalho do bloco. Lê o que está gravado pelo grupo da sessão e grava pela rota dela, que leva
//! até a dona.
use super::*;
use super::device::Remote;
use super::sidebar::Target;
use crate::api::dto::GroupTag;
use crate::api::{group_tag_body, route_missing};

/// A etiqueta gravada, lida de `GET /api/sessions/{name}/group`: `Ok(None)` = servidor sem o campo `tag` (versão antiga),
/// `null` = sem etiqueta. Etiqueta que não se lê é erro: valer como vazia deixaria o Salvar apagar a gravada.
pub(super) fn read_tag(group: &Value) -> Result<Option<GroupTag>, Failure> {
    let invalid = || Failure::local("invalid_response");
    let Some(tag) = group.as_object().ok_or_else(invalid)?.get("tag") else { return Ok(None) };
    let tag = serde_json::from_value::<Option<GroupTag>>(tag.clone()).map_err(|_| invalid())?;
    Ok(Some(tag.unwrap_or_default()))
}

/// A recusa em frase: rota que o servidor não conhece pede atualizar; o resto já chega traduzido pelo código.
pub(super) fn save_failure(error: &Failure) -> String {
    if route_missing(error) { tr_shared("group_tag_server_outdated", &[]) } else { Hangar::fetch_failure(error) }
}

/// O diálogo. Entidade própria: o diálogo é desenhado com o `Hangar` em atualização. Quem mostra a etiqueta nova na lista
/// é a linha do grupo (`pair_tag`), que o servidor manda depois de gravar.
pub(super) struct GroupTagEditor {
    api: Api,
    runtime: Arc<Runtime>,
    session: String,
    /// A cor automática do grupo, mostrada na opção "Automática".
    auto: &'static str,
    /// `Ok(None)` = servidor sem a etiqueta do grupo.
    doc: Remote<Option<()>>,
    label: Entity<InputState>,
    color: Option<String>,
    /// O que está gravado: "Remover" só existe com etiqueta.
    stored: bool,
    saving: bool,
    save_seq: u64,
    saved: bool,
    error: Option<String>,
    _subscription: Subscription,
}

impl GroupTagEditor {
    fn new(api: Api, runtime: Arc<Runtime>, session: String, auto: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let label = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("group_tag_placeholder", &[])));
        let subscription = cx.subscribe(&label, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { (this.saved, this.error) = (false, None); cx.notify(); }
        });
        let mut editor = Self { api, runtime, session, auto, doc: Remote::default(), label, color: None, stored: false, saving: false,
            save_seq: 0, saved: false, error: None, _subscription: subscription };
        editor.load(window, cx);
        editor
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seq = self.doc.start();
        let (api, name, (done, result)) = (self.api.clone(), self.session.clone(), tokio::sync::oneshot::channel());
        self.runtime.spawn(async move { let _ = done.send(api.read(&name, &["group"], &[], 15).await); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, window, cx| { this.loaded(seq, result, window, cx); cx.notify(); });
        }).detach();
        cx.notify();
    }

    fn loaded(&mut self, seq: u64, result: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) {
        if seq != self.doc.seq { return; }
        let value = match result.and_then(|group| read_tag(&group)) {
            Ok(Some(tag)) => {
                self.stored = tag.label.is_some() || tag.color.is_some();
                self.color = tag.color;
                self.label.update(cx, |input, cx| input.set_value(tag.label.unwrap_or_default(), window, cx));
                self.saved = false;
                Ok(Some(()))
            }
            Ok(None) => Ok(None),
            Err(error) if route_missing(&error) => Ok(None),
            Err(error) => Err(save_failure(&error)),
        };
        self.doc.finish(seq, value);
    }

    fn pick_color(&mut self, color: Option<&str>, cx: &mut Context<Self>) { self.color = color.map(str::to_owned); self.saved = false; cx.notify(); }

    /// `remove` grava os dois nulos: o grupo volta à cor automática, sem texto.
    fn save(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.doc.ok() != Some(&Some(())) { return; }
        let label = if remove { String::new() } else { self.label.read(cx).value().trim().to_owned() };
        if !GroupTag::label_ok(&label) { self.error = Some(tr_shared("erro_grupo_etiqueta_invalida", &[])); cx.notify(); return; }
        let color = if remove { None } else { self.color.clone() };
        let body = group_tag_body(&label, color.as_deref());
        self.save_seq += 1;
        let seq = self.save_seq;
        (self.saving, self.saved, self.error) = (true, false, None);
        let (api, name, (done, result)) = (self.api.clone(), self.session.clone(), tokio::sync::oneshot::channel());
        self.runtime.spawn(async move { let _ = done.send(api.set_group_tag(&name, body).await); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                if seq != this.save_seq { return; }
                this.saving = false;
                match result {
                    Ok(Some(_)) => {
                        this.saved = true;
                        this.stored = !label.is_empty() || color.is_some();
                        if remove {
                            this.color = None;
                            this.label.update(cx, |input, cx| input.set_value("", window, cx));
                            // Limpar o campo dispara a mudança, que apaga o "salvo".
                            this.saved = true;
                        }
                    }
                    // Servidor que perdeu a rota no meio (voltou para uma versão antiga) passa a dizer isso no lugar do editor.
                    Ok(None) => this.doc.set(Ok(None)),
                    Err(error) => this.error = Some(save_failure(&error)),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

impl Render for GroupTagEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div().id("group-tag-editor").flex().flex_col().gap(px(14.)).text_size(px(13.));
        let muted = |text: String| div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text);
        let loading = || div().id("group-tag-loading").role(Role::Status).child(muted(tr_shared("group_tag_loading", &[])));
        match &self.doc.value {
            None => return body.child(loading()),
            Some(Ok(None)) => return body.child(div().id("group-tag-outdated").role(Role::Status).child(muted(tr_shared("group_tag_server_outdated", &[])))),
            Some(Err(error)) => return body
                .child(div().id("group-tag-load-error").role(Role::Alert).text_color(theme::danger()).whitespace_normal().child(error.clone()))
                .child(div().child(Button::new("group-tag-retry").outline().small().label(tr("retry")).disabled(self.doc.loading)
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))))),
            Some(Ok(Some(()))) if self.doc.loading => return body.child(loading()),
            Some(Ok(Some(()))) => {}
        }
        let title = |key: &str| div().font_weight(FontWeight::MEDIUM).child(tr_shared(key, &[]));
        let too_long = !GroupTag::label_ok(self.label.read(cx).value().trim());
        // "Automática": anel vazado na cor que o grupo ganha pelo gid.
        let color_cells = super::tags::color_swatches("group-tag-color", self.color.as_deref(), tr_shared("group_tag_color_auto", &[]),
            theme::tag_color(self.auto).unwrap_or_else(theme::muted), self.saving, Self::pick_color, cx);
        let status = if self.saving { Some((tr_shared("tags_saving", &[]), theme::muted())) }
            else if self.saved { Some((tr_shared("group_tag_saved", &[]), theme::success())) } else { None };
        let max = GroupTag::MAX_LABEL.to_string();
        body
            .child(div().flex().flex_col().gap(px(6.)).child(title("group_tag_title"))
                .child(Input::new(&self.label).small().disabled(self.saving).aria_label(tr_shared("group_tag_title", &[])))
                .child(div().text_size(px(12.5)).whitespace_normal().text_color(if too_long { theme::danger() } else { theme::muted() })
                    .child(tr_shared("group_tag_limit", &[("max", &max)]))))
            .child(div().flex().flex_col().gap(px(6.)).child(title("group_tag_color"))
                .child(div().id("group-tag-colors").role(Role::Group).aria_label(tr_shared("group_tag_color", &[])).flex().flex_wrap().gap(px(6.)).children(color_cells)))
            .children(self.error.clone().map(|error| div().id("group-tag-error").role(Role::Alert).text_color(theme::danger())
                .whitespace_normal().child(error)))
            .child(div().flex().items_center().gap(px(10.))
                .when(self.stored, |el| el.child(Button::new("group-tag-remove").outline().small().label(tr_shared("group_tag_remove", &[]))
                    .disabled(self.saving).on_click(cx.listener(|this, _, window, cx| this.save(true, window, cx)))))
                .child(div().flex_1())
                .children(status.map(|(text, color)| div().id("group-tag-status").role(Role::Status).text_size(px(12.5)).text_color(color).child(text)))
                .child(Button::new("group-tag-save").primary().small().label(tr_shared(if self.saving { "tags_saving" } else { "group_tag_save" }, &[]))
                    .loading(self.saving).disabled(self.saving || too_long).on_click(cx.listener(|this, _, window, cx| this.save(false, window, cx)))))
    }
}

impl Hangar {
    /// Abre o editor da etiqueta do grupo de `target`, gravando pela máquina dele; a cor automática sai do grupo da sessão.
    pub(super) fn open_group_tag_editor(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.machine_api(&target.server) else { return };
        let auto = theme::group_color_key(self.target_session(&target).and_then(|s| s.pair_gid.as_deref()).unwrap_or(""), None);
        let runtime = self.runtime.clone();
        let editor = cx.new(|cx| GroupTagEditor::new(api, runtime, target.name, auto, window, cx));
        let title = tr_shared("group_tag_title", &[]);
        window.open_dialog(cx, move |dialog, _, _| popup::dialog(dialog).w(px(440.)).title(title.clone()).child(editor.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn group_tag_body_trims_and_sends_null_for_empty() {
        assert_eq!(group_tag_body(" API ", Some("blue")), json!({"label": "API", "color": "blue"}));
        assert_eq!(group_tag_body("  ", None), json!({"label": null, "color": null}), "vazio nos dois tira a etiqueta");
        assert_eq!(group_tag_body("x", Some("")), json!({"label": "x", "color": null}));
    }

    #[test]
    fn group_tag_label_follows_the_server_limit() {
        let ok = GroupTag::label_ok;
        assert!(ok("") && ok("123456789012") && ok("  ação-açúcar  "));
        assert!(!ok("1234567890123"), "13 caracteres");
        assert!(!ok("a\nb") && !ok("a\u{7}"), "quebra de linha e controle");
    }

    #[test]
    fn group_tag_reads_the_group_route() {
        let read = |group: Value| read_tag(&group).map_err(|error| error.detail);
        assert_eq!(read(json!({"gid": "g", "tag": {"label": "API", "color": "blue"}})),
            Ok(Some(GroupTag { label: Some("API".into()), color: Some("blue".into()) })));
        assert_eq!(read(json!({"gid": "g", "tag": null})), Ok(Some(GroupTag::default())), "servidor novo sem etiqueta");
        assert_eq!(read(json!({"gid": "g"})), Ok(None), "servidor antigo não manda o campo");
        // Etiqueta que não se lê não vira "sem etiqueta": Salvar por cima apagaria a gravada.
        assert_eq!(read(json!({"gid": "g", "tag": {"label": 7}})), Err("invalid_response".to_owned()));
        assert_eq!(read(json!({"gid": "g", "tag": "API"})), Err("invalid_response".to_owned()));
        assert_eq!(read(json!(["g"])), Err("invalid_response".to_owned()), "resposta sem objeto");
    }

    #[test]
    fn group_tag_failure_says_update_for_a_missing_route_and_the_phrase_otherwise() {
        let failure = |status: u16, code: Option<&str>, detail: &str| Failure { status: Some(status), detail: detail.into(), retry_after: None,
            uncertain: false, code: code.map(str::to_owned) };
        let outdated = tr_shared("group_tag_server_outdated", &[]);
        assert_eq!(save_failure(&failure(404, None, "Not Found")), outdated);
        assert_eq!(save_failure(&failure(405, None, "x")), outdated);
        let phrase = tr_shared("erro_sem_grupo", &[]);
        assert_eq!(save_failure(&failure(409, Some("erro_sem_grupo"), &phrase)), phrase, "a frase do código, já traduzida");
        assert_eq!(save_failure(&failure(404, Some("erro_sessao_sem_grupo"), "sessão sumiu")), "sessão sumiu", "404 com código é recusa");
    }
}
