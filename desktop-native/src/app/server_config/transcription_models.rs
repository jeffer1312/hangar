//! Modelos do serviço de transcrição em uso, na página Voz: a lista, a troca no clique e a medida de tempo. A ordem e a
//! divisão repetem `packages/core/src/transcriptionModels.ts`.
use super::*;
use super::super::settings::{fold, segments, settings_table_head, table_line, table_number};

/// A linha da busca das Configurações que leva à lista.
const ROW: &str = "voice_transcription_model";
const WIDTHS: [Option<f32>; 5] = [None, Some(90.), Some(66.), Some(132.), Some(15.)];
/// Sem espaço, sai o dia da medida, para o nome do modelo caber inteiro.
const NARROW_WIDTHS: [Option<f32>; 4] = [None, Some(90.), Some(131.), Some(15.)];
const NARROW_INSET: f32 = 12.;
const NARROW_BELOW: f32 = 600.;

fn t(key: &str) -> String { tr_shared(&format!("transcription_models_{key}"), &[]) }

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct Measured { ms: u64, at: i64 }

#[derive(Clone, Debug, serde::Deserialize)]
struct Model { id: String, #[serde(default)] name: String, #[serde(default)] suggested: bool, price_per_hour: Option<f64>, measured: Option<Measured> }

impl Model {
    /// Modelo que o serviço não listou: só se sabe o nome dele.
    fn unlisted(id: &str, measured: Option<Measured>) -> Self { Self { id: id.into(), name: id.into(), suggested: false, price_per_hour: None, measured } }
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Service { id: Option<String>, kind: String }

#[derive(Clone, Debug, serde::Deserialize)]
struct Catalog {
    provider: Option<Service>,
    selected: Option<String>,
    #[serde(default)] listed: bool,
    #[serde(default)] stale: bool,
    stale_code: Option<String>,
    #[serde(default)] models: Vec<Model>,
}

impl Catalog {
    /// A lista é velha por falta de conexão; por outro motivo, o serviço respondeu e medir ainda pode funcionar.
    fn offline(&self) -> bool { self.stale && self.stale_code.as_deref() == Some("network") }
}

fn parse(value: Value) -> Result<Catalog, String> {
    let mut catalog: Catalog = serde_json::from_value(value).map_err(|_| tr("invalid_response"))?;
    for model in &mut catalog.models { if model.name.is_empty() { model.name = model.id.clone(); } }
    // O em uso fora do catálogo do serviço também tem linha, senão a lista não mostraria escolha nenhuma.
    let used = catalog.selected.clone().unwrap_or_default();
    if catalog.listed && !used.is_empty() && !catalog.models.is_empty() && !catalog.models.iter().any(|model| model.id == used) {
        catalog.models.push(Model::unlisted(&used, None));
    }
    Ok(catalog)
}

/// Uma rodada de Medir. `order` é a ordem da tela quando ela começou: as linhas só mudam de lugar quando termina.
struct Run { seq: u64, order: Vec<String>, total: usize, at: usize, stopping: bool }

pub(in crate::app) enum ModelsReply {
    List(u64, Result<Value, Failure>),
    Selected(u64, Result<Value, Failure>),
    Measured(u64, String, Result<Value, Failure>),
}

#[derive(Default)]
pub(super) struct TranscriptionModels {
    list: Remote<Catalog>,
    /// Servidor sem a rota: a página fica com o campo de texto.
    unsupported: bool,
    /// Serviço de que a lista fala; outro serviço a descarta, com o que estiver em voo.
    service: String,
    cheapest: bool,
    others: bool,
    pub(super) search: Option<Entity<InputState>>,
    /// A troca ainda sem resposta: a tela já mostra este modelo como o escolhido.
    selecting: Option<(u64, String)>,
    error: Option<String>,
    /// A troca que falhou. Fica à parte de `error` porque sobrevive à troca de serviço que ela mesma revelou.
    pub(super) refusal: Option<String>,
    run: Option<Run>,
    /// Os que não responderam na última rodada.
    failed: HashSet<String>,
    seq: u64,
}

impl TranscriptionModels {
    pub(super) fn reset(&mut self) {
        self.list.reset();
        (self.unsupported, self.selecting, self.error, self.refusal, self.run) = (false, None, None, None, None);
        self.failed.clear();
    }

    pub(super) fn selecting(&self) -> bool { self.selecting.is_some() }

    fn in_use(&self) -> &str {
        self.selecting.as_ref().map(|(_, model)| model.as_str()).or_else(|| self.list.ok()?.selected.as_deref()).unwrap_or_default()
    }

    fn ms(&self, model: &Model) -> Option<u64> { model.measured.as_ref().filter(|_| !self.failed.contains(&model.id)).map(|m| m.ms) }

    /// O tempo que a linha mostra.
    fn time(&self, id: &str, model: Option<&Model>) -> ModelTime {
        if self.measuring() == Some(id) { return ModelTime::Measuring; }
        if self.failed.contains(id) { return ModelTime::Failed; }
        model.and_then(|model| self.ms(model)).map_or(ModelTime::Unmeasured, ModelTime::Ms)
    }

