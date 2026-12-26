//! Página "Chaves de API" e seletor compatível compartilhado por Memória, Sonho, Jev e Voz.
//! Cada chave pertence a um provedor; cada recurso filtra apenas os provedores que aceita e vincula pelo `id`.
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

use super::*;
use super::settings::{Page, PageHeader, SettingsPage, section_head, settings_alert_banner, settings_box};
use super::vault::{alert, alert_banner, chip, muted};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Provider {
    Openrouter,
    Openai,
    Anthropic,
    Groq,
    Elevenlabs,
    Typesafe,
    Custom,
}

impl Provider {
    pub(super) const ALL: [Self; 7] = [
        Self::Openrouter,
        Self::Openai,
        Self::Anthropic,
        Self::Groq,
        Self::Elevenlabs,
        Self::Typesafe,
        Self::Custom,
    ];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Openrouter => "openrouter",
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::Groq => "groq",
            Self::Elevenlabs => "elevenlabs",
            Self::Typesafe => "typesafe",
            Self::Custom => "custom",
        }
    }

    pub(super) const fn badge(self) -> &'static str {
        match self {
            Self::Openrouter => "OR",
            Self::Openai => "OA",
            Self::Anthropic => "AN",
            Self::Groq => "GQ",
            Self::Elevenlabs => "EL",
            Self::Typesafe => "TS",
            Self::Custom => "URL",
        }
    }

    pub(super) fn label(self) -> String {
        tr_shared(&format!("api_keys_provider_{}", self.as_str()), &[])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Feature {
    MemorySemantic,
    MemoryDream,
    JevMain,
    JevAux,
    VoiceTranscription,
    VoiceOrg,
    VoiceBriefing,
    VoiceTts,
}

impl Feature {
    const ALL: [Self; 8] = [
        Self::MemorySemantic,
        Self::MemoryDream,
        Self::JevMain,
        Self::JevAux,
        Self::VoiceTranscription,
        Self::VoiceOrg,
        Self::VoiceBriefing,
        Self::VoiceTts,
    ];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::MemorySemantic => "memory_semantic",
            Self::MemoryDream => "memory_dream",
            Self::JevMain => "jev_main",
            Self::JevAux => "jev_aux",
            Self::VoiceTranscription => "voice_transcription",
            Self::VoiceOrg => "voice_org",
            Self::VoiceBriefing => "voice_briefing",
            Self::VoiceTts => "voice_tts",
        }
    }

    pub(super) fn label(self) -> String {
        tr_shared(&format!("api_keys_feature_{}", self.as_str()), &[])
    }

    pub(super) const fn allowed(self) -> &'static [Provider] {
        match self {
            Self::MemorySemantic => &[Provider::Openrouter],
            Self::MemoryDream => &[Provider::Anthropic],
            Self::JevMain => &[Provider::Typesafe, Provider::Openrouter],
            Self::JevAux | Self::VoiceOrg | Self::VoiceBriefing => &[
                Provider::Openrouter,
                Provider::Openai,
                Provider::Groq,
                Provider::Custom,
            ],
            Self::VoiceTranscription => &[
                Provider::Groq,
                Provider::Openrouter,
                Provider::Openai,
                Provider::Elevenlabs,
                Provider::Custom,
            ],
            Self::VoiceTts => &[Provider::Elevenlabs],
        }
    }

    pub(super) const fn settings_page(self) -> Page {
        match self {
            Self::MemorySemantic | Self::MemoryDream => Page::Memory,
            Self::JevMain | Self::JevAux => Page::Jev,
            Self::VoiceTranscription | Self::VoiceOrg | Self::VoiceBriefing | Self::VoiceTts => Page::Voice,
        }
    }

    pub(super) fn from_config_key(key: &str) -> Option<Self> {
        match key {
            "jev_api_key" => Some(Self::JevMain),
            "jev_aux_api_key" => Some(Self::JevAux),
            "groq_api_key" => Some(Self::VoiceTranscription),
            "llm_api_key" => Some(Self::VoiceOrg),
            "llm_briefing_api_key" => Some(Self::VoiceBriefing),
            "elevenlabs_api_key" => Some(Self::VoiceTts),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, serde::Deserialize)]
pub(super) struct Entry {
    pub(super) id: String,
    pub(super) provider: Provider,
    pub(super) name: String,
    #[serde(default)]
    pub(super) base_url: String,
    #[serde(default)]
    pub(super) tail: String,
    #[serde(default)]
    pub(super) usages: Vec<Feature>,
}

impl Entry {
    pub(super) fn option_label(&self, show_provider: bool) -> String {
        let prov = self.provider.label();
        let show = show_provider && !self.name.eq_ignore_ascii_case(&prov);
        if show {
            format!("{} · {prov} (••••{})", self.name, self.tail)
        } else {
            format!("{} (••••{})", self.name, self.tail)
        }
    }

