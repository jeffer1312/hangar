//! "Usar meu próprio projeto do Google Cloud": o diálogo com o vídeo, os passos, o Client ID e o Client Secret (ou as
//! credenciais já salvas) e os serviços a ligar. Cria as marcadas pelo mesmo caminho do formulário desses presets e
//! abre o login da primeira; as outras ficam em Suas integrações com "Fazer login".
use super::*;
use super::catalog::google_own_presets;

const ICON_PLAY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z"/></svg>"#;

struct OwnProjectForm {
    api: Api,
    runtime: Arc<Runtime>,
    page: WeakEntity<IntegrationsPage>,
    /// Os presets do projeto próprio que o servidor tem, na ordem Gmail, Drive, Agenda, e se cada um está marcado.
    services: Vec<(CatalogPreset, bool)>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
    /// Integrações do Google com credenciais que o servidor deixa reaproveitar: id e nome.
    sources: Vec<(String, String)>,
    reuse_from: Option<String>,
    video_url: Option<String>,
    video_minutes: Option<u32>,
    redirect_uri: Option<String>,
    /// As integrações que já existiam ao abrir: a do preset que aparecer depois disso foi criada por este diálogo.
    known: BTreeSet<String>,
    saving: bool,
    error: Option<String>,
}

impl IntegrationsPage {
    pub(super) fn open_own_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let presets: Vec<CatalogPreset> = match &self.catalog {
            Some(Ok(catalog)) => google_own_presets(catalog).cloned().collect(),
            _ => Vec::new(),
        };
        let Some(first) = presets.first() else { return };
        let existing = self.items.as_ref().and_then(|r| r.as_ref().ok()).map(Vec::as_slice).unwrap_or(&[]);
        let sources = google_credential_sources(first, existing);
        let guides = presets.iter().filter_map(|preset| preset.setup_guide.as_ref());
        let video = guides.clone().find(|guide| guide.video_url.is_some());
        let video_url = video.and_then(|guide| guide.video_url.clone()).and_then(|url| safe_authorize_url(&url));
        let video_minutes = video.and_then(|guide| guide.video_minutes);
        let redirect_uri = guides.clone().find_map(|guide| guide.redirect_uri.clone());
        let (api, runtime, page) = (self.api.clone(), self.runtime.clone(), cx.entity().downgrade());
        let form = cx.new(|cx| OwnProjectForm {
            api,
            runtime,
            page,
            services: presets.into_iter().map(|preset| (preset, true)).collect(),
            client_id: cx.new(|cx| InputState::new(window, cx).placeholder("123….apps.googleusercontent.com")),
            client_secret: cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("GOCSPX-…")),
            sources,
            reuse_from: None,
            video_url,
            video_minutes,
            redirect_uri,
            known: existing.iter().map(|item| item.id.clone()).collect(),
            saving: false,
            error: None,
        });
        let focus = form.read(cx).client_id.clone();
        let title = tr_shared("integrations_own_title", &[]);
        window.open_dialog(cx, move |dialog, _, _| popup::dialog(dialog).w(px(600.)).title(title.clone()).child(form.clone()));
        window.on_next_frame(move |window, cx| focus.update(cx, |input, cx| input.focus(window, cx)));
    }
}