    /// À vista (sugeridos e o em uso) e os outros. Sem o valor vai para o fim; empate fica na ordem do servidor.
    fn split(&self) -> (Vec<&Model>, Vec<&Model>) {
        let mut models: Vec<&Model> = self.list.ok().map(|catalog| catalog.models.iter().collect()).unwrap_or_default();
        if let Some(run) = &self.run { models.sort_by_key(|m| run.order.iter().position(|id| *id == m.id).unwrap_or(usize::MAX)); }
        else if self.cheapest { models.sort_by(|a, b| a.price_per_hour.unwrap_or(f64::INFINITY).total_cmp(&b.price_per_hour.unwrap_or(f64::INFINITY))); }
        else { models.sort_by_key(|m| self.ms(m).unwrap_or(u64::MAX)); }
        models.into_iter().partition(|m| m.suggested || m.id == self.in_use())
    }

    /// O bloco da lista cuida do modelo: o campo de texto da página sai.
    fn covers_field(&self) -> bool {
        !self.unsupported && match &self.list.value { None => true, Some(Ok(catalog)) => catalog.provider.is_some(), Some(Err(_)) => false }
    }

    fn loaded(&mut self, seq: u64, result: Result<Value, Failure>) -> bool {
        if seq != self.list.seq { return false; }
        if matches!(&result, Err(error) if matches!(error.status, Some(404 | 405))) {
            self.reset();
            self.unsupported = true;
            return true;
        }
        self.unsupported = false;
        let network = matches!(&result, Err(error) if error.status.is_none());
        let result = result.map_err(|error| Hangar::fetch_failure(&error)).and_then(parse).map(|catalog| self.keep_newer(catalog));
        // A releitura falhou: a lista na tela continua valendo, dita como a última que carregou. Serviço sem lista não tem
        // o que avisar.
        if result.is_err() && let Some(Ok(shown)) = &mut self.list.value {
            shown.stale = shown.listed;
            shown.stale_code = network.then(|| "network".to_owned());
            self.list.loading = false;
            return true;
        }
        self.list.finish(seq, result)
    }

    /// Uma medida pode terminar depois de a resposta sair do servidor: vale a mais nova.
    fn keep_newer(&self, mut catalog: Catalog) -> Catalog {
        let shown = self.list.ok().map(|shown| shown.models.as_slice()).unwrap_or_default();
        for model in &mut catalog.models {
            let known = shown.iter().find(|m| m.id == model.id).and_then(|m| m.measured.clone());
            if known.as_ref().map(|m| m.at) > model.measured.as_ref().map(|m| m.at) { model.measured = known; }
        }
        catalog
    }

    fn pick(&mut self, model: &str) -> Option<u64> {
        if self.selecting() || self.in_use() == model { return None; }
        self.seq += 1;
        (self.selecting, self.error, self.refusal) = (Some((self.seq, model.to_owned())), None, None);
        Some(self.seq)
    }

    /// O modelo que ficou gravado; `None` quando a troca falhou (a marca volta sozinha) ou a resposta é de outro serviço.
    fn picked(&mut self, seq: u64, result: Result<Catalog, String>) -> Option<String> {
        let (_, model) = self.selecting.take_if(|(at, _)| *at == seq)?;
        match result {
            Ok(catalog) => { let catalog = self.keep_newer(catalog); self.list.set(Ok(catalog)); Some(model) }
            Err(error) => { self.refusal = Some(format!("{} {error}", t("select_failed"))); None }
        }
    }

    /// Começa a rodada com os `total` primeiros da ordem; devolve o primeiro pedido.
    fn start(&mut self, order: Vec<String>, total: usize) -> Option<(u64, String)> {
        if self.run.is_some() || total == 0 { return None; }
        let first = order.first()?.clone();
        self.seq += 1;
        self.failed.clear();
        (self.error, self.refusal) = (None, None);
        self.run = Some(Run { seq: self.seq, order, total, at: 0, stopping: false });
        Some((self.seq, first))
    }

    fn measuring(&self) -> Option<&str> { self.run.as_ref().and_then(|run| run.order.get(run.at)).map(String::as_str) }

    /// Guarda a medida e devolve o próximo pedido. Sem conexão com o servidor a rodada para: os outros falhariam igual.
    fn measured(&mut self, seq: u64, model: &str, result: Result<Measured, Failure>) -> Option<(u64, String)> {
        let run = self.run.as_mut().filter(|run| run.seq == seq)?;
        let lost = matches!(&result, Err(error) if error.status.is_none());
        match result {
            Ok(measured) => if let Some(Ok(catalog)) = &mut self.list.value {
                match catalog.models.iter_mut().find(|m| m.id == model) {
                    Some(found) => found.measured = Some(measured),
                    None => catalog.models.push(Model::unlisted(model, Some(measured))),
                }
            },
            Err(error) => {
                self.failed.insert(model.to_owned());
                self.error = Some(format!("{model}: {}", Hangar::fetch_failure(&error)));
            }
        }
        run.at += 1;
        if lost || run.stopping || run.at >= run.total { self.run = None; return None; }
        Some((seq, run.order[run.at].clone()))
    }
}

fn same_service(item: &Value, saved: &Value) -> bool { provider_text(item, "id") == provider_text(saved, "id") && provider_keeps_key(item, saved) }

impl ServerConfig {
    fn transcription_service(&self) -> String {
        let saved = |key: &str| self.fields.get(key).and_then(|f| f.get("valor")).map(text_of).unwrap_or_default();
        match self.confirmed_providers.first() {
            Some(item) => ["id", "kind", "base_url", "api_key"].map(|key| provider_text(item, key)).join("\n"),
            None => [saved("transcription_base_url"), saved("groq_api_key")].join("\n"),
        }
    }