    fn subtitle(&self) -> String {
        let prov = self.provider.label();
        let mut parts = Vec::new();
        if !self.name.eq_ignore_ascii_case(&prov) {
            parts.push(prov);
        }
        if self.provider == Provider::Custom && !self.base_url.is_empty() {
            parts.push(self.base_url.clone());
        }
        parts.push(format!("••••{}", self.tail));
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(super) struct Snapshot {
    #[serde(default)]
    pub(super) keys: Vec<Entry>,
    #[serde(default)]
    pub(super) bindings: BTreeMap<Feature, Option<String>>,
    /// Provedores que este servidor aceita em cada recurso; o servidor antigo aceita menos que a tabela do app.
    #[serde(default)]
    compatibility: BTreeMap<String, Vec<String>>,
}

impl Snapshot {
    pub(super) fn bound_entry(&self, feature: Feature) -> Option<&Entry> {
        let id = self.bindings.get(&feature)?.as_deref()?;
        self.keys.iter().find(|k| k.id == id)
    }

    pub(super) fn compatible(&self, feature: Feature) -> Vec<Entry> {
        let allowed = allowed_providers(Some(feature), Some(self));
        self.keys
            .iter()
            .filter(|k| allowed.contains(&k.provider))
            .cloned()
            .collect()
    }

    fn default_name_for(&self, provider: Provider) -> String {
        let base = provider.label();
        let count = self.keys.iter().filter(|k| k.provider == provider).count();
        if count == 0 {
            base
        } else {
            format!("{base} ({})", count + 1)
        }
    }
}

/// Cache das chaves do servidor ativo, usado pela página central e pelos seletores das outras páginas.
#[derive(Default)]
pub(super) struct ApiKeysState {
    pub(super) connection: u64,
    pub(super) read_gen: u64,
    pub(super) op_gen: u64,
    pub(super) loading: bool,
    pub(super) busy: bool,
    pub(super) stale: bool,
    pub(super) unsupported: bool,
    pub(super) snapshot: Option<Result<Snapshot, String>>,
    pub(super) notice: Option<String>,
    pub(super) error: Option<String>,
    pub(super) error_feature: Option<Feature>,
}

fn parse_snapshot(value: Value) -> Result<Snapshot, Failure> {
    serde_json::from_value(value).map_err(|_| Failure {
        status: None,
        detail: tr("invalid_response"),
        retry_after: None,
        uncertain: false,
        code: None,
    })
}

fn default_provider_for(feature: Option<Feature>, snapshot: Option<&Snapshot>) -> Provider {
    feature
        .and_then(|_| allowed_providers(feature, snapshot).first().copied())
        .unwrap_or(Provider::Openrouter)
}

fn allowed_providers(feature: Option<Feature>, snapshot: Option<&Snapshot>) -> Vec<Provider> {
    let Some(feature) = feature else {
        return Provider::ALL.to_vec();
    };
    match snapshot.and_then(|s| s.compatibility.get(feature.as_str())) {
        Some(names) => names
            .iter()
            .filter_map(|name| Provider::ALL.into_iter().find(|p| p.as_str() == name))
            .collect(),
        None => feature.allowed().to_vec(),
    }
}

fn format_usages(usages: &[Feature]) -> String {
    usages
        .iter()
        .map(|f| f.label())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Formulário modal para criar ou editar uma chave de API.
struct ApiKeyForm {
    api: Api,
    runtime: Arc<Runtime>,
    hangar: WeakEntity<Hangar>,
    editing: Option<Entry>,
    bind_feature: Option<Feature>,
    existing: Option<Snapshot>,
    provider: Provider,
    name: Entity<InputState>,
    base_url: Entity<InputState>,
    secret: Entity<InputState>,
    saving: bool,
    error: Option<String>,
    on_saved: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl ApiKeyForm {
    #[allow(clippy::too_many_arguments)]
    fn new(
        api: Api,
        runtime: Arc<Runtime>,
        hangar: WeakEntity<Hangar>,
        editing: Option<Entry>,
        bind_feature: Option<Feature>,
        existing: Option<Snapshot>,
        on_saved: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let provider = editing
            .as_ref()
            .map(|e| e.provider)
            .unwrap_or_else(|| default_provider_for(bind_feature, existing.as_ref()));
        let default_name = existing
            .as_ref()
            .map(|snap| snap.default_name_for(provider))
            .unwrap_or_else(|| provider.label());
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder(tr_shared("api_keys_name_optional", &[("name", &default_name)]));
            if let Some(entry) = &editing {
                input.set_value(entry.name.clone(), window, cx);
            }
            input
        });
        let base_url = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder(tr_shared("api_keys_base_url_placeholder", &[]));
            if let Some(entry) = &editing {
                if !entry.base_url.is_empty() {
                    input.set_value(entry.base_url.clone(), window, cx);
                }
            }
            input
        });
        let secret = cx.new(|cx| {
            let placeholder = if editing.is_some() {
                tr_shared("api_keys_secret_replace_placeholder", &[])
            } else {
                tr_shared("api_keys_secret_placeholder", &[])
            };
            InputState::new(window, cx).masked(true).placeholder(placeholder)
        });
        Self {
            api,
            runtime,
            hangar,
            editing,
            bind_feature,
            existing,
            provider,
            name,
            base_url,
            secret,
            saving: false,
            error: None,
            on_saved,
        }
    }

