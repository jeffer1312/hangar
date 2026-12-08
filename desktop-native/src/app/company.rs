//! Página Configurações › Empresa (Hangar Connect): criar empresa, entrar por convite, editar nome
//! de exibição, gerenciar membros e links de convite de entrada.
use super::server_config::chip;
use super::settings::{Page, PageHeader, SettingsPage, settings_alert_banner, settings_box};
use super::*;
use super::org_photo::{self, Person, PrepareError};
use crate::api::orgs::{OrgJoinInvite, OrgSummary, OrgsOverview, avatar_failure_text, org_failure_text};

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum CompanyRead {
    #[default]
    Loading,
    ConnectOff,
    Failed(String),
    Ready(OrgsOverview),
}

struct CompanyInputs {
    create_name: Entity<InputState>,
    create_slug: Entity<InputState>,
    join_code: Entity<InputState>,
    display_name: Entity<InputState>,
    display_synced: Option<String>,
    profile_identity: Option<(u64, String)>,
}

#[derive(Default)]
pub(in crate::app) struct CompanySettings {
    generation: u64,
    mutation_generation: u64,
    connection: u64,
    opened: bool,
    refreshing: bool,
    read: CompanyRead,
    selected_slug: Option<String>,
    join_invites: Vec<OrgJoinInvite>,
    join_invites_slug: Option<String>,
    join_invites_seq: u64,
    join_invites_loading: bool,
    join_invites_error: Option<String>,
    busy: bool,
    action_error: Option<String>,
    action_ok: Option<String>,
    copied_invite: Option<String>,
    inputs: Option<CompanyInputs>,
}

impl CompanySettings {
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Hangar>) {
        if self.inputs.is_some() {
            return;
        }
        let create_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_name_placeholder", &[])));
        let create_slug = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_slug_placeholder", &[])));
        let join_code = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_join_placeholder", &[])));
        let display_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_display_name_placeholder", &[])));
        self.inputs = Some(CompanyInputs {
            create_name,
            create_slug,
            join_code,
            display_name,
            display_synced: None,
            profile_identity: None,
        });
    }

    pub(super) fn selected_org(&self) -> Option<&OrgSummary> {
        let CompanyRead::Ready(overview) = &self.read else { return None };
        if let Some(slug) = self.selected_slug.as_deref()
            && let Some(found) = overview.orgs.iter().find(|o| o.slug == slug)
        {
            return Some(found);
        }
        overview.orgs.first()
    }
}

pub(super) fn classify_company_error(error: &Failure) -> CompanyRead {
    if matches!(error.code.as_deref(), Some("connect_not_linked" | "connect_not_running" | "connect_unlinked")) {
        CompanyRead::ConnectOff
    } else {
        CompanyRead::Failed(org_failure_text(error))
    }
}

/// Gera sugestão de slug a partir do nome quando o campo de slug estiver vazio.
pub(super) fn slug_from_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    out.trim_matches('-').to_owned()
}

/// Limites do convite de entrada. O permanente manda os dois em 0: o Connect antigo recusa (422)
/// e o erro aparece, em vez de virar um convite comum.
fn join_invite_limits(permanent: bool) -> (Option<u32>, Option<u32>) {
    if permanent { (Some(0), Some(0)) } else { (Some(20), Some(7)) }
}

/// Por que a foto não subiu, já na frase da tela.
enum PhotoFailure { Picker, Prepare(PrepareError), Server(Failure) }

fn photo_failure_text(failure: &PhotoFailure) -> String {
    match failure {
        PhotoFailure::Picker => tr("picker_failed"),
        PhotoFailure::Prepare(PrepareError::TooBig) => tr_shared("company_photo_too_big", &[]),
        PhotoFailure::Prepare(PrepareError::Unreadable) => tr_shared("company_photo_unreadable", &[]),
        PhotoFailure::Server(error) => avatar_failure_text(error),
    }
}