    /// O serviço do rascunho ainda é o da lista; trocado e por salvar, o modelo dele se digita no campo.
    fn listed_service_kept(&self) -> bool {
        match self.confirmed_providers.first() {
            Some(saved) => self.providers().first().is_some_and(|item| same_service(item, saved)),
            None => self.providers().is_empty() && !self.draft.contains_key("transcription_base_url"),
        }
    }

    /// O modelo deste serviço (`None`: o serviço único) está no bloco da lista, e o campo de texto não se repete.
    pub(super) fn model_in_list(&self, item: Option<&Value>) -> bool {
        self.models.covers_field() && self.listed_service_kept() && match (item, self.confirmed_providers.first()) {
            (Some(item), Some(saved)) => provider_text(item, "id") == provider_text(saved, "id"),
            (None, None) => true,
            _ => false,
        }
    }

    fn model_input(&self) -> Option<Entity<InputState>> {
        match self.confirmed_providers.first() {
            Some(saved) => self.provider_inputs.iter().find(|(id, ..)| id == provider_text(saved, "id")).map(|(_, inputs, _)| inputs[2].clone()),
            None => self.inputs.iter().find(|(key, _)| *key == "transcription_model").map(|(_, input)| input.clone()),
        }
    }

    /// O modelo digitado; vazio, o padrão que o servidor diz estar em uso.
    fn typed_model(&self, cx: &App) -> String {
        let typed = self.model_input().map(|input| input.read(cx).value().trim().to_owned()).unwrap_or_default();
        if typed.is_empty() { self.models.in_use().to_owned() } else { typed }
    }

    /// A troca feita na lista já está gravada: a leitura e o rascunho passam a tê-la, senão o próximo Salvar devolveria o
    /// modelo de antes, e a leitura seguinte derrubaria o rascunho como trocado por outra tela.
    fn transcription_model_chosen(&mut self, model: &str) {
        let Some(active) = self.confirmed_providers.first().cloned() else {
            if let Some(field) = self.fields.get_mut("transcription_model") {
                field["valor"] = json!(model);
                field["origem"] = json!("app");
            }
            // Com outro endereço por salvar, o modelo digitado é do serviço novo.
            if !self.draft.contains_key("transcription_base_url") { self.draft.unstage("transcription_model"); }
            self.draft.rebase(&self.fields);
            return;
        };
        let put = |list: &mut Value| if let Some(item) = list.as_array_mut().and_then(|list| list.iter_mut().find(|item| same_service(item, &active))) {
            item["model"] = json!(model);
        };
        self.draft.adjust(PROVIDERS, put);
        if let Some(saved) = self.fields.get_mut(PROVIDERS).and_then(|f| f.get_mut("valor")) { put(saved); }
        self.confirmed_providers[0]["model"] = json!(model);
        // O resultado do teste era do modelo anterior.
        if let Some(test) = self.provider_tests.get_mut(provider_text(&active, "id")) { test.reset(); }
    }
}

/// "hoje", "ontem" ou "há 3 dias", pelo dia do calendário.
fn measured_day<Tz: chrono::TimeZone>(at: i64, now: &chrono::DateTime<Tz>) -> String {
    let Some(day) = chrono::DateTime::from_timestamp(at, 0) else { return String::new() };
    match (now.date_naive() - day.with_timezone(&now.timezone()).date_naive()).num_days() {
        ..=0 => t("today"),
        1 => t("yesterday"),
        days => tr_shared("transcription_models_days_ago", &[("n", &days.to_string())]),
    }
}

fn seconds(ms: u64) -> String { format!("{} s", format!("{:.1}", ms as f64 / 1000.).replace('.', &tr("decimal"))) }

fn price(value: Option<f64>) -> String {
    let Some(value) = value else { return t("no_price") };
    if value <= 0. { return t("free"); }
    tr("bench_usd").replace("{valor}", &format!("{value:.2}").replace('.', &tr("decimal")))
}

impl Hangar {
    /// A configuração foi relida ou gravada: serviço novo descarta a lista do anterior, e a página aberta lê a dele.
    pub(super) fn sync_transcription_models(&mut self, cx: &mut Context<Self>) {
        let service = self.server_config.transcription_service();
        let models = &mut self.server_config.models;
        if models.service != service {
            let refusal = models.refusal.take();
            models.reset();
            (models.service, models.refusal) = (service, refusal);
        }
        if self.settings == Some(Page::Voice) { self.load_transcription_models(false, cx); }
    }