    fn set_provider(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        self.provider = provider;
        let default_name = self
            .existing
            .as_ref()
            .map(|snap| snap.default_name_for(provider))
            .unwrap_or_else(|| provider.label());
        self.name.update(cx, |input, cx| {
            input.set_placeholder(
                tr_shared("api_keys_name_optional", &[("name", &default_name)]),
                window,
                cx,
            );
        });
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let name = self.name.read(cx).value().trim().to_owned();
        let base_url = self.base_url.read(cx).value().trim().to_owned();
        let secret = self.secret.read(cx).value().trim().to_owned();

        if self.editing.is_none() && secret.is_empty() {
            self.error = Some(tr_shared("api_keys_secret_placeholder", &[]));
            cx.notify();
            return;
        }
        if self.provider == Provider::Custom
            && !(base_url.starts_with("http://") || base_url.starts_with("https://"))
        {
            self.error = Some(tr_shared("api_keys_base_url_placeholder", &[]));
            cx.notify();
            return;
        }

        let token = self
            .hangar
            .update(cx, |h, _| h.begin_api_key_mutation())
            .ok()
            .flatten();
        let Some((conn, op_gen)) = token else {
            return;
        };

        self.saving = true;
        self.error = None;
        let api = self.api.clone();
        let editing_id = self.editing.as_ref().map(|e| e.id.clone());
        let provider = self.provider;
        let bind_feature = self.bind_feature;
        let on_saved = self.on_saved.clone();
        let runtime = self.runtime.clone();
        let form = cx.entity().downgrade();

        let body = if editing_id.is_some() {
            let mut map = serde_json::Map::new();
            if !name.is_empty() {
                map.insert("name".into(), json!(name));
            }
            if provider == Provider::Custom {
                map.insert("base_url".into(), json!(base_url));
            }
            if !secret.is_empty() {
                map.insert("secret".into(), json!(secret));
            }
            Value::Object(map)
        } else {
            let mut map = serde_json::Map::new();
            map.insert("provider".into(), json!(provider.as_str()));
            if !name.is_empty() {
                map.insert("name".into(), json!(name));
            } else if let Some(snap) = &self.existing {
                // Só envia o padrão calculado quando a lista já foi carregada; sem ela, o servidor calcula com a lista atual.
                map.insert("name".into(), json!(snap.default_name_for(provider)));
            }
            if provider == Provider::Custom {
                map.insert("base_url".into(), json!(base_url));
            }
            map.insert("secret".into(), json!(secret));
            if let Some(feature) = bind_feature {
                map.insert("bind_feature".into(), json!(feature.as_str()));
            }
            Value::Object(map)
        };

        let request = async move {
            if let Some(id) = editing_id {
                api.server_send(reqwest::Method::PATCH, &["api-keys", &id], Some(body), 15)
                    .await
            } else {
                api.server_send(reqwest::Method::POST, &["api-keys"], Some(body), 15)
                    .await
            }
        };
        // A volta é do Hangar, não do formulário: fechar o diálogo no meio não pode deixar as chaves ocupadas.
        let _ = self.hangar.update(cx, |_, cx| {
            run(&runtime, request, window, cx, move |h: &mut Hangar, result, window, cx| {
                match result.and_then(parse_snapshot) {
                    Ok(snapshot) => {
                        let notice = match bind_feature {
                            Some(feature) => tr_shared(
                                "api_keys_bound_notice",
                                &[("feature", &feature.label())],
                            ),
                            None => tr_shared("api_keys_saved_notice", &[]),
                        };
                        if h.finish_api_key_mutation_ok(conn, op_gen, snapshot, Some(notice), window, cx)
                            && let Some(cb) = on_saved
                        {
                            window.defer(cx, move |window, cx| cb(window, cx));
                        }
                        if form.upgrade().is_some() {
                            window.close_dialog(cx);
                        }
                    }
                    Err(error) => {
                        let text = if error.code.as_deref() == Some("api_key_rejected") {
                            tr_shared("api_keys_rejected", &[("provider", &provider.label())])
                        } else {
                            Hangar::fetch_failure(&error)
                        };
                        // Com o diálogo já fechado, a falha aparece no seletor ou na página das chaves.
                        let closed = form
                            .update(cx, |form, cx| {
                                form.saving = false;
                                form.error = Some(text.clone());
                                cx.notify();
                            })
                            .is_err();
                        h.finish_api_key_mutation_err(conn, op_gen, closed.then_some(text), bind_feature, cx);
                    }
                }
            });
        });
        cx.notify();
    }
}

