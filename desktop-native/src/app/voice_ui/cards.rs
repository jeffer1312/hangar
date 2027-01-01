//! Peças do cartão da voz: quem fala, o que a voz lembra, o que ela fez e o aviso do que ela disse e não fez.
use super::*;

/// Um fornecedor da voz e, quando não está pronto, o motivo.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(in crate::app) struct ProviderRow { id: String, available: bool, #[serde(default)] reason: Option<String> }

/// `providers` da resposta; vazio no servidor antigo e para o convidado, que não escolhe.
pub(super) fn provider_rows(body: &Value) -> Vec<ProviderRow> { serde_json::from_value(body["providers"].clone()).unwrap_or_default() }

/// O servidor tem alguma voz para oferecer, ou uma que só espera a conta do Google (login, Termos ou a conferência dela).
pub(super) fn voice_offered(body: &Value, rows: &[ProviderRow]) -> bool {
    body["codex"] == true || body["settings"]["provider"] == GOOGLE
        || rows.iter().any(|p| p.id == GOOGLE && (p.available || matches!(p.reason.as_deref(), Some("google_signed_out" | "google_terms" | "google_checking"))))
}

/// A chamada pode cair na voz do Google, mesmo com o Codex escolhido aqui.
pub(super) fn google_available(rows: &[ProviderRow]) -> bool { rows.iter().any(|p| p.id == GOOGLE && p.available) }

/// O login do Google ainda não respondeu: vale ler de novo.
pub(super) fn google_checking(rows: &[ProviderRow]) -> bool { rows.iter().any(|p| p.reason.as_deref() == Some("google_checking")) }

/// Motivo que esta versão não conhece fica sem texto.
fn reason_text(reason: &str) -> Option<String> {
    Some(match reason {
        "codex_missing" => tr_shared("live_voice_error_codex_missing", &[]),
        "no_account" => tr_shared("live_voice_error_no_account", &[]),
        "google_missing" => tr_shared("live_voice_error_google_missing", &[]),
        "google_signed_out" => tr_shared("live_voice_error_google_signed_out", &[]),
        "google_terms" => tr_shared("live_voice_error_google_terms", &[]),
        "google_checking" => tr_shared("live_voice_google_checking", &[]),
        _ => return None,
    })
}

/// Cartão de uma voz: marca, nome, de quem é a conta e a escolha.
pub(crate) fn provider_card(google: bool, lines: Vec<String>, on: bool, available: bool, cx: &App) -> Button {
    let (id, name) = if google { ("voice-provider-google", "Google") } else { ("voice-provider-codex", "Codex") };
    let mark = if google { img(crate::app::sign_in::google_logo()).size(px(18.)).flex_shrink_0().into_any_element() }
        else { chrome::provider_glyph("codex", 18.).into_any_element() };
    let spoken = std::iter::once(name.to_owned()).chain(lines.iter().cloned()).collect::<Vec<_>>().join(", ");
    let check = div().size(px(16.)).flex_shrink_0().rounded_full().border_1().flex().items_center().justify_center()
        .border_color(if on { theme::accent() } else { theme::border_strong() }).when(on, |el| el.bg(theme::accent()))
        .when(on, |el| el.child(chrome::small_icon(IconName::Check, 11., theme::on_accent())));
    let face = div().w_full().min_h(px(76.)).p(px(10.)).rounded(px(9.)).border_1().flex().flex_col().gap(px(3.))
        .border_color(if on { theme::accent() } else { theme::border() }).when(!available && !on, |el| el.opacity(0.55))
        .child(div().flex().items_center().gap(px(8.)).child(mark)
            .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name)).child(check))
        .children(lines.into_iter().map(|line| div().text_xs().text_color(theme::muted()).whitespace_normal().child(line)));
    let fill = if on { theme::accent_dim() } else { transparent_black() };
    Button::new(id).role(Role::RadioButton).aria_selected(on).accessibility_label(spoken)
        .custom(ButtonCustomVariant::new(cx).color(fill).foreground(theme::text()).hover(if on { fill } else { theme::hover() }).active(theme::hover()))
        .flex_1().min_w_0().h_auto().p(px(0.)).rounded(px(9.)).child(face)
}

pub(crate) fn provider_track(codex: Button, google: Button) -> Div { div().flex().items_stretch().gap(px(8.)).child(codex).child(google) }