    fn load_transcription_models(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.server_config.models.list.start();
        let done = self.server_config_send_later();
        self.runtime.spawn(async move {
            let query: &[(&str, &str)] = if refresh { &[("refresh", "1")] } else { &[] };
            done(ServerConfigReply::TranscriptionModels(ModelsReply::List(seq, api.server_read(&["transcription", "models"], query, 25).await))).await
        });
        cx.notify();
    }

    fn pick_transcription_model(&mut self, model: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        // Um Salvar em voo ainda leva o modelo anterior: trocar agora seria desfeito por ele.
        if self.server_config.saving { return; }
        let models = &mut self.server_config.models;
        let provider = models.list.ok().and_then(|catalog| catalog.provider.as_ref()?.id.clone());
        let Some(seq) = models.pick(&model) else { return };
        let done = self.server_config_send_later();
        self.runtime.spawn(async move {
            let result = api.server_send(reqwest::Method::POST, &["transcription", "models", "select"], Some(json!({"model": model, "provider": provider})), 15).await;
            done(ServerConfigReply::TranscriptionModels(ModelsReply::Selected(seq, result))).await
        });
        cx.notify();
    }

    /// Medir ou Parar. Parar deixa o atual terminar: o pedido dele já saiu, e só um corre por vez.
    fn toggle_transcription_measure(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.server_config;
        if let Some(run) = &mut s.models.run {
            run.stopping = true;
            cx.notify();
            return;
        }
        let (order, total) = if s.models.list.ok().is_some_and(|catalog| catalog.listed) {
            let (top, others) = s.models.split();
            (top.iter().chain(&others).map(|m| m.id.clone()).collect::<Vec<_>>(), top.len())
        } else {
            let model = s.typed_model(cx);
            let total = usize::from(!model.is_empty());
            (vec![model], total)
        };
        if let Some((seq, model)) = s.models.start(order, total) { self.measure_transcription_model(seq, model, cx); }
    }

    fn measure_transcription_model(&mut self, seq: u64, model: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { self.server_config.models.run = None; return };
        let done = self.server_config_send_later();
        self.runtime.spawn(async move {
            let result = api.server_send(reqwest::Method::POST, &["transcription", "models", "measure"], Some(json!({"model": model})), 60).await;
            done(ServerConfigReply::TranscriptionModels(ModelsReply::Measured(seq, model, result))).await
        });
        cx.notify();
    }

    pub(super) fn receive_transcription_models(&mut self, reply: ModelsReply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            ModelsReply::List(seq, result) => {
                let _shown = self.server_config.models.loaded(seq, result);
                #[cfg(debug_assertions)]
                if _shown { self.transcription_models_demo(window, cx); }
            }
            ModelsReply::Selected(seq, result) => {
                let s = &mut self.server_config;
                let result = result.map_err(|error| Self::fetch_failure(&error)).and_then(parse);
                let Some(model) = s.models.picked(seq, result) else {
                    // O servidor pode ter gravado sem a resposta chegar, ou o serviço ativo já é outro: vale o que ele disser.
                    if s.models.refusal.is_some() { self.load_server_config(cx); }
                    return;
                };
                s.transcription_model_chosen(&model);
                // Uma leitura da configuração que saiu antes da troca traria o modelo anterior de volta.
                if s.load.loading { self.load_server_config(cx); return; }
                if s.fields.is_empty() { return; }
                for item in s.providers() {
                    let Some((_, inputs, _)) = s.provider_inputs.iter().find(|(id, ..)| id == provider_text(&item, "id")) else { continue };
                    let text = provider_text(&item, "model").to_owned();
                    inputs[2].update(cx, |state, cx| if state.value() != text.as_str() { state.set_value(text, window, cx) });
                }
                self.fill_config_inputs(window, cx);
            }
            ModelsReply::Measured(seq, model, result) => {
                let result = result.and_then(|value| serde_json::from_value(value).map_err(|_| Failure::local("invalid_response")));
                if let Some((seq, next)) = self.server_config.models.measured(seq, &model, result) { self.measure_transcription_model(seq, next, cx); }
            }
        }
    }

    /// Só para fotografar no build de debug: `HANGAR_TRANSCRIPTION_MODELS_DEMO=measuring|key-rejected`, com a página Voz aberta por
    /// `HANGAR_NATIVE_OPEN=settings:voice`.
    #[cfg(debug_assertions)]
    fn transcription_models_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Ok(state) = std::env::var("HANGAR_TRANSCRIPTION_MODELS_DEMO") else { return };
        if SHOWN.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
        match state.as_str() {
            "measuring" => { self.server_config.models.cheapest = true; self.toggle_transcription_measure(cx); }
            "key-rejected" => self.open_api_key_form(None, Some(api_keys::Feature::VoiceTranscription), None, window, cx),
            _ => {}
        }
    }