impl Render for ApiKeyForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let off = self.saving;
        let allowed = allowed_providers(self.bind_feature, self.existing.as_ref());
        let editing = self.editing.clone();
        let provider = self.provider;
        let field = |label: String, control: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .child(control)
        };

        let provider_control = if editing.is_some() || allowed.len() == 1 {
            div()
                .px_3()
                .py(px(7.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::inset())
                .text_color(theme::muted())
                .child(provider.label())
                .into_any_element()
        } else {
            let weak = cx.entity().downgrade();
            Button::new("api-key-form-provider")
                .outline()
                .small()
                .w_full()
                .disabled(off)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(provider.label())
                        .child(chrome::small_icon(IconName::ChevronDown, 14., theme::muted())),
                )
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    let mut menu = sidebar::menu_style(menu).min_w(px(260.));
                    for &p in &allowed {
                        let weak = weak.clone();
                        menu = menu.item(
                            PopupMenuItem::new(p.label())
                                .checked(p == provider)
                                .on_click(move |_, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.set_provider(p, window, cx)
                                    });
                                }),
                        );
                    }
                    menu
                })
                .into_any_element()
        };

        let save_label = if editing.is_some() {
            tr_shared("api_keys_save_changes", &[])
        } else if self.bind_feature.is_some() {
            tr_shared("api_keys_save_and_bind", &[])
        } else {
            tr_shared("api_keys_save", &[])
        };

        let rotate_notice = editing
            .as_ref()
            .filter(|e| !e.usages.is_empty())
            .map(|e| {
                settings_alert_banner(
                    theme::Alert::Warning,
                    tr_shared("api_keys_rotate_notice", &[("uses", &format_usages(&e.usages))]),
                )
            });

        div()
            .id("api-key-form")
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(13.))
            .child(field(tr_shared("api_keys_provider", &[]), provider_control))
            .when(provider == Provider::Custom, |el| {
                el.child(field(
                    tr_shared("api_keys_base_url", &[]),
                    Input::new(&self.base_url)
                        .small()
                        .disabled(off)
                        .aria_label(tr_shared("api_keys_base_url", &[]))
                        .into_any_element(),
                ))
            })
            .child(field(
                tr_shared(
                    if editing.is_some() {
                        "api_keys_secret_replace"
                    } else {
                        "api_keys_secret"
                    },
                    &[],
                ),
                Input::new(&self.secret)
                    .small()
                    .mask_toggle()
                    .disabled(off)
                    .aria_label(tr_shared("api_keys_secret", &[]))
                    .into_any_element(),
            ))
            .when(editing.is_none(), |el| {
                el.child(muted(tr_shared("api_keys_secret_hint", &[])).text_size(px(12.)))
            })
            .child(field(
                tr_shared("api_keys_name", &[]),
                Input::new(&self.name)
                    .small()
                    .disabled(off)
                    .aria_label(tr_shared("api_keys_name", &[]))
                    .into_any_element(),
            ))
            .when(editing.is_some(), |el| {
                el.child(muted(tr_shared("api_keys_name_rename_hint", &[])).text_size(px(12.)))
            })
            .children(rotate_notice)
            .children(self.error.clone().map(|err| alert_banner("api-key-form-error", err)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        Button::new("api-key-form-cancel")
                            .ghost()
                            .small()
                            .label(tr("cancel"))
                            .disabled(off)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("api-key-form-save")
                            .primary()
                            .small()
                            .label(save_label)
                            .loading(off)
                            .disabled(off)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

/// Modal de confirmação de exclusão, avisando os recursos que serão desvinculados.
struct ApiKeyDeleteDialog {
    api: Api,
    runtime: Arc<Runtime>,
    hangar: WeakEntity<Hangar>,
    entry: Entry,
    deleting: bool,
    error: Option<String>,
}

impl ApiKeyDeleteDialog {
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.deleting {
            return;
        }
        let token = self
            .hangar
            .update(cx, |h, _| h.begin_api_key_mutation())
            .ok()
            .flatten();
        let Some((conn, op_gen)) = token else {
            return;
        };
        self.deleting = true;
        self.error = None;
        let api = self.api.clone();
        let id = self.entry.id.clone();
        let runtime = self.runtime.clone();
        let dialog = cx.entity().downgrade();
        let request = async move {
            api.server_send(reqwest::Method::DELETE, &["api-keys", &id], None, 15)
                .await
        };
        let _ = self.hangar.update(cx, |_, cx| {
            run(&runtime, request, window, cx, move |h: &mut Hangar, result, window, cx| {
                match result.and_then(parse_snapshot) {
                    Ok(snapshot) => {
                        let notice = tr_shared("api_keys_deleted_notice", &[]);
                        h.finish_api_key_mutation_ok(conn, op_gen, snapshot, Some(notice), window, cx);
                        if dialog.upgrade().is_some() {
                            window.close_dialog(cx);
                        }
                    }
                    Err(error) => {
                        let text = Hangar::fetch_failure(&error);
                        let closed = dialog
                            .update(cx, |dialog, cx| {
                                dialog.deleting = false;
                                dialog.error = Some(text.clone());
                                cx.notify();
                            })
                            .is_err();
                        h.finish_api_key_mutation_err(conn, op_gen, closed.then_some(text), None, cx);
                    }
                }
            });
        });
        cx.notify();
    }
}

impl Render for ApiKeyDeleteDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let off = self.deleting;
        let in_use = !self.entry.usages.is_empty();
        let body = if in_use {
            settings_alert_banner(
                theme::Alert::Warning,
                tr_shared("api_keys_delete_in_use", &[("uses", &format_usages(&self.entry.usages))]),
            )
            .into_any_element()
        } else {
            muted(tr_shared("api_keys_delete_unused", &[])).into_any_element()
        };
        let confirm_label = tr_shared(
            if in_use {
                "api_keys_delete_unbind_confirm"
            } else {
                "api_keys_delete_confirm"
            },
            &[],
        );

        div()
            .id("api-key-delete-dialog")
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(13.))
            .child(body)
            .children(self.error.clone().map(|err| alert("api-key-delete-error", err)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .child(
                        Button::new("api-key-delete-cancel")
                            .ghost()
                            .small()
                            .label(tr("cancel"))
                            .disabled(off)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("api-key-delete-confirm")
                            .danger()
                            .small()
                            .label(confirm_label)
                            .loading(off)
                            .disabled(off)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}

/// A chave ligada a um recurso como o seletor a mostra.
pub(super) struct ApiKeyView {
    /// "nome (••••abcd)"; nenhuma ligada, `None`.
    pub(super) label: Option<String>,
    /// "nome ••••abcd", para a linha que já diz o provedor no título.
    pub(super) short: Option<String>,
    pub(super) loading: bool,
    pub(super) load_failed: bool,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
}

impl Hangar {
    /// Bloqueia edição manual do segredo legado enquanto houver vínculo ativo ou o estado central ainda for desconhecido.
    /// Só libera edição manual quando o servidor não oferece o cadastro (404) ou quando o snapshot confirma ausência de vínculo.
    pub(super) fn blocks_manual_secret(&self, feature: Feature) -> bool {
        if self.api.is_none() {
            return false;
        }
        if self.api_keys.connection != self.connection {
            return true;
        }
        if self.api_keys.unsupported {
            return false;
        }
        if self.api_keys.loading {
            return true;
        }
        match &self.api_keys.snapshot {
            Some(Ok(snapshot)) => snapshot.bound_entry(feature).is_some(),
            None | Some(Err(_)) => true,
        }
    }

    fn begin_api_key_mutation(&mut self) -> Option<(u64, u64)> {
        if self.api_keys.connection != self.connection {
            self.api_keys.connection = self.connection;
            self.api_keys.snapshot = None;
            self.api_keys.busy = false;
            self.api_keys.stale = false;
            self.api_keys.unsupported = false;
            self.api_keys.notice = None;
        }
        if self.api_keys.busy {
            return None;
        }
        self.api_keys.op_gen = self.api_keys.op_gen.wrapping_add(1);
        self.api_keys.busy = true;
        self.api_keys.error = None;
        self.api_keys.error_feature = None;
        Some((self.connection, self.api_keys.op_gen))
    }

    fn finish_api_key_mutation_ok(
        &mut self,
        conn: u64,
        op_gen: u64,
        snapshot: Snapshot,
        notice: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.connection != conn || self.api_keys.op_gen != op_gen {
            return false;
        }
        self.api_keys.connection = self.connection;
        // Invalida qualquer GET iniciado antes desta mutação confirmada.
        self.api_keys.read_gen = self.api_keys.read_gen.wrapping_add(1);
        self.api_keys.loading = false;
        self.api_keys.busy = false;
        self.api_keys.stale = false;
        self.api_keys.unsupported = false;
        self.api_keys.error = None;
        self.api_keys.error_feature = None;
        self.api_keys.notice = notice;
        let bound_features: Vec<Feature> = Feature::ALL
            .into_iter()
            .filter(|&f| snapshot.bound_entry(f).is_some())
            .collect();
        self.api_keys.snapshot = Some(Ok(snapshot));
        self.unstage_bound_secret_drafts(&bound_features, window, cx);
        // Recarrega a configuração do servidor quando já estiver aberta ou carregando, para refletir as chaves propagadas.
        self.reload_server_config_if_loaded(cx);
        cx.notify();
        true
    }

    fn finish_api_key_mutation_err(
        &mut self,
        conn: u64,
        op_gen: u64,
        error: Option<String>,
        feature: Option<Feature>,
        cx: &mut Context<Self>,
    ) {
        if self.connection != conn || self.api_keys.op_gen != op_gen {
            return;
        }
        self.api_keys.busy = false;
        if let Some(err) = error {
            self.api_keys.error = Some(err);
            self.api_keys.error_feature = feature;
        }
        cx.notify();
    }

    pub(super) fn ensure_api_keys_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.api.is_none() {
            return;
        }
        if self.api_keys.connection == self.connection
            && (self.api_keys.loading || (self.api_keys.snapshot.is_some() && !self.api_keys.stale))
        {
            return;
        }
        self.load_api_keys(window, cx);
    }

    pub(super) fn load_api_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.api_keys.connection != self.connection {
            // Troca de servidor descarta snapshot, avisos e estado de operação da conexão anterior.
            self.api_keys.connection = self.connection;
            self.api_keys.snapshot = None;
            self.api_keys.busy = false;
            self.api_keys.op_gen = self.api_keys.op_gen.wrapping_add(1);
            self.api_keys.unsupported = false;
            self.api_keys.notice = None;
        }
        self.api_keys.stale = false;
        self.api_keys.read_gen = self.api_keys.read_gen.wrapping_add(1);
        let read_gen = self.api_keys.read_gen;
        self.api_keys.loading = true;
        self.api_keys.error = None;
        self.api_keys.error_feature = None;
        let conn = self.connection;
        run(
            &self.runtime,
            async move { api.server_read(&["api-keys"], &[], 15).await },
            window,
            cx,
            move |this: &mut Self, result, _, _| {
                if this.connection != conn || this.api_keys.read_gen != read_gen {
                    return;
                }
                this.api_keys.loading = false;
                match result.and_then(parse_snapshot) {
                    Ok(snapshot) => {
                        this.api_keys.unsupported = false;
                        this.api_keys.snapshot = Some(Ok(snapshot));
                    }
                    Err(error) => {
                        if error.status == Some(404) {
                            this.api_keys.unsupported = true;
                        }
                        let msg = Hangar::fetch_failure(&error);
                        if matches!(this.api_keys.snapshot, Some(Ok(_))) {
                            // Revalidação em segundo plano falhou: preserva o último snapshot válido.
                            this.api_keys.error = Some(msg);
                            this.api_keys.error_feature = None;
                        } else {
                            this.api_keys.snapshot = Some(Err(msg));
                        }
                    }
                }
            },
        );
        cx.notify();
    }

    pub(super) fn open_api_key_form(
        &mut self,
        editing: Option<Entry>,
        bind_feature: Option<Feature>,
        on_saved: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.api_keys.connection == self.connection && self.api_keys.busy {
            return;
        }
        let existing = (self.api_keys.connection == self.connection)
            .then(|| {
                self.api_keys
                    .snapshot
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .cloned()
            })
            .flatten();
        let title = if editing.is_some() {
            tr_shared("api_keys_edit_title", &[])
        } else if let Some(feature) = bind_feature {
            tr_shared("api_keys_new_for", &[("feature", &feature.label())])
        } else {
            tr_shared("api_keys_new", &[])
        };
        let (runtime, hangar) = (self.runtime.clone(), cx.entity().downgrade());
        let form = cx.new(|cx| {
            ApiKeyForm::new(
                api,
                runtime,
                hangar,
                editing,
                bind_feature,
                existing,
                on_saved,
                window,
                cx,
            )
        });
        let first = form.read(cx).secret.clone();
        #[cfg(debug_assertions)]
        let demo = form.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            popup::dialog(dialog)
                .w(px(460.))
                .title(title.clone())
                .child(form.clone())
        });
        window.on_next_frame(move |window, cx| {
            first.update(cx, |input, cx| input.focus(window, cx))
        });
        // Só para fotografar: a galeria salva uma chave falsa, e a fixture a recusa.
        #[cfg(debug_assertions)]
        if std::env::var("HANGAR_TRANSCRIPTION_MODELS_DEMO").as_deref() == Ok("key-rejected") {
            window.defer(cx, move |window, cx| {
                demo.update(cx, |form, cx| {
                    form.set_provider(Provider::Openrouter, window, cx);
                    form.secret.update(cx, |input, cx| input.set_value("chave-de-exemplo-2026", window, cx));
                    form.save(window, cx);
                })
            });
        }
    }

    fn open_api_key_delete(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.api_keys.connection == self.connection && self.api_keys.busy {
            return;
        }
        let title = tr_shared("api_keys_delete_title", &[]);
        let (runtime, hangar) = (self.runtime.clone(), cx.entity().downgrade());
        let dialog_body = cx.new(|_| ApiKeyDeleteDialog {
            api,
            runtime,
            hangar,
            entry,
            deleting: false,
            error: None,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            popup::dialog(dialog)
                .w(px(440.))
                .title(title.clone())
                .child(dialog_body.clone())
        });
    }

    pub(super) fn bind_api_key_for_feature(
        &mut self,
        feature: Feature,
        key_id: Option<String>,
        on_done: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some((conn, op_gen)) = self.begin_api_key_mutation() else {
            return;
        };
        let feat = feature.as_str().to_owned();
        let unbinding = key_id.is_none();
        run(
            &self.runtime,
            async move {
                api.server_send(
                    reqwest::Method::PUT,
                    &["api-keys", "bindings", &feat],
                    Some(json!({ "key_id": key_id })),
                    15,
                )
                .await
            },
            window,
            cx,
            move |this: &mut Self, result, window, cx| {
                match result.and_then(parse_snapshot) {
                    Ok(snapshot) => {
                        let notice = tr_shared(
                            if unbinding {
                                "api_keys_unbound_notice"
                            } else {
                                "api_keys_bound_notice"
                            },
                            &[("feature", &feature.label())],
                        );
                        if this.finish_api_key_mutation_ok(
                            conn,
                            op_gen,
                            snapshot,
                            Some(notice),
                            window,
                            cx,
                        ) {
                            if let Some(cb) = &on_done {
                                cb(window, cx);
                            }
                        }
                    }
                    Err(error) => {
                        this.finish_api_key_mutation_err(
                            conn,
                            op_gen,
                            Some(Hangar::fetch_failure(&error)),
                            Some(feature),
                            cx,
                        );
                    }
                }
            },
        );
        cx.notify();
    }

    /// Seletor reutilizável de chave compatível para Memória, Sonho, Jev e Voz (cobre os 4 estados).
    pub(super) fn render_api_key_picker(
        &self,
        id: &'static str,
        feature: Feature,
        none_label: String,
        on_done: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = self.api_key_view(feature);
        let trigger_text = if view.loading {
            tr("loading")
        } else if view.load_failed {
            tr_shared("api_keys_error_load", &[])
        } else {
            view.label.clone().unwrap_or_else(|| none_label.clone())
        };
        let trigger = Button::new(SharedString::from(id))
            .outline()
            .small()
            .disabled(view.busy || view.loading || self.api.is_none())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .max_w(px(380.))
                    .child(chrome::small_icon(IconName::Key, 13., theme::muted()))
                    .child(div().flex_1().min_w_0().truncate().child(trigger_text))
                    .child(chrome::small_icon(IconName::ChevronDown, 12., theme::muted())),
            )
            .dropdown_menu_with_anchor(Anchor::TopRight, self.api_key_menu(feature, none_label, on_done, cx));

        if let Some(err) = view.error {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(trigger)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::danger())
                        .whitespace_normal()
                        .child(err),
                )
                .into_any_element()
        } else {
            trigger.into_any_element()
        }
    }

    /// A lista de chaves lida desta conexão; a de outra conexão não vale aqui.
    fn api_keys_here(&self) -> Option<&Result<Snapshot, String>> {
        (self.api_keys.connection == self.connection).then_some(self.api_keys.snapshot.as_ref()).flatten()
    }

    /// O que o seletor sabe da chave do recurso, para quem desenha o próprio gatilho.
    pub(super) fn api_key_view(&self, feature: Feature) -> ApiKeyView {
        let here = self.api_keys_here();
        let load_error = here.and_then(|r| r.as_ref().err()).cloned();
        let snapshot = here.and_then(|r| r.as_ref().ok());
        let loading = self.api.is_some() && (self.api_keys.loading || here.is_none());
        let multi = allowed_providers(Some(feature), snapshot).len() > 1;
        let bound = snapshot.and_then(|s| s.bound_entry(feature));
        let label = bound.map(|e| e.option_label(multi));
        let short = bound.map(|e| format!("{} ••••{}", e.name, e.tail));
        let load_failed = load_error.is_some();
        let error = if self.api_keys.error_feature == Some(feature) { self.api_keys.error.clone() } else { load_error };
        ApiKeyView { label, short, loading, load_failed, busy: self.api_keys.busy, error }
    }

    /// O menu do seletor: nenhuma, as chaves compatíveis, adicionar e gerenciar.
    pub(super) fn api_key_menu(
        &self,
        feature: Feature,
        none_label: String,
        on_done: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
        cx: &mut Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let here = self.api_keys_here();
        let snapshot = here.and_then(|r| r.as_ref().ok());
        let has_load_error = here.is_some_and(|r| r.is_err());
        let current_id = snapshot.and_then(|s| s.bound_entry(feature)).map(|e| e.id.clone());
        let compat = snapshot.map(|s| s.compatible(feature)).unwrap_or_default();
        let allowed = allowed_providers(Some(feature), snapshot);
        let multi = allowed.len() > 1;
        let add_label = if allowed.len() == 1 {
            tr_shared(
                "api_keys_add_provider_inline",
                &[("provider", &allowed[0].label())],
            )
        } else {
            tr_shared("api_keys_add_inline", &[])
        };
        let manage_label = tr_shared("api_keys_select_manage", &[]);
        let empty_hint = tr_shared("api_keys_empty_hint", &[]);
        let retry_label = tr("retry");
        let weak = cx.entity().downgrade();
        move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(280.));
                if has_load_error {
                    let weak_retry = weak.clone();
                    menu = menu.item(PopupMenuItem::new(retry_label.clone()).on_click(
                        move |_, window, cx| {
                            let _ = weak_retry.update(cx, |this, cx| this.load_api_keys(window, cx));
                        },
                    ));
                    menu = menu.separator();
                } else {
                    let weak_none = weak.clone();
                    let cb_none = on_done.clone();
                    menu = menu.item(
                        PopupMenuItem::new(none_label.clone())
                            .checked(current_id.is_none())
                            .on_click(move |_, window, cx| {
                                let _ = weak_none.update(cx, |this, cx| {
                                    this.bind_api_key_for_feature(
                                        feature,
                                        None,
                                        cb_none.clone(),
                                        window,
                                        cx,
                                    )
                                });
                            }),
                    );
                    menu = menu.separator();
                    if compat.is_empty() {
                        menu = menu.item(PopupMenuItem::new(empty_hint.clone()).disabled(true));
                    } else {
                        for entry in &compat {
                            let selected = current_id.as_deref() == Some(entry.id.as_str());
                            let key_id = entry.id.clone();
                            let label = entry.option_label(multi);
                            let weak_item = weak.clone();
                            let cb_item = on_done.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .checked(selected)
                                    .on_click(move |_, window, cx| {
                                        let _ = weak_item.update(cx, |this, cx| {
                                            this.bind_api_key_for_feature(
                                                feature,
                                                Some(key_id.clone()),
                                                cb_item.clone(),
                                                window,
                                                cx,
                                            )
                                        });
                                    }),
                            );
                        }
                    }
                    menu = menu.separator();
                }
                let weak_add = weak.clone();
                let cb_add = on_done.clone();
                menu = menu.item(PopupMenuItem::new(add_label.clone()).on_click(
                    move |_, window, cx| {
                        let _ = weak_add.update(cx, |this, cx| {
                            this.open_api_key_form(
                                None,
                                Some(feature),
                                cb_add.clone(),
                                window,
                                cx,
                            )
                        });
                    },
                ));
                let weak_manage = weak.clone();
                menu = menu.item(PopupMenuItem::new(manage_label.clone()).on_click(
                    move |_, window, cx| {
                        let _ = weak_manage.update(cx, |this, cx| {
                            this.open_settings(Page::ApiKeys, window, cx)
                        });
                    },
                ));
                menu
        }
    }

    /// Página "Chaves de API" dentro da navegação lateral de Configurações.
    pub(super) fn render_api_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let Some(_) = self.api else {
            return SettingsPage::new(
                PageHeader::new(Page::ApiKeys.title()).lead(tr_shared("api_keys_subtitle", &[])),
                muted(tr("settings_offline")),
            );
        };
        self.ensure_api_keys_loaded(window, cx);

        let busy = self.api_keys.connection == self.connection && self.api_keys.busy;
        let add = Button::new("api-keys-new")
            .primary()
            .small()
            .icon(IconName::Plus)
            .label(tr_shared("api_keys_new", &[]))
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_api_key_form(None, None, None, window, cx)
            }));

        let mut header = PageHeader::new(Page::ApiKeys.title())
            .lead(tr_shared("api_keys_subtitle", &[]))
            .action(add);
        if let Some(error) = self.api_keys.error.clone() {
            header = header.note(alert_banner("api-keys-action-error", error));
        } else if let Some(notice) = self.api_keys.notice.clone() {
            header = header.note(settings_alert_banner(theme::Alert::Info, notice));
        }

        let body: AnyElement = match &self.api_keys.snapshot {
            None => settings_box()
                .child(div().p_4().child(muted(tr("loading"))))
                .into_any_element(),
            Some(Err(err)) => settings_box()
                .child(
                    div()
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(alert_banner("api-keys-load-error", err.clone()))
                        .child(
                            div().flex().child(
                                Button::new("api-keys-retry")
                                    .outline()
                                    .small()
                                    .label(tr("retry"))
                                    .loading(self.api_keys.loading)
                                    .disabled(self.api_keys.loading)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.load_api_keys(window, cx)
                                    })),
                            ),
                        ),
                )
                .into_any_element(),
            Some(Ok(snapshot)) => {
                let list_box = if snapshot.keys.is_empty() {
                    settings_box().child(
                        div()
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr_shared("api_keys_empty_title", &[])),
                            )
                            .child(muted(tr_shared("api_keys_empty_hint", &[])))
                            .child(
                                div().pt_2().child(
                                    Button::new("api-keys-empty-add")
                                        .primary()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label(tr_shared("api_keys_new", &[]))
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_api_key_form(None, None, None, window, cx)
                                        })),
                                ),
                            ),
                    )
                } else {
                    let mut card = settings_box();
                    for entry in snapshot.keys.clone() {
                        let edit_entry = entry.clone();
                        let delete_entry = entry.clone();
                        let edit_id = SharedString::from(format!("api-key-edit-{}", entry.id));
                        let del_id = SharedString::from(format!("api-key-del-{}", entry.id));
                        let usages_row = if entry.usages.is_empty() {
                            div().mt(px(6.)).flex().child(chip(
                                tr_shared("api_keys_unused", &[]),
                                theme::muted(),
                                theme::inset(),
                            ))
                        } else {
                            let mut chips = div().mt(px(6.)).flex().flex_wrap().gap(px(6.));
                            for &feature in &entry.usages {
                                let target_page = feature.settings_page();
                                let chip_id = SharedString::from(format!(
                                    "api-key-use-{}-{}",
                                    entry.id,
                                    feature.as_str()
                                ));
                                chips = chips.child(
                                    Button::new(chip_id)
                                        .outline()
                                        .xsmall()
                                        .label(feature.label())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_settings(target_page, window, cx)
                                        })),
                                );
                            }
                            chips
                        };
                        card = card.child(
                            div()
                                .mt(px(-1.))
                                .border_t_1()
                                .border_color(theme::border())
                                .px_4()
                                .py(px(14.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(14.))
                                .hover(|el| el.bg(theme::hover()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_start()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .size(px(36.))
                                                .flex_shrink_0()
                                                .rounded(px(9.))
                                                .border_1()
                                                .border_color(theme::border())
                                                .bg(theme::inset())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .font_family(theme::MONO)
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .child(entry.provider.badge()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(entry.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(theme::MONO)
                                                        .text_xs()
                                                        .text_color(theme::muted())
                                                        .whitespace_normal()
                                                        .child(entry.subtitle()),
                                                )
                                                .child(usages_row),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Button::new(edit_id)
                                                .ghost()
                                                .small()
                                                .icon(IconName::SquarePen)
                                                .label(tr("accounts_edit"))
                                                .disabled(busy)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_api_key_form(
                                                        Some(edit_entry.clone()),
                                                        None,
                                                        None,
                                                        window,
                                                        cx,
                                                    )
                                                })),
                                        )
                                        .child(
                                            Button::new(del_id)
                                                .ghost()
                                                .small()
                                                .icon(IconName::Trash)
                                                .disabled(busy)
                                                .accessibility_label(tr_shared(
                                                    "api_keys_delete_confirm",
                                                    &[],
                                                ))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_api_key_delete(
                                                        delete_entry.clone(),
                                                        window,
                                                        cx,
                                                    )
                                                })),
                                        ),
                                ),
                        );
                    }
                    card
                };

                let migration_note = self.mark(
                    settings_box().child(section_head(
                        IconName::RefreshCw,
                        tr_shared("api_keys_migration_title", &[]),
                        Some(tr_shared("api_keys_migration_hint", &[])),
                        None,
                        px(16.),
                    )),
                    "api_keys_migration_title",
                );

                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(list_box)
                    .child(migration_note)
                    .into_any_element()
            }
        };

        SettingsPage::new(header, body)
    }
}

#[cfg(test)]
mod tests {
    use super::{Feature, Provider, Snapshot, allowed_providers, default_provider_for};

    #[test]
    fn the_server_says_which_providers_each_feature_takes() {
        let old: Snapshot = serde_json::from_value(serde_json::json!({"keys": [], "bindings": {},
            "compatibility": {"voice_transcription": ["groq", "novo", "openai"]}})).unwrap();
        let voice = Some(Feature::VoiceTranscription);
        assert_eq!(allowed_providers(voice, Some(&old)), [Provider::Groq, Provider::Openai], "o que o app não conhece fica de fora");
        assert_eq!(default_provider_for(voice, Some(&old)), Provider::Groq);
        assert!(allowed_providers(voice, Some(&Snapshot::default())).contains(&Provider::Openrouter), "sem a tabela, vale a do app");
    }
}