/// Lê o arquivo escolhido e o reduz para o envio; roda fora da thread da janela.
fn read_photo(path: &std::path::Path) -> Result<(&'static str, Vec<u8>), PrepareError> {
    let size = std::fs::metadata(path).map_err(|_| PrepareError::Unreadable)?.len();
    if size > org_photo::PICK_MAX_BYTES { return Err(PrepareError::TooBig); }
    let bytes = std::fs::read(path).map_err(|_| PrepareError::Unreadable)?;
    org_photo::prepare_upload(&bytes)
}

impl Hangar {
    pub(in crate::app) fn company_opened(&mut self, cx: &mut Context<Self>) {
        let same_conn = self.company.opened && self.company.connection == self.connection;
        let keep_snapshot = same_conn && matches!(self.company.read, CompanyRead::Ready(_));
        self.load_company_inner(keep_snapshot, cx);
    }

    pub(in crate::app) fn load_company(&mut self, cx: &mut Context<Self>) {
        self.load_company_inner(false, cx);
    }

    fn load_company_inner(&mut self, keep_snapshot: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let conn_changed = self.company.connection != self.connection;
        let generation = self.company.generation + 1;
        self.company.generation = generation;
        self.company.connection = self.connection;
        self.company.opened = true;
        self.company.refreshing = true;
        if conn_changed {
            self.company.mutation_generation += 1;
            self.company.busy = false;
            self.company.selected_slug = None;
            self.company.join_invites.clear();
            self.company.join_invites_slug = None;
            self.company.join_invites_seq += 1;
            self.company.join_invites_loading = false;
            self.company.join_invites_error = None;
        }
        if !keep_snapshot || conn_changed {
            self.company.read = CompanyRead::Loading;
        }
        self.company.action_error = None;
        self.company.action_ok = None;
        let server_key = self.active_key();
        let task = self.runtime.spawn(async move { api.list_organizations().await });
        cx.spawn(async move |this, cx| {
            let answer = task.await.unwrap_or_else(|_| Err(Failure::local("invalid_response")));
            let _ = this.update(cx, |this, cx| {
                if this.company.generation != generation {
                    return;
                }
                this.company.refreshing = false;
                match answer {
                    Ok(overview) => {
                        let first_admin = overview
                            .orgs
                            .iter()
                            .find(|o| this.company.selected_slug.as_deref() == Some(o.slug.as_str()))
                            .or_else(|| overview.orgs.first())
                            .map(|o| (o.slug.clone(), o.role == "admin"));
                        this.company.selected_slug = first_admin.as_ref().map(|(s, _)| s.clone());
                        // O cabeçalho da sessão compartilhada lê a mesma lista para a foto.
                        org_photo::seed_members(&server_key, &overview.orgs, cx);
                        this.company.read = CompanyRead::Ready(overview);
                        if let Some((slug, true)) = first_admin {
                            this.load_company_join_invites(slug, cx);
                        } else {
                            this.company.join_invites.clear();
                            this.company.join_invites_slug = None;
                            this.company.join_invites_seq += 1;
                            this.company.join_invites_loading = false;
                            this.company.join_invites_error = None;
                        }
                    }
                    Err(error) => {
                        this.company.read = classify_company_error(&error);
                        this.company.join_invites.clear();
                        this.company.join_invites_slug = None;
                        this.company.join_invites_seq += 1;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_company_join_invites(&mut self, slug: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let generation = self.company.generation;
        self.company.join_invites_seq += 1;
        let seq = self.company.join_invites_seq;
        if self.company.join_invites_slug.as_deref() != Some(slug.as_str()) {
            self.company.join_invites.clear();
            self.company.join_invites_slug = None;
        }
        self.company.join_invites_loading = true;
        self.company.join_invites_error = None;
        let req_slug = slug.clone();
        let task = self.runtime.spawn(async move { api.org_join_invites(&req_slug).await });
        cx.spawn(async move |this, cx| {
            let answer = task.await.unwrap_or_else(|_| Err(Failure::local("invalid_response")));
            let _ = this.update(cx, |this, cx| {
                if this.company.generation != generation
                    || this.company.join_invites_seq != seq
                    || this.company.selected_slug.as_deref() != Some(slug.as_str())
                {
                    return;
                }
                this.company.join_invites_loading = false;
                match answer {
                    Ok(list) => {
                        this.company.join_invites = list;
                        this.company.join_invites_slug = Some(slug);
                        this.company.join_invites_error = None;
                    }
                    Err(err) => {
                        this.company.join_invites_error = Some(org_failure_text(&err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_create_company(&mut self, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let (Some(api), Some(inputs)) = (self.api.clone(), self.company.inputs.as_ref()) else { return };
        let name = inputs.create_name.read(cx).value().trim().to_owned();
        let raw_slug = inputs.create_slug.read(cx).value().trim().to_owned();
        let slug = if raw_slug.is_empty() { slug_from_name(&name) } else { raw_slug.to_ascii_lowercase() };
        if name.is_empty() || slug.is_empty() {
            self.company.action_error = Some(tr_shared("company_slug_hint", &[]));
            cx.notify();
            return;
        }
        self.company.busy = true;
        self.company.action_error = None;
        self.company.action_ok = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let task = self.runtime.spawn(async move { api.org_create(&slug, &name).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(created) => {
                        this.company.selected_slug = Some(created.slug);
                        this.load_company(cx);
                    }
                    Err(error) => {
                        this.company.action_error = Some(org_failure_text(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_join_company(&mut self, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let (Some(api), Some(inputs)) = (self.api.clone(), self.company.inputs.as_ref()) else { return };
        let code = inputs.join_code.read(cx).value().trim().to_owned();
        if code.is_empty() {
            return;
        }
        self.company.busy = true;
        self.company.action_error = None;
        self.company.action_ok = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let task = self.runtime.spawn(async move { api.org_join(&code).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(joined) => {
                        this.company.selected_slug = Some(joined.slug);
                        this.load_company(cx);
                    }
                    Err(error) => {
                        this.company.action_error = Some(org_failure_text(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_company_profile(&mut self, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let (Some(api), Some(inputs)) = (self.api.clone(), self.company.inputs.as_ref()) else { return };
        let raw = inputs.display_name.read(cx).value().trim().to_owned();
        let display_name = (!raw.is_empty()).then_some(raw);
        self.company.busy = true;
        self.company.action_error = None;
        self.company.action_ok = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let task = self.runtime.spawn(async move { api.org_profile_update(display_name.as_deref()).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(_) => {
                        this.company.action_ok = Some(tr_shared("company_profile_saved", &[]));
                        this.load_company(cx);
                    }
                    Err(error) => {
                        this.company.action_error = Some(org_failure_text(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn company_pick_photo(&mut self, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let (Some(api), CompanyRead::Ready(overview)) = (self.api.clone(), &self.company.read) else { return };
        let account = overview.account.clone();
        self.company.busy = true;
        self.company.action_error = None;
        self.company.action_ok = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let runtime = self.runtime.clone();
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            let path = match prompt.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => Ok(paths.swap_remove(0)),
                Ok(Ok(_)) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.connection == connection && this.company.mutation_generation == mutation_generation {
                            this.company.busy = false;
                            cx.notify();
                        }
                    });
                    return;
                }
                _ => Err(PhotoFailure::Picker),
            };
            let task = runtime.spawn(async move {
                let path = path?;
                let (content_type, bytes) = tokio::task::spawn_blocking(move || read_photo(&path))
                    .await
                    .unwrap_or(Err(PrepareError::Unreadable))
                    .map_err(PhotoFailure::Prepare)?;
                let version = api.org_profile_avatar_put(content_type, &bytes).await.map_err(PhotoFailure::Server)?;
                let shown = tokio::task::spawn_blocking(move || org_photo::decode_photo(&bytes)).await.ok().flatten();
                Ok::<_, PhotoFailure>((version, shown))
            });
            let result = task.await.unwrap_or_else(|_| Err(PhotoFailure::Server(Failure::local("network_error"))));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok((version, shown)) => {
                        if let Some(image) = shown {
                            org_photo::seed(&account, version, image, cx);
                        }
                        this.company_photo_changed(version, cx);
                        this.company.action_ok = Some(tr_shared("company_photo_saved", &[]));
                    }
                    Err(failure) => this.company.action_error = Some(photo_failure_text(&failure)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn company_remove_photo(&mut self, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.company.busy = true;
        self.company.action_error = None;
        self.company.action_ok = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let task = self.runtime.spawn(async move { api.org_profile_avatar_delete().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(_) => {
                        this.company_photo_changed(0, cx);
                        this.company.action_ok = Some(tr_shared("company_photo_removed", &[]));
                    }
                    Err(error) => this.company.action_error = Some(org_failure_text(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A foto própria passou a `version` (0 = removida): o perfil e a própria linha de cada empresa mudam aqui, e o
    /// cabeçalho recebe as listas novas, sem reler a página.
    fn company_photo_changed(&mut self, version: u64, cx: &mut Context<Self>) {
        // Leitura em voo pode ter saído antes da foto nova: refeita, a resposta antiga cai pela geração.
        if self.company.refreshing {
            let keep_snapshot = matches!(self.company.read, CompanyRead::Ready(_));
            self.load_company_inner(keep_snapshot, cx);
        }
        let server = self.active_key();
        let CompanyRead::Ready(overview) = &mut self.company.read else { return };
        overview.avatar_version = Some(version);
        for member in overview.orgs.iter_mut().flat_map(|org| org.members.iter_mut()).filter(|m| m.is_self) {
            member.avatar_version = version;
        }
        org_photo::seed_members(&server, &overview.orgs, cx);
    }

    fn company_generate_join_invite(&mut self, slug: String, permanent: bool, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.company.busy = true;
        self.company.action_error = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let reload_slug = slug.clone();
        let (max_uses, ttl_days) = join_invite_limits(permanent);
        let task = self.runtime.spawn(async move { api.org_create_join_invite(&slug, max_uses, ttl_days).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(_) => {
                        if this.company.selected_slug.as_deref() == Some(reload_slug.as_str()) {
                            this.load_company_join_invites(reload_slug, cx);
                        }
                    }
                    Err(error) => this.company.action_error = Some(org_failure_text(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn company_revoke_join_invite(&mut self, slug: String, id: String, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.company.busy = true;
        self.company.action_error = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let reload_slug = slug.clone();
        let task = self.runtime.spawn(async move { api.org_revoke_join_invite(&slug, &id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(_) => {
                        if this.company.selected_slug.as_deref() == Some(reload_slug.as_str()) {
                            this.load_company_join_invites(reload_slug, cx);
                        }
                    }
                    Err(error) => this.company.action_error = Some(org_failure_text(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn company_set_member_role(&mut self, slug: String, account: String, role: String, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.company.busy = true;
        self.company.action_error = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let task = self.runtime.spawn(async move { api.org_update_member_role(&slug, &account, &role).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(_) => this.load_company(cx),
                    Err(error) => this.company.action_error = Some(org_failure_text(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn company_remove_member(&mut self, slug: String, account: String, cx: &mut Context<Self>) {
        if self.company.busy {
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.company.busy = true;
        self.company.action_error = None;
        let connection = self.connection;
        let mutation_generation = self.company.mutation_generation;
        let task = self.runtime.spawn(async move { api.org_remove_member(&slug, &account).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                if this.connection != connection || this.company.mutation_generation != mutation_generation {
                    return;
                }
                this.company.busy = false;
                match result {
                    Ok(_) => this.load_company(cx),
                    Err(error) => this.company.action_error = Some(org_failure_text(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_company(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        self.company.ensure_inputs(window, cx);
        if let CompanyRead::Ready(overview) = &self.company.read {
            let want = overview.display_name.clone().unwrap_or_default();
            let identity = (self.company.connection, overview.account.clone());
            if let Some(inputs) = self.company.inputs.as_mut()
                && (inputs.profile_identity.as_ref() != Some(&identity)
                    || inputs.display_synced.as_deref() != Some(want.as_str()))
            {
                let entity = inputs.display_name.clone();
                inputs.profile_identity = Some(identity);
                inputs.display_synced = Some(want.clone());
                entity.update(cx, |state, cx| state.set_value(want, window, cx));
            }
        }

        let refreshing = self.company.refreshing;
        let header = PageHeader::new(Page::Company.title())
            .badge(chip(tr("server_scope"), theme::muted(), theme::inset()))
            .lead(tr_shared("company_subtitle", &[]))
            .action(
                Button::new("company-refresh")
                    .ghost()
                    .small()
                    .label(tr_shared("company_refresh", &[]))
                    .disabled(refreshing)
                    .on_click(cx.listener(|this, _, _, cx| this.load_company_inner(true, cx))),
            );

        let mut body = div().flex().flex_col().gap_4();
        if let Some(err) = self.company.action_error.clone() {
            body = body.child(settings_alert_banner(theme::Alert::Danger, err));
        }
        if let Some(ok) = self.company.action_ok.clone() {
            body = body.child(settings_alert_banner(theme::Alert::Info, ok));
        }

        match self.company.read.clone() {
            CompanyRead::Loading => {
                body = body.child(
                    settings_box().p_4().child(
                        div().text_sm().text_color(theme::muted()).child(tr_shared("company_loading", &[])),
                    ),
                );
            }
            CompanyRead::ConnectOff => {
                body = body.child(
                    settings_box()
                        .p_5()
                        .gap_3()
                        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr_shared("company_connect_off_title", &[])))
                        .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_connect_off_body", &[])))
                        .child(div().pt_1().child(
                            Button::new("company-open-connect").primary().label(tr_shared("company_open_connect", &[]))
                                .on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Connect, window, cx))),
                        )),
                );
            }
            CompanyRead::Failed(error) => {
                body = body.child(
                    settings_box()
                        .p_5()
                        .gap_3()
                        .child(div().text_sm().text_color(theme::danger()).whitespace_normal().child(tr_shared("company_load_failed", &[("error", &error)])))
                        .child(div().child(
                            Button::new("company-retry").outline().small().label(tr_shared("company_retry", &[]))
                                .on_click(cx.listener(|this, _, _, cx| this.load_company(cx))),
                        )),
                );
            }
            CompanyRead::Ready(overview) => {
                let busy = self.company.busy;
                let inputs = self.company.inputs.as_ref().expect("inputs inicializados");
                let (create_name, create_slug, join_code, display_name) = (
                    inputs.create_name.clone(),
                    inputs.create_slug.clone(),
                    inputs.join_code.clone(),
                    inputs.display_name.clone(),
                );

                // Foto: a miniatura pela rota de membro de qualquer empresa em que a pessoa está.
                let photo_api = self.api.clone();
                let photo_runtime = self.runtime.handle().clone();
                let own_slug = self.company.selected_org().map(|o| o.slug.clone());
                let own = Person {
                    slug: own_slug.as_deref(),
                    account: &overview.account,
                    name: overview.display_name.as_deref(),
                    avatar_url: overview.avatar_url.as_deref(),
                    avatar_version: overview.avatar_version.unwrap_or(0),
                };
                let own_photo = photo_api.as_ref().and_then(|api| org_photo::photo(api, &photo_runtime, own, cx));
                // Sem avatar_version o Connect não aceita foto: os botões somem.
                let photo_supported = overview.avatar_version.is_some();
                let has_thumbnail = overview.avatar_version.is_some_and(|v| v > 0);

                // Perfil opcional do usuário na empresa
                body = body.child(chrome::section_label(tr_shared("company_profile_title", &[]))).child(
                    settings_box()
                        .p_4()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(org_photo::person_photo(own_photo, own.shown_name(), 48.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_2()
                                                .when(photo_supported, |el| {
                                                    el.child(
                                                        popup::anchor(div(), crate::tour::anchors::COMPANY_PHOTO).child(
                                                            Button::new("company-photo-upload")
                                                                .outline()
                                                                .small()
                                                                .label(tr_shared("company_photo_upload", &[]))
                                                                .disabled(busy)
                                                                .on_click(cx.listener(|this, _, _, cx| this.company_pick_photo(cx))),
                                                        ),
                                                    )
                                                })
                                                .when(has_thumbnail, |el| {
                                                    el.child(
                                                        Button::new("company-photo-remove")
                                                            .ghost()
                                                            .small()
                                                            .label(tr_shared("company_photo_remove", &[]))
                                                            .disabled(busy)
                                                            .on_click(cx.listener(|this, _, _, cx| this.company_remove_photo(cx))),
                                                    )
                                                }),
                                        )
                                        .when(photo_supported, |el| {
                                            el.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_photo_hint", &[])))
                                        }),
                                ),
                        )
                        .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_profile_hint", &[("account", &overview.account)])))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().child(Input::new(&display_name).disabled(busy)))
                                .child(
                                    Button::new("company-profile-save")
                                        .outline()
                                        .small()
                                        .label(tr_shared("company_profile_save", &[]))
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, _, cx| this.submit_company_profile(cx))),
                                ),
                        ),
                );

                if overview.orgs.is_empty() {
                    body = body.child(
                        settings_box()
                            .p_4()
                            .gap_2()
                            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr_shared("company_empty_title", &[])))
                            .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_empty_body", &[]))),
                    );
                } else {
                    if overview.orgs.len() > 1 {
                        let current_slug = self.company.selected_org().map(|o| o.slug.clone());
                        body = body.child(div().flex().flex_wrap().gap_2().children(overview.orgs.iter().enumerate().map(|(i, org)| {
                            let slug = org.slug.clone();
                            let is_admin = org.role == "admin";
                            let active = current_slug.as_deref() == Some(slug.as_str());
                            Button::new(("company-pick", i))
                                .small()
                                .when(active, |b| b.primary())
                                .label(format!("{} ({})", org.name, org.member_count))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.company.selected_slug = Some(slug.clone());
                                    this.company.join_invites.clear();
                                    this.company.join_invites_slug = None;
                                    this.company.join_invites_seq += 1;
                                    this.company.join_invites_error = None;
                                    if is_admin {
                                        this.load_company_join_invites(slug.clone(), cx);
                                    } else {
                                        this.company.join_invites_loading = false;
                                    }
                                    cx.notify();
                                }))
                        })));
                    }

                    if let Some(org) = self.company.selected_org().cloned() {
                        let is_admin = org.role == "admin";
                        let slug_for_leave = org.slug.clone();
                        let self_account = overview.account.clone();
                        let members_failed = org.members_error.clone();
                        let member_photos: Vec<_> = org
                            .members
                            .iter()
                            .map(|m| photo_api.as_ref().and_then(|api| org_photo::photo(api, &photo_runtime, Person::member(&org.slug, m), cx)))
                            .collect();
                        let members_box = if let Some(err) = members_failed {
                            settings_box()
                                .p_4()
                                .gap_2()
                                .child(div().text_sm().text_color(theme::danger()).whitespace_normal().child(err))
                                .child(
                                    div().child(
                                        Button::new("company-members-retry")
                                            .outline()
                                            .small()
                                            .label(tr_shared("company_retry", &[]))
                                            .disabled(refreshing)
                                            .on_click(cx.listener(|this, _, _, cx| this.load_company_inner(true, cx))),
                                    ),
                                )
                        } else if org.members.is_empty() {
                            settings_box()
                                .p_4()
                                .child(div().text_xs().text_color(theme::muted()).child(tr_shared("company_share_no_colleagues", &[])))
                        } else {
                            settings_box().p_4().gap_2().children(org.members.iter().enumerate().map(|(i, m)| {
                            let role_text = tr_shared(if m.role == "admin" { "company_role_admin" } else { "company_role_member" }, &[]);
                            let status_text = tr_shared(if m.online { "company_member_online" } else { "company_member_offline" }, &[]);
                            let dot_color = if m.online { theme::success() } else { theme::faint() };
                            let label = if m.is_self {
                                format!("{} ({})", m.label(), tr_shared("company_member_you", &[]))
                            } else {
                                m.label()
                            };
                            let slug_role = org.slug.clone();
                            let acc_role = m.account.clone();
                            let next_role = if m.role == "admin" { "member" } else { "admin" }.to_owned();
                            let role_btn = if m.role == "admin" { "company_demote" } else { "company_promote" };
                            let slug_rm = org.slug.clone();
                            let acc_rm = m.account.clone();
                            let photo = org_photo::person_photo(member_photos[i].clone(), Person::member(&org.slug, m).shown_name(), 28.);
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .py_1()
                                .child(div().size(px(8.)).rounded_full().flex_shrink_0().bg(dot_color))
                                .child(photo)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(div().text_sm().truncate().child(label))
                                        .child(div().text_xs().text_color(theme::muted()).child(format!("{role_text} · {status_text}"))),
                                )
                                .when(is_admin && !m.is_self, |el| {
                                    el.child(
                                        Button::new(("company-role", i))
                                            .ghost()
                                            .xsmall()
                                            .label(tr_shared(role_btn, &[]))
                                            .disabled(busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.company_set_member_role(slug_role.clone(), acc_role.clone(), next_role.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("company-rm", i))
                                            .ghost()
                                            .xsmall()
                                            .label(tr_shared("company_remove", &[]))
                                            .disabled(busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.company_remove_member(slug_rm.clone(), acc_rm.clone(), cx);
                                            })),
                                    )
                                })
                            }))
                        };

                        body = body
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(chrome::section_label(format!(
                                        "{} · {}",
                                        org.name,
                                        tr_shared("company_members_title", &[("n", &org.members.len().to_string())])
                                    )))
                                    .child(
                                        Button::new("company-leave")
                                            .ghost()
                                            .xsmall()
                                            .label(tr_shared("company_leave", &[]))
                                            .disabled(busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.company_remove_member(slug_for_leave.clone(), self_account.clone(), cx);
                                            })),
                                    ),
                            )
                            .child(members_box);

                        if is_admin {
                            let slug_gen = org.slug.clone();
                            let slug_gen_permanent = org.slug.clone();
                            let invites = if self.company.join_invites_slug.as_deref() == Some(org.slug.as_str()) {
                                self.company.join_invites.clone()
                            } else {
                                Vec::new()
                            };
                            let copied = self.company.copied_invite.clone();
                            let mut inv_box = settings_box()
                                .p_4()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_invites_hint", &[])))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .flex_shrink_0()
                                                .child(
                                                    Button::new("company-gen-invite-permanent")
                                                        .outline()
                                                        .small()
                                                        .label(tr_shared("company_invite_generate_permanent", &[]))
                                                        .disabled(busy)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.company_generate_join_invite(slug_gen_permanent.clone(), true, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new("company-gen-invite")
                                                        .primary()
                                                        .small()
                                                        .label(tr_shared("company_invite_generate", &[]))
                                                        .disabled(busy)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.company_generate_join_invite(slug_gen.clone(), false, cx);
                                                        })),
                                                ),
                                        ),
                                );
                            if let Some(err) = self.company.join_invites_error.clone() {
                                inv_box = inv_box.child(div().text_xs().text_color(theme::danger()).child(err));
                            } else if invites.is_empty() && self.company.join_invites_loading {
                                inv_box = inv_box.child(div().text_xs().text_color(theme::muted()).child(tr_shared("company_loading", &[])));
                            } else if invites.is_empty() {
                                inv_box = inv_box.child(div().text_xs().text_color(theme::muted()).child(tr_shared("company_invites_empty", &[])));
                            } else {
                                inv_box = inv_box.children(invites.into_iter().enumerate().map(|(i, inv)| {
                                    let share_text = inv.url.clone().or_else(|| inv.code.clone()).unwrap_or_else(|| inv.id.clone());
                                    let copy_val = share_text.clone();
                                    let id_copy = inv.id.clone();
                                    let id_rev = inv.id.clone();
                                    let slug_rev = org.slug.clone();
                                    let is_copied = copied.as_deref() == Some(inv.id.as_str());
                                    // max_uses 0 é o código permanente: o expires_at dele (ano 9999) não é mostrado.
                                    let uses_text = if inv.max_uses > 0 {
                                        tr_shared("company_invite_uses", &[("used", &inv.uses.to_string()), ("max", &inv.max_uses.to_string())])
                                    } else {
                                        tr_shared("company_invite_permanent", &[("used", &inv.uses.to_string())])
                                    };
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .child(div().font_family(theme::MONO).text_xs().truncate().child(share_text))
                                                .child(div().text_xs().text_color(theme::muted()).child(uses_text)),
                                        )
                                        .child(
                                            Button::new(("company-inv-copy", i))
                                                .outline()
                                                .xsmall()
                                                .label(tr_shared(if is_copied { "company_invite_copied" } else { "company_invite_copy" }, &[]))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                                                    this.company.copied_invite = Some(id_copy.clone());
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new(("company-inv-revoke", i))
                                                .ghost()
                                                .xsmall()
                                                .label(tr_shared("company_invite_revoke", &[]))
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.company_revoke_join_invite(slug_rev.clone(), id_rev.clone(), cx);
                                                })),
                                        )
                                }));
                            }
                            body = body.child(chrome::section_label(tr_shared("company_invites_section", &[]))).child(inv_box);
                        }
                    }
                }

                // Criar empresa + Entrar com convite (sempre acessíveis para criar outra ou entrar em uma nova)
                body = body
                    .child(chrome::section_label(tr_shared("company_create_section", &[])))
                    .child(
                        settings_box()
                            .p_4()
                            .gap_3()
                            .child(super::sync::sync_field(tr_shared("company_name_label", &[]), &create_name, busy))
                            .child(super::sync::sync_field(tr_shared("company_slug_label", &[]), &create_slug, busy))
                            .child(div().text_xs().text_color(theme::muted()).child(tr_shared("company_slug_hint", &[])))
                            .child(div().child(
                                Button::new("company-create-btn")
                                    .primary()
                                    .small()
                                    .label(tr_shared(if busy { "company_creating" } else { "company_create_btn" }, &[]))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.submit_create_company(cx))),
                            )),
                    )
                    .child(chrome::section_label(tr_shared("company_join_section", &[])))
                    .child(
                        settings_box()
                            .p_4()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(Input::new(&join_code).disabled(busy)))
                                    .child(
                                        Button::new("company-join-btn")
                                            .outline()
                                            .small()
                                            .label(tr_shared(if busy { "company_joining" } else { "company_join_btn" }, &[]))
                                            .disabled(busy)
                                            .on_click(cx.listener(|this, _, _, cx| this.submit_join_company(cx))),
                                    ),
                            ),
                    );
            }
        }

        SettingsPage::new(header, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn slug_suggestion_normalizes_company_name() {
        assert_eq!(slug_from_name("Promedico Saúde"), "promedico-sa-de");
        assert_eq!(slug_from_name("  Acme Corp 2026 "), "acme-corp-2026");
        assert_eq!(slug_from_name("---"), "");
    }

    #[test]
    fn permanent_join_invite_sends_zero_uses_and_zero_days() {
        assert_eq!(join_invite_limits(true), (Some(0), Some(0)));
        assert_eq!(join_invite_limits(false), (Some(20), Some(7)));
    }

    #[test]
    fn connect_unlinked_error_maps_to_connect_off_state() {
        let mut f = Failure::local("connect");
        f.code = Some("connect_not_linked".into());
        assert_eq!(classify_company_error(&f), CompanyRead::ConnectOff);

        let mut other = Failure::local("boom");
        other.code = Some("erro_org_ja_existe".into());
        assert!(matches!(classify_company_error(&other), CompanyRead::Failed(_)));
    }
}