/// A sessão de que o item fala; `server` vazio é a máquina da voz.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(crate) struct VoiceSession { #[serde(default)] pub(super) server: String, pub(super) name: String }

/// O que a voz fez nesta chamada, do mais novo ao mais velho.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(crate) struct DoneItem {
    #[serde(default)] pub(crate) id: u64,
    pub(crate) text: String,
    #[serde(default)] pub(crate) asked: Option<String>,
    pub(crate) at: i64,
    #[serde(default)] pub(crate) session: Option<VoiceSession>,
}

/// A ação sobre uma sessão que corre agora. Servidor antigo não a manda.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(in crate::app) struct Doing { pub(super) id: u64, pub(super) text: String, #[serde(default)] pub(super) session: Option<VoiceSession>, #[serde(default)] action: Option<String> }

impl Doing {
    /// A sessão está sendo fechada: a linha dela acende em vermelho.
    pub(super) fn closes(&self) -> bool { self.action.as_deref() == Some("close") }
}

pub(super) fn parse_doing(state: &Value) -> Option<Doing> { serde_json::from_value(state["doing"].clone()).ok() }

/// A voz disse que fez e não fez. Sem `action`, só dá para dispensar o aviso.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(in crate::app) struct Unfulfilled { id: u64, text: String, #[serde(default)] action: Option<String>, dismiss: String, #[serde(default)] session: Option<VoiceSession> }

impl Unfulfilled {
    pub(super) fn text(&self) -> &str { &self.text }
    pub(super) fn session(&self) -> Option<&VoiceSession> { self.session.as_ref() }
    /// O número do aviso, o rótulo de fazer agora (se dá) e o de dispensar.
    pub(super) fn buttons(&self) -> (u64, Option<String>, String) { (self.id, self.action.clone(), self.dismiss.clone()) }
}

/// Item que não se lê sai sozinho, sem levar a lista.
pub(super) fn parse_done(state: &Value) -> Vec<DoneItem> {
    state["done"].as_array().into_iter().flatten().filter_map(|item| serde_json::from_value(item.clone()).ok()).collect()
}

pub(super) fn parse_unfulfilled(state: &Value) -> Option<Unfulfilled> { serde_json::from_value(state["unfulfilled"].clone()).ok() }

pub(crate) fn done_rows(items: &[DoneItem]) -> Div {
    div().flex().flex_col().children(items.iter().enumerate().map(|(n, item)| {
        let asked = item.asked.as_deref().filter(|t| !t.trim().is_empty()).map(|text| tr_shared("live_voice_done_asked", &[("text", text)]));
        let clock = visual::model::clock(item.at as u64);
        let spoken = [Some(item.text.clone()), asked.clone(), Some(clock.clone())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        div().id(SharedString::from(format!("voice-done-{n}"))).role(Role::ListItem).aria_label(spoken)
            .flex().items_start().gap(px(8.)).py(px(6.)).when(n > 0, |el| el.border_t_1().border_color(theme::border()))
            .child(div().pt(px(1.)).flex_shrink_0().child(chrome::small_icon(IconName::CircleCheck, 14., theme::success())))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.))
                .child(div().text_xs().text_color(theme::text()).whitespace_normal().child(item.text.clone()))
                .children(asked.map(|line| div().text_size(px(11.)).text_color(theme::faint()).whitespace_normal().child(line))))
            .child(div().flex_shrink_0().text_size(px(11.)).text_color(theme::faint()).child(clock))
    }))
}

pub(crate) fn done_card(list: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(2.)).p(px(10.)).rounded(px(9.)).border_1().border_color(theme::border())
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(tr_shared("live_voice_done_title", &[])))
        .child(list)
}

/// O que a voz lembra: o arquivo dela e, com a Memória do Hangar ligada, também o resumo das notas (lugar, título). `file` vazio de
/// leitura (`None`) só com o resumo na tela: sozinho, o arquivo que não abre é a falha da área inteira.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct VoiceMemory { pub(super) hangar: Option<Vec<(String, String)>>, pub(super) file: Option<Vec<Value>> }

/// Servidor sem a Memória, ou que não a abre a quem pede: vale o arquivo da voz.
fn memory_closed(status: Option<u16>) -> bool { matches!(status, Some(401 | 403 | 404 | 405)) }