    /// O bloco Modelo, embaixo da chave. `None`: servidor sem a rota, nenhum serviço ou o whisper.cpp, que tem arquivo de modelo.
    pub(super) fn render_transcription_models(&self, width: f32, cx: &mut Context<Self>) -> Option<Div> {
        let s = &self.server_config;
        let m = &s.models;
        if m.unsupported { return None; }
        let narrow = models_narrow(width);
        let head = |help: String| models_head(help, true, narrow);
        let line = |head: Div| self.mark(models_bar().child(head), ROW);
        let retry = |cx: &mut Context<Self>| Button::new("transcription-models-retry").outline().small().label(t("retry"))
            .loading(m.list.loading).disabled(m.list.loading).on_click(cx.listener(|this, _, _, cx| this.load_transcription_models(true, cx)));
        let banner = |id: &'static str, text: String| settings_alert_banner(theme::Alert::Danger, text).items_center().mb(px(10.)).id(id).role(Role::Alert);
        let block = div().mt(px(20.));
        let catalog = match &m.list.value {
            None => return Some(block.child(line(head(t("help")))).child(settings_box().child(div().id("transcription-models-loading").role(Role::Status)
                .p_4().flex().items_center().gap(px(8.)).text_sm().text_color(theme::muted())
                .child(chrome::Spinner::new("transcription-models-spin", IconName::LoaderCircle, px(13.), theme::muted())).child(tr("server_loading"))))),
            Some(Err(error)) => return Some(block.child(line(head(t("help"))))
                .child(banner("transcription-models-failed", format!("{} {error}", t("offline_empty"))).child(retry(cx)))),
            Some(Ok(catalog)) => catalog,
        };
        if catalog.provider.as_ref().is_none_or(|service| service.kind == "whisper_cpp") { return None; }
        let run = m.run.as_ref();
        let measure = measure_button(run.is_some() && catalog.listed)
            .disabled(run.map_or(catalog.offline(), |run| run.stopping || !catalog.listed)).on_click(cx.listener(|this, _, _, cx| this.toggle_transcription_measure(cx)));
        let error = m.refusal.clone().or_else(|| m.error.clone()).map(|error| banner("transcription-models-error", error));
        let stale = catalog.stale.then(|| banner("transcription-models-stale", t(if catalog.offline() { "offline" } else { "outdated" })).child(retry(cx)));
        if !catalog.listed {
            if !s.listed_service_kept() { return None; }
            let input = s.model_input()?;
            let typed = s.typed_model(cx);
            let known = catalog.models.iter().find(|model| model.id == typed);
            return Some(block.child(line(head(t("no_list")))).children(error)
                .child(settings_box().child(div().flex().items_center().gap(px(8.)).px_4().py(px(14.))
                    .child(div().flex_1().min_w_0().child(Input::new(&input).small().aria_label(t("title"))))
                    .child(div().flex_shrink_0().child(time_cell(m.time(&typed, known))))
                    .child(measure))));
        }
        if catalog.models.is_empty() {
            return Some(block.child(line(head(t("help")))).child(banner("transcription-models-failed", t("offline_empty")).child(retry(cx))));
        }
        let help = match run {
            Some(run) => tr_shared("transcription_models_measuring_progress", &[("n", &(run.at + 1).to_string()), ("total", &run.total.to_string())]),
            None => t(if catalog.offline() { "offline_measure" } else { "help" }),
        };
        let sort = segments("transcription-models-sort", &[t("fastest"), t("cheapest")], usize::from(m.cheapest), 2, run.is_some(), String::new(),
            |this, n, _, cx| { this.server_config.models.cheapest = n == 1; cx.notify(); }, cx);
        let (top, others) = m.split();
        let rows = top.into_iter().enumerate().map(|(n, model)| self.transcription_model_row(model, n == 0, narrow, cx)).collect::<Vec<_>>();
        let bar = popup::anchor(line(head(help)).relative().child(models_controls(sort, measure)), crate::tour::anchors::TRANSCRIPTION_MODELS);
        let block = block.child(bar).children(stale).children(error)
            .child(models_table(narrow).id("transcription-models").role(Role::RadioGroup).aria_label(t("title")).children(rows));
        if others.is_empty() { return Some(block); }
        let label = if m.others { t("fewer") } else { tr_shared("transcription_models_others", &[("n", &others.len().to_string())]) };
        let this = cx.entity().downgrade();
        // Com a folga de 5 px do botão, o texto fica a 12 px da lista.
        let block = block.child(div().mt(px(7.)).flex().child(Disclosure::new("transcription-models-others", m.others, label, false).flush()
            .on_change(move |open, cx| { let _ = this.update(cx, |this, cx| { this.server_config.models.others = open; cx.notify(); }); })));
        if !m.others { return Some(block); }
        let query = m.search.as_ref().map(|input| fold(input.read(cx).value().trim())).unwrap_or_default();
        let found = others.into_iter().filter(|model| fold(&model.name).contains(&query) || fold(&model.id).contains(&query))
            .enumerate().map(|(n, model)| self.transcription_model_row(model, n == 0, narrow, cx)).collect::<Vec<_>>();
        Some(block
            .children(m.search.as_ref().map(|input| div().mt(px(8.)).child(Input::new(input).small().aria_label(t("search"))
                .prefix(chrome::small_icon(IconName::Search, 14., theme::faint())))))
            .child(if found.is_empty() {
                div().id("transcription-models-none").role(Role::Status).mt(px(8.)).text_sm().text_color(theme::muted()).child(t("search_empty"))
            } else {
                settings_box().mt(px(8.)).id("transcription-models-more").role(Role::RadioGroup).aria_label(t("title")).children(found)
            }))
    }