impl OwnProjectForm {
    /// Cria as marcadas, uma depois da outra; a primeira criada abre o login.
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let existing = self
            .page
            .upgrade()
            .and_then(|page| page.read(cx).items.as_ref().and_then(|r| r.as_ref().ok()).cloned())
            .unwrap_or_default();
        let (client_id, client_secret) =
            (self.client_id.read(cx).value().to_string(), self.client_secret.read(cx).value().to_string());
        let mut bodies = Vec::new();
        for (preset, _) in self.services.iter().filter(|(_, on)| *on) {
            let draft = own_project_draft(preset, &existing, &client_id, &client_secret, self.reuse_from.clone());
            match build_create_body(&draft) {
                Ok(body) => bodies.push((preset.id.clone(), body)),
                Err(err) => {
                    self.error = Some(err);
                    cx.notify();
                    return;
                }
            }
        }
        if bodies.is_empty() {
            return;
        }
        (self.saving, self.error) = (true, None);
        let (api, known) = (self.api.clone(), self.known.clone());
        run(
            &self.runtime,
            async move {
                // A lista de agora antes de criar: numa nova tentativa, o serviço cuja resposta se perdeu já existe e não
                // se cria de novo. Sem a lista, segue como antes e o servidor recusa o id repetido.
                let fresh = api.server_read(&["integrations"], &[], READ_SECONDS).await.ok()
                    .and_then(|value| serde_json::from_value::<IntegrationsListResponse>(value).ok())
                    .map(|list| list.integrations)
                    .unwrap_or_default();
                let mut results = Vec::new();
                for (preset, body) in bodies {
                    // `Err` leva o id da que já existe.
                    let found = fresh.iter().find(|item| item.preset.as_deref() == Some(preset.as_str()) && !known.contains(&item.id));
                    let result = match found {
                        Some(item) => Err(item.id.clone()),
                        None => Ok(api.server_send(reqwest::Method::POST, &["integrations"], Some(body), MUTATION_SECONDS).await),
                    };
                    results.push((preset, result));
                }
                Ok(results)
            },
            window,
            cx,
            move |this: &mut Self, result: Result<Vec<(String, Result<Result<Value, Failure>, String>)>, Failure>, window, cx| {
                this.saving = false;
                let results = match result {
                    Ok(results) => results,
                    Err(error) => {
                        this.error = Some(integrations_failure(&error));
                        return;
                    }
                };
                let mut first = true;
                let mut login_id = None;
                let mut already = false;
                for (preset, result) in results {
                    let result = match result {
                        Ok(result) => result,
                        Err(found) => {
                            // Criada na tentativa anterior: sai das marcadas, aparece na lista recarregada e, sem login
                            // aberto neste lote, fica no detalhe.
                            if let Some(slot) = this.services.iter_mut().find(|(candidate, _)| candidate.id == preset) {
                                slot.1 = false;
                            }
                            already = true;
                            if first && login_id.is_none() {
                                login_id = Some(found);
                            }
                            continue;
                        }
                    };
                    let created = result.map_err(|error| integrations_failure(&error)).and_then(|value| {
                        let raw = value.get("integration").cloned().ok_or_else(|| tr("invalid_response"))?;
                        // Criada no servidor, mesmo que a resposta não se leia: sai das marcadas, e tentar de novo não a
                        // duplica.
                        if let Some(slot) = this.services.iter_mut().find(|(candidate, _)| candidate.id == preset) {
                            slot.1 = false;
                        }
                        serde_json::from_value::<IntegrationItem>(raw).map_err(|err| format!("{}: {err}", tr("invalid_response")))
                    });
                    match created {
                        Ok(item) => {
                            let login = first;
                            first = false;
                            if login {
                                login_id = Some(item.id.clone());
                            }
                            let _ = this.page.update(cx, |page, cx| page.saved_with(true, item, login, window, cx));
                        }
                        Err(err) => {
                            this.error.get_or_insert(err);
                        }
                    }
                }
                if already {
                    let _ = this.page.update(cx, |page, cx| page.reload_items(false, window, cx));
                }
                if !first || login_id.is_some() {
                    // O detalhe mostra a integração cujo login abriu no navegador, não a última criada.
                    let _ = this.page.update(cx, |page, cx| {
                        if let Some(id) = login_id.take() {
                            page.fresh = Some((id.clone(), Instant::now()));
                            page.selected = Some(id);
                        }
                        page.load_found(false, window, cx);
                    });
                }
                if this.error.is_none() {
                    this.client_secret.update(cx, |input, cx| input.set_value("", window, cx));
                    window.close_dialog(cx);
                }
            },
        );
        cx.notify();
    }
}