/// Os lugares do resumo que têm nota: (lugar, rótulo, quantas).
fn summary_places(places: &Value) -> Vec<(String, String, u32)> {
    let layer = |id: &str| places["layers"].as_array().into_iter().flatten().any(|l| l["id"] == id && l["count"].as_u64().unwrap_or(0) > 0);
    let project = places["projects"].as_array().into_iter().flatten().find(|p| p["count"].as_u64().unwrap_or(0) > 0)
        .and_then(|p| Some((p["id"].as_str()?, p["label"].as_str()?)));
    let personal = layer("pessoal").then(|| ("pessoal".to_owned(), tr_shared("memory_page_place_personal", &[]), 2));
    let project = project.map(|(id, label)| (format!("projeto:{id}"), tr_shared("live_voice_memory_project", &[("name", label)]), 1));
    let knowledge = layer("conhecimento").then(|| ("conhecimento".to_owned(), tr_shared("memory_page_place_knowledge", &[]), 1));
    [personal, project, knowledge].into_iter().flatten().collect()
}

async fn hangar_memory(api: &Api) -> Result<Vec<(String, String)>, Failure> {
    let places = summary_places(&api.server_read(&["memory", "places"], &[], 8).await?);
    let reads: Vec<_> = places.iter().map(|(place, _, limit)| {
        let body = json!({"place": place, "action": "list", "sort": "recent", "limit": limit});
        api.server_send(reqwest::Method::POST, &["memory", "place"], Some(body), 8)
    }).collect();
    let pages = futures::future::try_join_all(reads).await?;
    Ok(places.iter().zip(&pages).flat_map(|((_, label, _), page)| page["notes"].as_array().into_iter().flatten()
        .filter_map(move |n| Some((label.clone(), n["title"].as_str()?.to_owned())))).collect())
}

pub(super) async fn read_voice_memory(api: &Api) -> Result<VoiceMemory, String> {
    let code = |error: Failure| error.code.unwrap_or_else(|| "memory_unreadable".into());
    let hangar = async {
        match api.server_read(&["memory", "config"], &[], 8).await {
            Ok(config) if config["enabled"] == true => hangar_memory(api).await.map(Some).map_err(code),
            Err(error) if !memory_closed(error.status) => Err(code(error)),
            _ => Ok(None),
        }
    };
    let file = async {
        let list = api.server_read(&["voice", "memory"], &[], 8).await.map_err(code)?;
        list["entries"].as_array().cloned().ok_or_else(|| "invalid_response".to_owned())
    };
    let (hangar, file) = futures::future::join(hangar, file).await;
    let hangar = hangar?;
    let file = if hangar.is_some() { file.ok() } else { Some(file?) };
    Ok(VoiceMemory { hangar, file })
}

impl Hangar {
    /// A voz escolhida é a do Google. Durante a chamada a escolha não muda, então vale também para ela.
    pub(super) fn voice_by_google(&self) -> bool { self.voice.settings.as_ref().is_some_and(VoiceSettings::google) }