    fn transcription_model_row(&self, model: &Model, first: bool, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.server_config.models;
        let time = m.time(&model.id, Some(model));
        let day = model.measured.as_ref().filter(|_| matches!(time, ModelTime::Ms(_))).map(|measured| measured_day(measured.at, &chrono::Local::now())).unwrap_or_default();
        let id = model.id.clone();
        model_row(first, model_button(ModelFace { id: &model.id, name: &model.name, time, day, price: model.price_per_hour, on: m.in_use() == model.id }, narrow, cx)
            .disabled(self.server_config.saving)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_transcription_model(id.clone(), cx)))).into_any_element()
    }
}

// A vista da lista com dados simples: a tela e a animação da novidade desenham com ela.

#[derive(Clone, Copy)]
pub(crate) enum ModelTime { Unmeasured, Measuring, Failed, Ms(u64) }

impl ModelTime {
    fn text(self) -> String {
        match self { Self::Unmeasured => t("unmeasured"), Self::Measuring => t("measuring"), Self::Failed => t("measure_failed"), Self::Ms(ms) => seconds(ms) }
    }
}

pub(crate) struct ModelFace<'a> {
    pub(crate) id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) time: ModelTime,
    pub(crate) day: String,
    pub(crate) price: Option<f64>,
    /// O modelo em uso.
    pub(crate) on: bool,
}

/// A lista nesta largura fica sem a coluna Medido, e a ordem e Medir descem juntos para baixo da ajuda.
pub(crate) fn models_narrow(width: f32) -> bool { width < NARROW_BELOW }

/// `live`: o leitor de tela anuncia a troca do texto.
pub(crate) fn models_head(help: String, live: bool, narrow: bool) -> Div {
    div().map(|el| if narrow { el.w_full() } else { el.flex_1().min_w(px(220.)) }).flex().flex_col().gap(px(4.))
        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t("title")))
        .child(div().id("transcription-models-help").when(live, |el| el.role(Role::Status)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(help))
}

pub(crate) fn models_bar() -> Div { div().mb(px(10.)).flex().flex_wrap().items_center().gap(px(10.)) }

/// A ordem e Medir, sempre na mesma linha.
pub(crate) fn models_controls(sort: impl IntoElement, measure: Button) -> Div {
    div().flex_shrink_0().flex().items_center().gap(px(10.)).child(sort).child(measure)
}

pub(crate) fn measure_button(running: bool) -> Button {
    Button::new("transcription-models-measure").outline().small().label(t(if running { "stop" } else { "measure" }))
}

pub(crate) fn models_table(narrow: bool) -> Div {
    let head = if narrow {
        settings_table_head(&[t("title"), t("col_time"), t("col_price"), String::new()].into_iter().zip(NARROW_WIDTHS).collect::<Vec<_>>()).px(px(NARROW_INSET))
    } else {
        settings_table_head(&[t("title"), t("col_time"), t("col_measured"), t("col_price"), String::new()].into_iter().zip(WIDTHS).collect::<Vec<_>>())
    };
    settings_box().child(head)
}

fn time_cell(time: ModelTime) -> AnyElement {
    let label = |color: Hsla| div().text_size(px(13.)).text_color(color).child(time.text());
    match time {
        ModelTime::Measuring => div().id("transcription-models-measuring").flex().items_center().gap(px(5.))
            .child(chrome::Spinner::new("transcription-models-measuring-spin", IconName::LoaderCircle, px(12.), theme::accent_text()))
            .child(label(theme::accent_text())).into_any_element(),
        ModelTime::Failed => label(theme::danger_text()).into_any_element(),
        ModelTime::Ms(_) => table_number(time.text()).into_any_element(),
        ModelTime::Unmeasured => label(theme::muted()).into_any_element(),
    }
}