impl Render for OwnProjectForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let off = self.saving;
        let minutes = self.video_minutes;
        let video = self.video_url.clone().map(|url| {
            let accent = theme::accent();
            Button::new("integrations-own-video")
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(theme::inset())
                        .foreground(theme::text())
                        .hover(theme::hover())
                        .active(theme::hover()),
                )
                .w_full()
                .h(px(170.))
                .p_0()
                .rounded(px(10.))
                .border_1()
                .border_color(theme::border_strong())
                .overflow_hidden()
                .accessibility_label(tr_shared("integrations_own_video_caption", &[]))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(linear_gradient(
                            135.,
                            linear_color_stop(accent.opacity(0.22), 0.),
                            linear_color_stop(theme::inset(), 1.),
                        ))
                        .child(
                            div()
                                .size(px(52.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(accent)
                                .child(Icon::default().data(ICON_PLAY).size(px(22.)).text_color(theme::on_accent())),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(12.))
                                .right(px(12.))
                                .bottom(px(10.))
                                .flex()
                                .justify_between()
                                .gap(px(8.))
                                .text_size(px(12.))
                                .child(div().text_color(theme::text()).truncate().child(tr_shared("integrations_own_video_caption", &[])))
                                .children(minutes.map(|n| {
                                    div()
                                        .text_color(theme::muted())
                                        .flex_shrink_0()
                                        .child(tr_shared("integrations_google_own_video_len", &[("n", &n.to_string())]))
                                })),
                        ),
                )
                .on_click(move |_, _, cx| cx.open_url(&url))
        });
        // O guia completo do primeiro marcado (os três usam o mesmo projeto); servidor sem guia fica com o resumo.
        let guide = self.services.iter().find(|(_, on)| *on).or(self.services.first())
            .and_then(|(preset, _)| preset.setup_guide.as_ref())
            .map(|guide| guide.steps.clone())
            .filter(|steps| !steps.is_empty());
        let steps = guide
            .unwrap_or_else(|| ["integrations_own_step1", "integrations_own_step2", "integrations_own_step3"].map(|key| tr_shared(key, &[])).to_vec())
            .into_iter()
            .enumerate()
            .map(|(n, step)| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .text_color(theme::body_text())
                    .child(
                        div()
                            .size(px(20.))
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme::border_strong())
                            .bg(theme::hover())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .text_color(theme::muted())
                            .child((n + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().whitespace_normal().child(step))
            });
        let manual = self.reuse_from.is_none();
        let reuse = (!self.sources.is_empty()).then(|| {
            form_field(
                tr_shared("integrations_google_credential_source", &[]),
                None,
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        Radio::new("integrations-own-manual")
                            .label(tr_shared("integrations_google_credential_manual", &[]))
                            .checked(manual)
                            .disabled(off)
                            .on_change(cx.listener(|this, _, _, cx| {
                                this.reuse_from = None;
                                this.error = None;
                                cx.notify();
                            })),
                    )
                    .children(self.sources.iter().map(|(id, name)| {
                        let source = id.clone();
                        Radio::new(SharedString::from(format!("integrations-own-source-{id}")))
                            .label(format!("{name} ({id})"))
                            .checked(self.reuse_from.as_ref() == Some(id))
                            .disabled(off)
                            .on_change(cx.listener(move |this, _, _, cx| {
                                this.reuse_from = Some(source.clone());
                                this.error = None;
                                cx.notify();
                            }))
                    }))
                    .into_any_element(),
            )
        });
        let credentials = manual.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(form_field(
                    tr_shared("integrations_field_client_id", &[]),
                    None,
                    Input::new(&self.client_id)
                        .small()
                        .disabled(off)
                        .aria_label(tr_shared("integrations_field_client_id", &[]))
                        .into_any_element(),
                ))
                .child(form_field(
                    tr_shared("integrations_field_client_secret", &[]),
                    None,
                    Input::new(&self.client_secret)
                        .small()
                        .mask_toggle()
                        .disabled(off)
                        .aria_label(tr_shared("integrations_field_client_secret", &[]))
                        .into_any_element(),
                ))
        });
        let services = div().flex().flex_wrap().gap(px(16.)).children(self.services.iter().enumerate().map(|(n, (preset, on))| {
            Checkbox::new(SharedString::from(format!("integrations-own-service-{}", preset.id)))
                .small()
                .label(preset.short_label().to_owned())
                .checked(*on)
                .disabled(off)
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    if let Some(slot) = this.services.get_mut(n) {
                        slot.1 = *on;
                    }
                    cx.notify();
                }))
        }));
        let redirect = self.redirect_uri.clone().map(|uri| {
            form_field(
                tr_shared("integrations_setup_redirect", &[]),
                None,
                copy_row("integrations-own-copy-redirect", uri).into_any_element(),
            )
        });
        let none_checked = !self.services.iter().any(|(_, on)| *on);
        div()
            .id("integrations-own-form")
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .id("integrations-own-scroll")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .pr_1()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .text_size(px(13.))
                    .child(muted(tr_shared("integrations_own_body", &[])))
                    .children(video)
                    .child(div().flex().flex_col().gap(px(8.)).children(steps))
                    .children(redirect)
                    .children(reuse)
                    .children(credentials)
                    .child(form_field(tr_shared("integrations_own_services", &[]), None, services.into_any_element())),
            )
            .children(self.error.clone().map(|err| alert("integrations-own-error", err)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().text_size(px(12.)).text_color(theme::faint()).child(tr_shared("integrations_own_secret_note", &[])))
                    .child(
                        Button::new("integrations-own-cancel")
                            .ghost()
                            .small()
                            .disabled(off)
                            .label(tr_shared("integrations_cancel", &[]))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("integrations-own-connect")
                            .primary()
                            .small()
                            .loading(off)
                            .disabled(off || none_checked)
                            .label(tr_shared("integrations_connect", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
                    ),
            )
    }
}