    /// Nome da voz escolhida, quando o servidor oferece a escolha.
    pub(super) fn voice_provider_name(&self) -> Option<&'static str> {
        (!self.voice.providers.is_empty()).then(|| if self.voice_by_google() { "Google" } else { "Codex" })
    }

    fn choose_voice_provider(&mut self, google: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.voice.call.is_some() || self.voice_by_google() == google { return; }
        let Some(settings) = self.voice.settings.as_mut() else { return };
        settings.provider = Some(if google { GOOGLE } else { "codex" }.to_owned());
        // A leitura já a caminho traria a escolha de antes.
        self.voice.gate_round.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.build_voice_picks(window, cx);
        self.put_voice_settings(true, cx);
    }

    /// Os dois cartões e o que falta em cada voz; `None` no servidor sem a escolha.
    pub(super) fn render_voice_providers(&self, live: bool, cx: &mut Context<Self>) -> Option<Div> {
        if self.voice.providers.is_empty() || self.voice.settings.is_none() { return None; }
        let chosen = self.voice_by_google();
        let account = self.voice.accounts.get(self.account_index()).map(|a| a.label.clone()).filter(|l| !l.is_empty());
        let codex = vec![account.map_or_else(|| tr_shared("live_voice_provider_account_default", &[]), |a| tr_shared("live_voice_provider_account", &[("account", &a)])),
            tr_shared("live_voice_provider_codex_plan", &[])];
        let [codex, google] = [(false, codex), (true, vec![tr_shared("live_voice_provider_google_account", &[])])].map(|(google, lines)| {
            let available = self.voice.providers.iter().any(|p| (p.id == GOOGLE) == google && p.available);
            provider_card(google, lines, chosen == google, available, cx).disabled(live || !available)
                .on_click(cx.listener(move |this, _, window, cx| this.choose_voice_provider(google, window, cx)))
        });
        let title = tr_shared("live_voice_provider", &[]);
        let track = provider_track(codex, google).id("voice-providers").role(Role::RadioGroup).aria_label(title.clone());
        let notices: Vec<AnyElement> = self.voice.providers.iter().filter_map(|p| {
            let reason = p.reason.as_deref()?;
            let text = reason_text(reason)?;
            if reason == "google_checking" { return Some(div().text_xs().text_color(theme::muted()).whitespace_normal().child(text).into_any_element()); }
            let terms = reason == "google_terms";
            let fix = if terms { Some(("voice-google-terms", "live_voice_google_accept_terms")) }
                else { (reason == "google_signed_out").then_some(("voice-google-sign-in", "live_voice_google_sign_in")) };
            Some(settings::settings_alert_banner(theme::Alert::Warning, text)
                .children(fix.map(|(id, label)| Button::new(id).ghost().xsmall().flex_shrink_0().label(tr_shared(label, &[]))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.voice.open = false;
                        if terms { this.open_settings(settings::Page::Accounts, window, cx) } else { this.open_google_sign_in(window, cx) }
                    })))).into_any_element())
        }).collect();
        let block = div().flex().flex_col().gap(px(8.)).child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(title)).child(track);
        Some(popup::anchor(block, crate::tour::anchors::VOICE_PROVIDERS).children(notices))
    }

    /// O cartão da voz com os Ajustes abertos, onde se escolhe quem fala. Diz se há escolha para mostrar.
    pub(in crate::app) fn show_voice_providers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.voice.enabled || self.voice.providers.is_empty() { return false; }
        self.voice.settings_open = true;
        if !self.voice.open { self.toggle_voice_panel(window, cx); }
        true
    }

    pub(super) fn render_unfulfilled(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.voice.unfulfilled.as_ref()?;
        let id = item.id;
        let title = tr_shared("live_voice_unfulfilled_title", &[]);
        Some(div().id("voice-unfulfilled").role(Role::Alert).aria_label(format!("{title}. {}", item.text))
            .flex().flex_col().gap(px(6.)).p(px(10.)).rounded(px(9.)).border_1().border_color(theme::warning())
            .child(div().flex().items_center().gap(px(6.)).child(chrome::small_icon(IconName::CircleAlert, 14., theme::warning_text()))
                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::warning_text()).child(title)))
            .child(div().text_xs().text_color(theme::text()).whitespace_normal().child(item.text.clone()))
            .child(div().flex().flex_wrap().justify_end().gap(px(6.))
                .child(Button::new("voice-unfulfilled-dismiss").ghost().small().label(item.dismiss.clone()).on_click(cx.listener(move |this, _, _, cx| this.answer_unfulfilled(id, false, cx))))
                .children(item.action.clone().map(|action| Button::new("voice-unfulfilled-run").primary().small().label(action).on_click(cx.listener(move |this, _, _, cx| this.answer_unfulfilled(id, true, cx))))))
            .into_any_element())
    }

    pub(super) fn render_done(&self) -> Option<AnyElement> {
        if self.voice.done.is_empty() { return None; }
        let list = done_rows(&self.voice.done).id("voice-done").role(Role::List).aria_label(tr_shared("live_voice_done_title", &[]));
        Some(done_card(scrolled("voice-done-scroll", &self.voice.done_scroll, 200., list)).into_any_element())
    }

    /// Resumo da Memória do Hangar: as notas se leem, mudam e apagam na página dela.
    pub(super) fn voice_memory_notes(notes: &[(String, String)]) -> impl Iterator<Item = Div> + '_ {
        notes.iter().map(|(place, title)| div().min_w_0().flex().flex_col()
            .child(div().text_size(px(10.)).text_color(theme::faint()).truncate().child(place.clone()))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(title.clone())))
    }

    pub(super) fn open_memory_button(&self, cx: &mut Context<Self>) -> Div {
        div().flex().child(Button::new("voice-memory-open").ghost().small().label(tr_shared("live_voice_memory_open", &[]))
            .on_click(cx.listener(|this, _, window, cx| { this.voice.open = false; this.open_settings(settings::Page::Memory, window, cx); })))
    }

    /// A orbe num estado, sem chamada: só para fotografar.
    #[cfg(debug_assertions)]
    fn orb_demo(&mut self, state: &str, cx: &mut Context<Self>) {
        let said = |kind: &str, text: &str| parse_backstage(&json!({"kind": kind, "text": text, "live": true})).into_iter().collect();
        let v = &mut self.voice;
        (v.orb.demo, v.phase) = (true, Some(Phase::Live));
        // Uma sessão da lista da galeria, para a linha dela acender.
        let session = json!({"server": "", "name": "voz-natural-colab"});
        match state {
            "connecting" => v.phase = Some(Phase::Connecting),
            "listening" => {
                (v.levels, v.shown) = ((0.7, 0.), Some((Speaker::You, std::time::Instant::now())));
                v.backstage = said("you", "avisa a loja que o preço mudou");
            }
            "speaking" => {
                (v.levels, v.shown) = ((0., 0.7), Some((Speaker::Voice, std::time::Instant::now())));
                v.backstage = said("voice", "Pronto, avisei a sessão loja.");
            }
            "thinking" => v.activity = CallActivity::Thinking,
            "acting" => (v.activity, v.doing) = (CallActivity::Working, parse_doing(&json!({"doing": {"id": 1, "text": "Fechando a sessão voz-natural-colab", "session": session, "action": "close"}}))),
            "done" => {
                v.done = parse_done(&json!({"done": [{"id": 1, "text": "Fechou a sessão voz-natural-colab", "at": 0, "session": session}]}));
                v.orb.hold_done();
            }
            "unfulfilled" => v.unfulfilled = parse_unfulfilled(&json!({"unfulfilled": {"id": 1, "text": "A voz disse que ia fechar a sessão voz-natural-colab, mas não fechou.",
                "action": "Fechar a sessão", "dismiss": "Deixar aberta", "session": session}})),
            "muted" => v.muted = true,
            "paused" => v.speech_paused = true,
            "error" => v.error = Some(tr("voice_network")),
            _ => {}
        }
        cx.notify();
    }

    /// Só para fotografar no build de debug: `HANGAR_VOICE_DEMO=settings|done|unfulfilled` abre o cartão com os Ajustes ou com
    /// o que uma chamada deixa nele; `orb-<estado>` põe a orbe no lugar dela.
    #[cfg(debug_assertions)]
    pub(super) fn voice_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(state) = std::env::var("HANGAR_VOICE_DEMO") else { return };
        if SHOWN.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        if state == "settings" { self.show_voice_providers(window, cx); return; }
        if let Some(state) = state.strip_prefix("orb-") { return self.orb_demo(state, cx); }
        self.toggle_voice_panel(window, cx);
        // Meio-dia de hoje: a hora do print não muda com a da máquina.
        let noon = chrono::Local::now().date_naive().and_hms_opt(12, 0, 0).and_then(|t| t.and_local_timezone(chrono::Local).single()).map_or(0, |t| t.timestamp_millis());
        self.voice.done = parse_done(&json!({"done": [
            {"text": "Mandou o recado para a sessão loja", "asked": "avisa a loja que o preço mudou", "at": noon},
            {"text": "Fechou a sessão teste", "asked": "fecha a sessão de teste", "at": noon - 120_000}]}));
        if state == "unfulfilled" {
            self.voice.unfulfilled = parse_unfulfilled(&json!({"unfulfilled": {"id": 1, "text": "A voz disse que ia fechar a sessão teste, mas não fechou.",
                "action": "Fechar a sessão", "dismiss": "Deixar aberta"}}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_running_action_is_read_only_when_the_server_sends_it_whole() {
        let read = |doing: Value| parse_doing(&json!({"doing": doing}));
        let on = read(json!({"id": 3, "text": "Fechando a sessão teste", "session": {"server": "vps", "name": "teste"}})).unwrap();
        assert_eq!((on.id, on.text.as_str(), on.session), (3, "Fechando a sessão teste", Some(VoiceSession { server: "vps".into(), name: "teste".into() })));
        assert!(read(json!({"id": 4, "text": "Agendando", "session": null})).is_some_and(|doing| doing.session.is_none() && !doing.closes()));
        assert!(read(json!({"id": 5, "text": "Fechando", "session": null, "action": "close"})).is_some_and(|doing| doing.closes()));
        assert!(read(json!({"id": 6, "text": "Mandando", "session": null, "action": "send"})).is_some_and(|doing| !doing.closes()));
        assert_eq!(read(Value::Null), None);
        assert_eq!(read(json!({"text": "sem número"})), None);
        assert_eq!(parse_doing(&json!({})), None, "servidor antigo");
    }

    fn row(id: &str, reason: Option<&str>) -> Value { json!({"id": id, "available": reason.is_none(), "reason": reason}) }

    #[test]
    fn the_button_shows_with_a_voice_ready_or_waiting_only_for_the_google_sign_in() {
        let offered = |codex: bool, provider: Value, rows: Value| {
            let body = json!({"codex": codex, "settings": {"provider": provider}, "providers": rows});
            voice_offered(&body, &provider_rows(&body))
        };
        assert!(offered(true, Value::Null, Value::Null), "servidor antigo com Codex");
        assert!(!offered(false, Value::Null, Value::Null), "servidor antigo sem Codex");
        assert!(offered(false, json!("codex"), json!([row("codex", Some("codex_missing")), row("google", None)])));
        assert!(offered(false, json!("codex"), json!([row("codex", Some("codex_missing")), row("google", Some("google_signed_out"))])));
        assert!(offered(false, json!("codex"), json!([row("codex", Some("codex_missing")), row("google", Some("google_terms"))])));
        assert!(!offered(false, json!("codex"), json!([row("codex", Some("codex_missing")), row("google", Some("google_missing"))])));
        assert!(offered(false, json!("codex"), json!([row("codex", Some("codex_missing")), row("google", Some("google_checking"))])), "o botão não espera a conferência do login");
        assert!(offered(false, json!("google"), json!([row("google", Some("google_missing"))])), "escolhido, o cartão diz o que falta");
    }

    #[test]
    fn every_provider_reason_has_its_own_text() {
        let texts: Vec<String> = ["codex_missing", "no_account", "google_missing", "google_signed_out", "google_terms", "google_checking"].into_iter().filter_map(reason_text).collect();
        assert_eq!(texts.len(), 6);
        assert_eq!(texts.iter().collect::<std::collections::HashSet<_>>().len(), 6);
        assert!(texts.iter().all(|t| !t.starts_with("live_voice_")), "chave traduzida: {texts:?}");
        assert_eq!(reason_text("futuro"), None);
        assert!(google_checking(&provider_rows(&json!({"providers": [row("google", Some("google_checking"))]}))));
        assert!(!google_checking(&provider_rows(&json!({"providers": [row("google", None)]}))));
    }

    #[test]
    fn done_and_unfulfilled_read_the_server_snapshot() {
        let state = json!({"done": [{"id": 2, "text": "Fechou a loja", "asked": null, "at": 1000, "session": {"server": "", "name": "loja"}}, {"id": 1}],
            "unfulfilled": {"id": 7, "text": "Não fechou", "dismiss": "Deixar", "session": null}});
        assert_eq!(parse_done(&state), [DoneItem { id: 2, text: "Fechou a loja".into(), asked: None, at: 1000,
            session: Some(VoiceSession { server: String::new(), name: "loja".into() }) }], "item que não se lê sai sozinho");
        assert_eq!(parse_unfulfilled(&state), Some(Unfulfilled { id: 7, text: "Não fechou".into(), action: None, dismiss: "Deixar".into(), session: None }));
        assert!(parse_done(&json!({})).is_empty() && parse_unfulfilled(&json!({"unfulfilled": null})).is_none(), "servidor antigo");
    }

    #[test]
    fn the_summary_takes_only_places_with_notes() {
        let places = json!({"layers": [{"id": "pessoal", "count": 3}, {"id": "conhecimento", "count": 0}],
            "projects": [{"id": "vazio", "label": "vazio", "count": 0}, {"id": "p1", "label": "loja", "count": 2}]});
        let read = summary_places(&places);
        assert_eq!(read.iter().map(|(place, _, limit)| (place.as_str(), *limit)).collect::<Vec<_>>(), [("pessoal", 2), ("projeto:p1", 1)]);
        assert!(read[1].1.contains("loja"));
        assert!(summary_places(&json!({})).is_empty());
    }

    #[test]
    fn the_voice_file_stands_in_only_when_the_memory_is_closed_to_who_asks() {
        assert!([401, 403, 404, 405].into_iter().all(|status| memory_closed(Some(status))));
        assert!(!memory_closed(Some(500)) && !memory_closed(None), "falha de verdade aparece");
    }
}