pub(crate) fn model_button(face: ModelFace, narrow: bool, cx: &App) -> Button {
    let ModelFace { id, name, time, day, price: value, on } = face;
    let cost = price(value);
    let spoken = [name.to_owned(), time.text(), day.clone(), cost.clone()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
    // O nome quebra em vez de cortar: dois modelos da mesma família só diferem no fim dele.
    let [name, time, day, cost, check] = [
        div().flex().flex_col().gap(px(2.))
            .child(div().whitespace_normal().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(name.to_owned()))
            .child(div().truncate().text_size(px(12.)).text_color(theme::muted()).child(id.to_owned())).into_any_element(),
        time_cell(time),
        div().text_size(px(13.)).text_color(theme::muted()).child(day).into_any_element(),
        table_number(cost).when(value.is_none(), |el| el.text_color(theme::muted())).into_any_element(),
        div().size(px(15.)).when(on, |el| el.child(chrome::small_icon(IconName::Check, 15., theme::accent_text()))).into_any_element(),
    ];
    let line = if narrow { table_line(NARROW_WIDTHS.into_iter(), [name, time, cost, check]).px(px(NARROW_INSET)) }
        else { table_line(WIDTHS.into_iter(), [name, time, day, cost, check]) };
    Button::new(SharedString::from(format!("transcription-model-{id}"))).role(Role::RadioButton).aria_selected(on).accessibility_label(spoken)
        .custom(ButtonCustomVariant::new(cx).color(if on { theme::accent_dim() } else { transparent_black() }).foreground(theme::text())
            .hover(if on { theme::accent_dim() } else { theme::hover() }).active(theme::hover()))
        .w_full().h_auto().min_h(px(54.)).p(px(0.)).rounded(px(0.)).when(on, |el| el.bg(theme::accent_dim()))
        .child(line.w_full().py(px(9.)))
}

/// A linha da lista, com o traço que a separa da de cima.
pub(crate) fn model_row(first: bool, button: Button) -> Div {
    div().when(!first, |el| el.border_t_1().border_color(theme::border())).child(button)
}

#[cfg(test)]
mod tests {
    use super::{Measured, Model, TranscriptionModels, measured_day, parse, price};
    use super::super::{PROVIDERS, ServerConfig};
    use crate::api::Failure;
    use serde_json::{Map, Value, json};

    fn catalog(selected: &str) -> Value {
        json!({"provider": {"id": "p1", "kind": "openai", "name": "OpenRouter"}, "selected": selected, "listed": true, "stale": false, "models": [
            {"id": "a", "name": "A", "suggested": true, "price_per_hour": 0.09, "measured": {"ms": 1500, "at": 1}},
            {"id": "b", "name": "B", "suggested": true, "price_per_hour": null, "measured": {"ms": 1100, "at": 1}},
            {"id": "c", "name": "C", "suggested": true, "price_per_hour": 0.0, "measured": null},
            {"id": "d", "name": "D", "suggested": false, "price_per_hour": 0.2, "measured": {"ms": 900, "at": 1}}]})
    }

    fn ready(selected: &str) -> TranscriptionModels {
        let mut m = TranscriptionModels::default();
        let seq = m.list.start();
        assert!(m.loaded(seq, Ok(catalog(selected))));
        m
    }

    fn ids(m: &TranscriptionModels) -> (String, String) {
        let (top, others) = m.split();
        let join = |list: Vec<&Model>| list.iter().map(|m| m.id.as_str()).collect::<String>();
        (join(top), join(others))
    }

    fn refused(status: u16) -> Failure { Failure { status: Some(status), ..Failure::local("falhou") } }

    #[test]
    fn missing_values_go_last_and_the_one_in_use_joins_the_suggested() {
        let mut m = ready("a");
        assert_eq!(ids(&m), ("bac".into(), "d".into()));
        m.cheapest = true;
        assert_eq!(ids(&m), ("cab".into(), "d".into()));
        assert_eq!(ids(&ready("d")), ("dbac".into(), String::new()));
        assert_eq!(ids(&ready("fora")), ("bacfora".into(), "d".into()), "em uso fora do catálogo também aparece");
    }

    #[test]
    fn a_failed_change_goes_back_and_another_service_drops_the_answer() {
        let mut m = ready("a");
        let seq = m.pick("d").unwrap();
        assert_eq!(m.in_use(), "d", "a marca troca antes da resposta");
        assert!(m.pick("b").is_none(), "uma troca por vez");
        assert!(m.picked(seq, Err("sem rede".into())).is_none());
        assert_eq!((m.in_use(), m.refusal.is_some()), ("a", true));
        let late = m.pick("d").unwrap();
        m.reset();
        assert!(m.picked(late, parse(catalog("d"))).is_none());
        assert!(m.list.value.is_none(), "a resposta do serviço anterior não vira a lista do novo");
    }

    #[test]
    fn measuring_goes_one_by_one_and_only_reorders_at_the_end() {
        let mut m = ready("a");
        let (seq, first) = m.start(["b", "a", "c", "d"].map(str::to_owned).to_vec(), 3).unwrap();
        assert_eq!(first, "b");
        assert_eq!(m.measured(seq, "b", Err(refused(502))), Some((seq, "a".into())), "a recusa de um não para os outros");
        assert_eq!(m.measured(seq, "a", Ok(Measured { ms: 100, at: 2 })), Some((seq, "c".into())));
        assert_eq!(ids(&m).0, "bac", "medindo, ninguém troca de lugar");
        assert_eq!(m.measured(seq, "c", Ok(Measured { ms: 50, at: 2 })), None);
        assert_eq!(ids(&m).0, "cab", "quem não respondeu vai para o fim");

        let pair = || vec!["a".to_owned(), "b".to_owned()];
        let (seq, _) = m.start(pair(), 2).unwrap();
        m.run.as_mut().unwrap().stopping = true;
        assert!(m.measured(seq, "a", Ok(Measured { ms: 100, at: 3 })).is_none() && m.run.is_none(), "Parar deixa o atual terminar e não pede o próximo");
        let (seq, _) = m.start(pair(), 2).unwrap();
        assert!(m.measured(seq, "a", Err(Failure::local("network_error"))).is_none() && m.run.is_none(), "sem conexão a rodada para");
    }

    #[test]
    fn an_old_server_keeps_the_text_field_and_a_failed_reread_keeps_the_list() {
        let mut m = ready("a");
        let seq = m.list.start();
        assert!(m.loaded(seq, Err(refused(502))));
        assert!(m.covers_field() && m.list.ok().is_some_and(|catalog| catalog.stale && !catalog.offline()));
        let seq = m.list.start();
        assert!(m.loaded(seq, Err(Failure::local("network_error"))));
        assert!(m.list.ok().is_some_and(super::Catalog::offline), "sem conexão, Medir fica desligado");
        let seq = m.list.start();
        assert!(m.loaded(seq, Err(refused(405))));
        assert!(m.unsupported && !m.covers_field());
    }

    #[test]
    fn a_failed_reread_does_not_block_a_service_without_a_list() {
        let mut m = TranscriptionModels::default();
        let seq = m.list.start();
        assert!(m.loaded(seq, Ok(json!({"provider": {"id": "p1", "kind": "openai"}, "selected": "a", "listed": false, "stale": false, "models": []}))));
        let seq = m.list.start();
        assert!(m.loaded(seq, Err(Failure::local("network_error"))));
        assert!(m.list.ok().is_some_and(|catalog| !catalog.stale && !catalog.offline()));
    }

    #[test]
    fn a_list_read_before_the_measure_keeps_the_newer_time() {
        let mut m = ready("a");
        let (seq, _) = m.start(vec!["a".into()], 1).unwrap();
        let read = m.list.start();
        m.measured(seq, "a", Ok(Measured { ms: 100, at: 5 }));
        assert!(m.loaded(read, Ok(catalog("a"))));
        let time = |id: &str| m.list.ok().unwrap().models.iter().find(|model| model.id == id).and_then(|model| m.ms(model));
        assert_eq!((time("a"), time("b")), (Some(100), Some(1100)));
    }

    #[test]
    fn saving_the_page_does_not_bring_the_old_model_back() {
        let service = |id: &str, model: &str| json!({"id": id, "kind": "openai", "base_url": "http://x", "api_key": "••••1", "model": model});
        let mut fields = Map::new();
        fields.insert(PROVIDERS.into(), json!({"valor": [service("p1", "antigo"), service("p2", "outro")]}));
        let mut s = ServerConfig::default();
        s.replace_fields(fields, false);
        s.edit_provider("p1", "name", "Meu serviço".into());
        s.transcription_model_chosen("novo");
        let sent = s.draft.snapshot();
        assert_eq!(sent[PROVIDERS][0]["model"], "novo");
        assert_eq!((&sent[PROVIDERS][0]["name"], &sent[PROVIDERS][1]["model"]), (&json!("Meu serviço"), &json!("outro")));
        assert!(s.draft.drop_stale(&s.fields).is_empty() && !s.draft.is_empty(), "a edição da página sobrevive à leitura seguinte");
        s.edit_provider("p1", "base_url", "http://y".into());
        s.transcription_model_chosen("terceiro");
        assert_eq!(s.draft.snapshot()[PROVIDERS][0]["model"], "novo", "serviço trocado no rascunho não recebe modelo do anterior");

        let mut s = ServerConfig::default();
        s.fields.insert("transcription_model".into(), json!({"valor": "antigo"}));
        s.stage("transcription_model", json!("digitado"));
        s.transcription_model_chosen("novo");
        assert!(s.draft.is_empty());
        assert_eq!(s.current("transcription_model"), "novo");
    }

    #[test]
    fn the_longest_suggested_name_fits_in_both_layouts() {
        // "Voxtral Mini Transcribe 3.1" na Geist média de 14 px; borda da caixa e vão de 14 px do `table_line`.
        let longest = 176.;
        let name = |width: f32, inset: f32, widths: &[Option<f32>]| width - 2. - 2. * inset - widths.iter().flatten().sum::<f32>() - 14. * (widths.len() - 1) as f32;
        assert!(super::models_narrow(482.) && name(482., super::NARROW_INSET, &super::NARROW_WIDTHS) >= longest, "a novidade com 500 px");
        assert!(name(super::NARROW_BELOW, 18., &super::WIDTHS) >= longest);
    }

    #[test]
    fn days_and_prices_read_like_the_rest_of_the_app() {
        crate::i18n::english_in_this_thread(false);
        let now = chrono::DateTime::from_timestamp(1_798_300_000, 0).unwrap();
        let ago = |days: i64| measured_day(now.timestamp() - days * 86_400, &now);
        assert_eq!([ago(0), ago(1), ago(3)], ["hoje", "ontem", "há 3 dias"]);
        assert_eq!([price(Some(0.)), price(Some(0.258)), price(Some(0.012)), price(None)], ["grátis", "US$ 0,26", "US$ 0,01", "sem preço"]);
    }
}