/// O rascunho de um preset do projeto próprio com as credenciais do diálogo, como o formulário do preset faria.
fn own_project_draft(
    preset: &CatalogPreset,
    existing: &[IntegrationItem],
    client_id: &str,
    client_secret: &str,
    reuse_from: Option<String>,
) -> FormDraft {
    let initial = InitialFormValues::from_mode(FormMode::Preset(preset.clone()), existing);
    FormDraft {
        is_edit: false,
        id: initial.id,
        name: initial.name,
        preset: initial.preset,
        enabled: true,
        transport: initial.transport,
        url: initial.url,
        existing_headers: Vec::new(),
        removed_headers: BTreeSet::new(),
        new_headers_raw: String::new(),
        command_raw: String::new(),
        cwd: String::new(),
        existing_env_keys: Vec::new(),
        removed_env_keys: BTreeSet::new(),
        new_env_raw: String::new(),
        auth_kind: initial.auth_kind,
        client_id: client_id.trim().to_owned(),
        client_secret: client_secret.to_owned(),
        reuse_google_credentials_from: reuse_from,
        scopes_raw: initial.scopes,
        bearer_token: String::new(),
        policy: initial.policy,
        pinned: false,
        projects_raw: String::new(),
        original_command: None,
        original_transport: None,
        original_auth: None,
        original_policy: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn own_gmail() -> CatalogPreset {
        serde_json::from_value(json!({
            "id": "google-gmail",
            "name": "Gmail (projeto próprio)",
            "category": "productivity",
            "url": "https://gmailmcp.googleapis.com/mcp/v1",
            "auth_kind": "oauth_manual_client",
            "default_scopes": ["https://www.googleapis.com/auth/gmail.readonly"],
        }))
        .expect("preset de teste")
    }

    #[test]
    fn the_own_project_dialog_creates_the_preset_with_the_typed_client() {
        let body = build_create_body(&own_project_draft(&own_gmail(), &[], " cid.apps ", " sec ", None)).expect("corpo");
        assert_eq!(body["preset"], "google-gmail");
        assert_eq!(body["id"], "google-gmail");
        assert_eq!(body["auth"]["kind"], "oauth_manual_client");
        assert_eq!(body["auth"]["client_id"], "cid.apps");
        assert!(body.get("reuse_google_credentials_from").is_none());
        assert_eq!(body["secrets"]["oauth_client_secret"], "sec");
    }

    #[test]
    fn reusing_saved_credentials_sends_only_the_source() {
        let body = build_create_body(&own_project_draft(&own_gmail(), &[], "digitado", "segredo", Some("google-drive".into())))
            .expect("corpo");
        assert_eq!(body["reuse_google_credentials_from"], "google-drive");
        assert_eq!(body["auth"]["client_id"], "");
        assert!(body.get("secrets").is_none());
    }

    #[test]
    fn without_a_client_the_dialog_refuses_before_sending() {
        assert!(build_create_body(&own_project_draft(&own_gmail(), &[], "  ", "", None)).is_err());
    }
}
