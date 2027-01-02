//! Configurações › Assistente: ligar e desligar em todas as máquinas, o jeito de agir, onde ele roda, os apps,
//! quando roda, modelo e custo, e o que ele fez na semana. Tudo grava sozinho na máquina do Assistente (a dona; sem
//! ela, a que o interruptor ligaria), mandando só o campo que mudou (ao servidor anterior à API 48, a configuração
//! inteira), uma gravação por vez em cada máquina; a falha aparece na página, nunca some.
use super::*;
use super::feed::{logo_image, money};
use super::super::settings::{SettingsPage, full_column_width, scope_chip_fleet, settings_alert_banner};
use super::super::settings::page_kit::{HoldState, Look, Save, Toast, card, count_progress, head_mark, head_meta, hold_button, live_status, page_head_with_badge, press, s2,
    s3, save_indicator, since_change, spark, stat_tile, svg_icon, toggle, SAVED_FOR};
use gpui_kit::component::shimmer::ShimmerText;
use hangar_api::assistant::{Activity, ENGINES_MAX, EngineProvider, EngineSlot, IGNORED_ITEM_MAX, IGNORED_MAX, Integration, IntegrationLogo,
    IntegrationState, MAX_INSTRUCTIONS, Overview, PENDING_AFTER_HOURS, RoundStatus, RoundTrigger, SlackChannel, WATCHED_MAX, WatchedChannel};
use super::super::create::choices::{ModelOption, catalog_models};
use std::collections::VecDeque;

/// Abaixo disto a coluna lateral desce para baixo da principal.
const TWO_COLUMNS: f32 = 760.;
/// A partir desta largura os cartões da esquerda se dividem em duas colunas.
const THREE_COLUMNS: f32 = 1240.;
/// A gravação do texto espera a pessoa parar de digitar.
pub(super) const TYPING_PAUSE: Duration = Duration::from_millis(700);
/// Desta API em diante o servidor grava só o que veio no `PUT /assistant/settings`; o anterior troca a configuração
/// inteira pelo corpo, e o campo que faltar volta ao padrão (o Assistente desligaria).
const PATCH_API: u32 = 48;
/// As sugestões de um clique do "Como ele age": a chave do botão e a da frase que ele acrescenta.
const SUGGESTIONS: [(&str, &str); 3] = [
    ("assistant_page_suggest_short", "assistant_page_suggest_short_text"),
    ("assistant_page_suggest_urgent", "assistant_page_suggest_urgent_text"),
    ("assistant_page_suggest_random", "assistant_page_suggest_random_text"),
];
/// O que o Hangar já manda em toda rodada.
const BASE_RULES: [&str; 4] = ["assistant_page_base_1", "assistant_page_base_2", "assistant_page_base_3", "assistant_page_base_4"];
/// A faixa de apps que passa no topo do cartão: o que dá para conectar, com o logo do app.
const MARQUEE: [(&str, Logo); 10] = [
    ("Slack", Logo::Color(IntegrationLogo::Slack)), ("Gmail", Logo::Color(IntegrationLogo::Gmail)),
    ("Google Agenda", Logo::Color(IntegrationLogo::GoogleCalendar)), ("GitHub", Logo::Mono("github")), ("Linear", Logo::Mono("linear")),
    ("Notion", Logo::Mono("notion")), ("Jira", Logo::Mono("atlassian")), ("Sentry", Logo::Mono("sentry")), ("Figma", Logo::Mono("figma")),
    ("WhatsApp", Logo::Glyph("✆")),
];
/// Logos de uma cor do catálogo de integrações, achados pelo id ou nome da integração.
const MONO_LOGOS: [&str; 10] = ["github", "linear", "notion", "atlassian", "sentry", "figma", "cloudflare", "supabase", "googledrive", "jira"];

const ICON_PEN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>"#;
const ICON_MONITOR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>"#;
const ICON_LAPTOP: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><rect x="4" y="5" width="16" height="11" rx="1.5"/><path d="M2 19h20"/></svg>"#;
const ICON_BOOK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z"/></svg>"#;
const ICON_SHIELD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/></svg>"#;
const ICON_CLOCK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>"#;
const ICON_STAR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2l2.4 4.9 5.4.8-3.9 3.8.9 5.4L12 14.4 7.2 16.9l.9-5.4L4.2 7.7l5.4-.8z"/></svg>"#;
const ICON_ACTIVITY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>"#;
const ICON_HASH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 9h16M4 15h16M10 3 8 21M16 3l-2 18"/></svg>"#;
/// Acima disso o cartão dos canais ganha o filtro por nome.
const CHANNEL_FILTER_FROM: usize = 12;
const ICON_EYE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>"#;

#[derive(Clone)]
enum Logo { Color(IntegrationLogo), Mono(&'static str), Glyph(&'static str), Letter(String) }

/// O que a resposta de uma gravação faz além de atualizar a configuração.
enum After { Toast(String), Instructions(u64) }

/// De onde veio um aviso de erro da página: ele só sai quando a pessoa mexe de novo ali ou fecha a página, nunca com a
/// gravação boa de outro lugar nem com a de uma tentativa seguinte no mesmo lugar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field { Master, Move, Run, Instructions, Notes, Apps, Times, Weekdays, Model, Effort, Engines, Quota, Watch, Ignore, Channels }

/// Opções do seletor de esforço (`None` = padrão do motor).
const EFFORTS: [(Option<&str>, &str); 5] = [
    (None, "assistant_page_effort_default"),
    (Some("low"), "assistant_page_effort_low"),
    (Some("medium"), "assistant_page_effort_medium"),
    (Some("high"), "assistant_page_effort_high"),
    (Some("max"), "assistant_page_effort_max"),
];

/// Como a troca de máquina terminou quando não deu: a dona ligada (nunca desligou ou religou), desligada, ou sem
/// confirmação de nenhum dos dois.
enum MoveFailure { Kept(Failure), LeftOff(Failure), Unsure(Failure) }

/// Uma gravação de campo na fila da máquina.
struct Write { field: Field, patch: Value, after: After }

/// Os canais acompanhados enquanto uma gravação deles está em voo na máquina `key`: `confirmed` é a última lista que o
/// servidor devolveu, `wanted` a da tela e `sent` a que a gravação em voo levou. Um envio por vez; sem envio, a tela
/// mostra o que a máquina tem.
struct ChannelSync { key: String, confirmed: Vec<WatchedChannel>, wanted: Vec<WatchedChannel>, sent: Vec<WatchedChannel> }

/// O que um campo de texto já cheio faz com a configuração relida.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Refresh { Keep, Adopt, Replace }

/// O estado vivo da página; os dados vêm das máquinas descobertas pelo Assistente.
#[derive(Default)]
pub(super) struct PageUi {
    overview: Remote<Overview>,
    overview_for: Option<String>,
    /// Cada leitura boa da semana: os números contam de novo a partir dela.
    overview_gen: u64,
    /// Rodadas que já estavam na atividade; a que chega depois entra descendo.
    seen_rounds: HashSet<String>,
    fresh_rounds: HashSet<String>,
    instructions: Option<Entity<TextareaState>>,
    /// A máquina cujo texto está no campo.
    instructions_for: Option<String>,
    instructions_seq: u64,
    save: Save,
    quota: Option<Entity<InputState>>,
    quota_for: Option<String>,
    new_time: Option<Entity<InputState>>,
    adding_time: bool,
    /// Horário recém-posto (entra) e o que está saindo, com quando.
    fresh_times: HashMap<String, Instant>,
    leaving_times: HashMap<String, Instant>,
    /// Máquina escolhida com o Assistente desligado: o interruptor liga nela.
    choice: Option<String>,
    /// A troca de máquina esperando o "Mover".
    moving: Option<String>,
    base_open: bool,
    notes_closed: bool,
    /// Segurar para apagar uma nota, com a máquina dela.
    hold: HoldState<String>,
    /// Notas com o DELETE em voo: a linha recolhe já.
    gone: HashMap<String, Instant>,
    /// Os avisos de erro em vigor, um por lugar da página.
    errors: Vec<(Field, String)>,
    toast: Toast,
    was_running: bool,
    /// As gravações de cada máquina na ordem em que a pessoa mexeu; a primeira está em voo. Uma por vez: duas soltas
    /// podiam chegar trocadas e a mais velha desfazer a nova no servidor.
    writes: HashMap<String, VecDeque<Write>>,
    /// Máquinas com gravação recusada: relidas quando a fila delas esvazia.
    reread: HashSet<String>,
    /// O que a última leitura pôs nos campos de texto: igual ao que está neles, não há rascunho da pessoa.
    instructions_shown: String,
    quota_shown: String,
    /// O campo do "Ignorar".
    ignore_input: Option<Entity<InputState>>,
    engines: EngineUi,
    /// Os canais do Slack da máquina do Assistente; `None` dentro do `Ok` = sem Slack ligado a ele.
    channels: Remote<Channels>,
    channels_for: Option<String>,
    channel_filter: Option<Entity<InputState>>,
    channel_sync: Option<ChannelSync>,
    /// O estado do WhatsApp do agente na máquina do Assistente, para a linha que leva à tela do WhatsApp.
    zap_line: Remote<String>,
    zap_line_for: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl PageUi {
    /// A pessoa mexeu de novo no lugar: o aviso dele sai.
    fn touch(&mut self, field: Field) { self.errors.retain(|(f, _)| *f != field); }

    /// O aviso do lugar troca pelo novo e fica até a pessoa mexer ali de novo.
    fn fail(&mut self, field: Field, text: String) {
        self.touch(field);
        self.errors.push((field, text));
    }
}

/// Campos que cada servidor controla por si: a troca de máquina nunca os leva.
// `engines` e a voz da ligação citam contas desta máquina: na outra elas não existem, e o PUT da voz com a conta que
// falta é recusado. Os vigiados, os avisos e a ligação ao dono são do número de agente desta máquina, que não vai junto.
const SERVER_FIELDS: [&str; 11] = ["beta", "notes", "enabled", "enabled_at", "configured", "engines", "call_voice", "call_voice_account",
    "watched_contacts", "whatsapp_notify", "call_owner_urgent"];

/// O que a troca de máquina leva da dona para a escolhida, ligada: toda escolha do dono que a configuração lida da
/// escolhida também tem, menos o que o servidor controla. Campo novo vai junto sem mexer aqui.
fn carried_settings(owner: &Settings, target: &Settings) -> Value {
    let (Ok(Value::Object(owner)), Ok(Value::Object(target))) = (serde_json::to_value(owner), serde_json::to_value(target)) else { return json!({}) };
    Value::Object(owner.into_iter().filter(|(key, _)| target.contains_key(key) && !SERVER_FIELDS.contains(&key.as_str())).collect())
}

/// "1 hora", "4 horas".
fn hours_label(n: u32) -> String { if n == 1 { tr("assistant_watch_hours_one") } else { tr("assistant_watch_hours").replace("{n}", &n.to_string()) } }

/// A lista do "Ignorar" com `typed` no fim, como o servidor aceita: sem vazio, sem repetido (maiúsculas não contam), cada
/// item até `IGNORED_ITEM_MAX` letras e a lista até `IGNORED_MAX`. Nada a acrescentar, `None`.
fn with_ignored(list: &[String], typed: &str) -> Option<Vec<String>> {
    let item: String = typed.trim().chars().take(IGNORED_ITEM_MAX).collect();
    let item = item.trim();
    if item.is_empty() || list.len() >= IGNORED_MAX || list.iter().any(|i| i.to_lowercase() == item.to_lowercase()) { return None; }
    Some(list.iter().cloned().chain([item.to_owned()]).collect())
}

/// Liga o Assistente na máquina `api` gravando `body`, que já leva o `enabled`; fora do Beta ela não roda, então o Beta
/// liga antes.
async fn enable_on(api: &Api, beta: bool, body: Value) -> Result<(), Failure> {
    if !beta { api.server_send(reqwest::Method::PUT, &["assistant", "beta"], Some(beta_body(true)), TIMEOUT).await?; }
    api.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(body), TIMEOUT).await.map(|_| ())
}

/// O corpo do `PUT` de `patch` numa máquina: só a mudança; no servidor anterior à API 48 (ou de versão ainda não lida), a
/// configuração lida dela com a mudança por cima. Sem a configuração lida, o servidor antigo não recebe nada.
fn settings_body(api_level: Option<u32>, settings: Option<&Settings>, patch: Value) -> Option<Value> {
    if api_level.is_some_and(|level| level >= PATCH_API) { return Some(patch); }
    let mut full = serde_json::to_value(settings?).ok()?;
    let object = full.as_object_mut()?;
    object.remove("notes");
    object.extend(patch.as_object()?.clone());
    Some(full)
}

/// O teto da confirmação de mover enquanto ela abre ou fecha; aberta, sem teto: numa coluna estreita o texto quebra em
/// várias linhas e cortaria os botões.
fn move_callout_cap(shown: f32) -> Option<f32> { (shown < 1.).then_some(90. * shown) }

/// A dona religada depois de a troca falhar com `error`: religou, ficou desligada, ou a resposta da religada se perdeu.
fn restored(back: Result<Value, Failure>, error: Failure) -> MoveFailure {
    match back {
        Ok(_) => MoveFailure::Kept(error),
        Err(lost) if lost.uncertain => MoveFailure::Unsure(error),
        Err(_) => MoveFailure::LeftOff(error),
    }
}

/// A configuração lida com as gravações da fila que ainda não voltaram por cima.
fn with_pending(mut settings: Settings, pending: &VecDeque<Write>) -> Settings {
    for write in pending { if let Some(next) = apply_patch(&settings, &write.patch) { settings = next; } }
    settings
}

/// Campo que mostra `current` diante da leitura nova `server`; `shown` é o que a leitura anterior pôs nele. Já igual,
/// adota; sem mexida da pessoa, troca; com rascunho, fica.
fn refresh(current: &str, shown: &str, server: &str) -> Refresh {
    if current == server { Refresh::Adopt } else if current == shown { Refresh::Replace } else { Refresh::Keep }
}

/// O aviso do desligar: onde a gravação falhou e as máquinas que não responderam, onde ele pode continuar ligado.
fn off_outcome(failed: &[String], unchecked: &[String]) -> Result<(), String> {
    let mut parts = Vec::new();
    if !failed.is_empty() { parts.push(tr("assistant_page_off_failed").replace("{maquinas}", &failed.join(", "))); }
    if !unchecked.is_empty() { parts.push(tr("assistant_err_unreachable").replace("{maquinas}", &and_list(unchecked))); }
    if parts.is_empty() { Ok(()) } else { Err(parts.join(". ")) }
}

/// Junta a mudança à configuração lida, como o servidor faz: campo ausente fica como está.
fn apply_patch(settings: &Settings, patch: &Value) -> Option<Settings> {
    let mut merged = serde_json::to_value(settings).ok()?;
    merged.as_object_mut()?.extend(patch.as_object()?.clone());
    serde_json::from_value(merged).ok()
}

/// "próxima rodada hoje às 14:00", "amanhã às 08:00" ou "18/12 às 08:00", no fuso deste computador.
fn next_round(next_run_at: Option<&str>, now: chrono::DateTime<Local>) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(next_run_at?).ok()?.with_timezone(&Local);
    let time = at.format("%H:%M").to_string();
    let days = (at.date_naive() - now.date_naive()).num_days();
    Some(match days {
        0 => tr("assistant_page_next_today").replace("{hora}", &time),
        1 => tr("assistant_page_next_tomorrow").replace("{hora}", &time),
        _ => tr("assistant_page_next_day").replace("{dia}", &at.format("%d/%m").to_string()).replace("{hora}", &time),
    })
}

/// "Dias úteis", "Todo dia", "3 dias por semana" ou "Nenhum dia marcado".
fn days_hint(weekdays: &[u32]) -> String {
    let mut days: Vec<u32> = weekdays.to_vec();
    days.sort();
    days.dedup();
    match days.as_slice() {
        [] => tr("assistant_page_days_none"),
        [1, 2, 3, 4, 5] => tr("assistant_page_days_work"),
        all if all.len() == 7 => tr("assistant_page_days_all"),
        some => tr("assistant_page_days_n").replace("{n}", &some.len().to_string()),
    }
}

/// "Slack, GitHub e 6 sessões"; sem app nem sessão, vazio.
fn reading_list(apps: &[String], sessions: u32) -> String {
    let mut items: Vec<String> = apps.to_vec();
    if sessions > 0 { items.push(if sessions == 1 { tr("assistant_page_one_session") } else { tr("assistant_page_sessions").replace("{n}", &sessions.to_string()) }); }
    and_list(&items)
}

fn cards_count(n: u32) -> String {
    if n == 1 { tr("assistant_page_one_card") } else { tr("assistant_page_cards").replace("{n}", &n.to_string()) }
}

/// Um texto dos argumentos de uma tool, pela primeira chave que existir.
fn argument(arguments: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| arguments.get(*key)?.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned))
}

/// A linha da atividade: o começo em negrito e o resto. `app_name` troca o id da integração pelo nome dela.
fn activity_line(activity: &Activity, app_name: &dyn Fn(&str) -> String) -> (String, String) {
    if matches!(activity.status, RoundStatus::Failed | RoundStatus::Limited) { return (tr("assistant_page_act_failed"), String::new()); }
    let asked = activity.trigger == RoundTrigger::Owner;
    if let Some(call) = activity.actions.iter().find(|call| call.tool == "new_session") {
        let name = argument(&call.arguments, &["nome", "name"]).unwrap_or_default();
        let mut rest = name;
        if let Some(machine) = argument(&call.arguments, &["servidor", "server", "machine", "maquina"]) {
            rest = tr("assistant_page_act_on").replace("{sessao}", &rest).replace("{maquina}", &machine);
        }
        if asked { rest = tr("assistant_page_act_asked").replace("{texto}", &rest); }
        return (tr("assistant_page_act_opened"), rest);
    }
    if !activity.actions.is_empty() {
        let mut tools: Vec<&str> = activity.actions.iter().map(|call| call.tool.as_str()).collect();
        tools.dedup();
        return (tr("assistant_page_act_acted"), format!("· {}", tools.join(", ")));
    }
    if activity.summary {
        let rest = if activity.cards > 0 { format!("· {}", cards_count(activity.cards)) } else { String::new() };
        return (tr("assistant_page_act_summary"), rest);
    }
    if activity.posted || activity.cards > 0 {
        let rest = if activity.cards > 0 { format!("· {}", cards_count(activity.cards)) } else { String::new() };
        return (tr("assistant_page_act_posted"), rest);
    }
    let apps: Vec<String> = activity.integrations_read.iter().map(|id| app_name(id)).collect();
    let read = reading_list(&apps, activity.sessions_read);
    (tr("assistant_page_act_quiet"), if read.is_empty() { String::new() } else { format!("· {}", tr("assistant_page_act_read").replace("{lista}", &read)) })
}

/// "11:00" hoje, "ontem", ou o dia.
fn activity_time(at: &str, now: chrono::DateTime<Local>) -> String {
    let Some(at) = chrono::DateTime::parse_from_rfc3339(at).ok().map(|at| at.with_timezone(&Local)) else { return String::new() };
    if (now - at).num_seconds() < 60 { return tr("assistant_page_now"); }
    match (now.date_naive() - at.date_naive()).num_days() {
        0 => at.format("%H:%M").to_string(),
        1 => tr("assistant_page_yesterday"),
        _ => at.format("%d/%m").to_string(),
    }
}

/// Notebook pelo nome; o resto é computador de mesa.
fn laptop(label: &str, host: &str) -> bool {
    let text = format!("{label} {host}").to_lowercase();
    ["note", "book", "laptop"].iter().any(|word| text.contains(word))
}

/// O logo de uma cor do catálogo para uma integração sem logo colorido.
fn mono_logo(app: &Integration) -> Option<&'static str> {
    let text = format!("{} {}", app.id, app.name).to_lowercase();
    MONO_LOGOS.iter().find(|logo| text.contains(*logo)).map(|logo| if *logo == "jira" { "atlassian" } else { logo })
}

fn logo_mark(logo: Logo, size: f32) -> AnyElement {
    match logo {
        Logo::Color(logo) => img(logo_image(logo)).size(px(size)).into_any_element(),
        Logo::Mono(name) => svg().path(SharedString::from(format!("integrations/{name}.svg"))).size(px(size)).text_color(theme::text()).into_any_element(),
        Logo::Glyph(glyph) => div().text_size(px(size * 0.75)).text_color(theme::text()).child(glyph).into_any_element(),
        Logo::Letter(letter) => div().text_size(px(size * 0.75)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(letter).into_any_element(),
    }
}

fn app_logo(app: &Integration) -> Logo {
    match (app.logo, mono_logo(app)) {
        (Some(logo), _) => Logo::Color(logo),
        (None, Some(name)) => Logo::Mono(name),
        (None, None) => Logo::Letter(app.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
    }
}

/// O que ele lê em cada app do catálogo, com as palavras do desenho da página.
fn app_reads(logo: IntegrationLogo) -> String {
    tr(match logo {
        IntegrationLogo::Slack => "assistant_page_app_slack",
        IntegrationLogo::Gmail => "assistant_page_app_gmail",
        IntegrationLogo::GoogleCalendar => "assistant_page_app_calendar",
    })
}

/// A ficha com × da página (horários, Ignorar): `remove` tira o item; `label` é o nome lido pelo leitor de tela no ×.
fn removable_chip(id: SharedString, content: impl IntoElement, label: String, remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    div().flex().items_center().gap(px(4.)).pl(px(10.)).pr(px(6.)).py(px(4.)).rounded_full().bg(s2()).border_1().border_color(theme::border_strong())
        .text_size(px(12.5)).text_color(theme::body_text())
        .child(content)
        .child(press(id, Look::Ghost).px(px(4.)).py_0().rounded_full().border_0().text_color(theme::faint()).accessibility_label(label).child("×")
            .on_click(remove))
}

/// A bolinha de escolha dos cartões de opção.
pub(crate) fn radio_dot(on: bool) -> Div {
    div().size(px(15.)).flex_shrink_0().rounded_full().border(px(1.5)).border_color(if on { theme::accent() } else { theme::border_strong() })
        .flex().items_center().justify_center()
        .when(on, |el| el.child(div().size(px(6.)).rounded_full().bg(theme::accent())))
}

fn hint(text: String) -> Div { div().mt(px(8.)).text_size(px(12.)).text_color(theme::faint()).whitespace_normal().child(text) }

/// Uma etiqueta (máquina, tipo de ferramenta); a de destaque leva a cor dela.
pub(crate) fn tag(text: String, accent: bool) -> Div {
    div().text_size(px(11.)).px(px(7.)).py(px(1.)).rounded_full().bg(s3()).border_1()
        .border_color(if accent { theme::accent().opacity(0.4) } else { theme::border() })
        .text_color(if accent { theme::accent_text() } else { theme::muted() }).child(text)
}

/// A faixa de apps passando, numa view própria; para com o ponteiro em cima.
#[derive(IntoElement)]
struct Marquee;

struct MarqueeView { shift: f32, last: Option<Instant>, hovered: bool, width: Rc<std::cell::Cell<f32>>, visible: Rc<std::cell::Cell<bool>> }

impl Render for MarqueeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let moving = chrome::motion_allowed(cx) && !self.hovered && self.visible.get();
        let dt = self.last.map_or(0., |last| now.saturating_duration_since(last).as_secs_f32()).min(0.1);
        self.last = Some(now);
        if moving {
            self.shift = (self.shift + dt / motion::ASSISTANT_MARQUEE.as_secs_f32()).fract();
            window.request_animation_frame();
        }
        let half = self.width.get();
        let pill = |(name, logo): (&'static str, Logo)| div().flex_shrink_0().flex().items_center().gap(px(8.)).pl(px(8.)).pr(px(14.)).py(px(7.))
            .rounded_full().bg(s2()).border_1().border_color(theme::border()).text_size(px(13.)).text_color(theme::body_text()).whitespace_nowrap()
            .child(div().size(px(22.)).rounded(px(6.)).bg(s3()).flex().items_center().justify_center().child(logo_mark(logo, 14.)))
            .child(name);
        let (width, visible) = (self.width.clone(), self.visible.clone());
        let track = |measure: bool| {
            let (width, visible) = (width.clone(), visible.clone());
            div().flex_shrink_0().flex().gap(px(8.)).pr(px(8.)).children(MARQUEE.into_iter().map(pill))
                .when(measure, |el| el.child(canvas(move |bounds, window, _| {
                    width.set(f32::from(bounds.size.width));
                    visible.set(window.content_mask().bounds.intersects(&bounds));
                }, |_, _, _, _| {}).absolute().inset_0()))
        };
        let fade = |left: bool| div().absolute().top_0().bottom_0().w(px(40.)).map(|el| if left { el.left_0() } else { el.right_0() })
            .bg(linear_gradient(if left { 90. } else { 270. }, linear_color_stop(theme::settings_card(), 0.), linear_color_stop(transparent_black(), 1.)));
        div().id("assistant-page-marquee").relative().overflow_hidden().mx(px(-22.)).py(px(4.))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| { this.hovered = *hovered; cx.notify(); }))
            .child(div().relative().left(px(22. - self.shift * half)).flex().child(track(true).relative()).child(track(false)))
            .child(fade(true)).child(fade(false))
    }
}

impl RenderOnce for Marquee {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let view = chrome::keyed_view("assistant-page-marquee-view".into(), window, cx, |cx| {
            chrome::pulse(Duration::ZERO, |v: &MarqueeView| !v.hovered, cx);
            MarqueeView { shift: 0., last: None, hovered: false, width: Rc::new(std::cell::Cell::new(0.)), visible: Rc::new(std::cell::Cell::new(true)) }
        });
        view.cached(StyleRefinement::default().w_full().h(px(44.)))
    }
}

impl Hangar {
    /// A página aberta agora (e não a caixa ao vivo da Aparência por cima da conversa).
    pub(in crate::app) fn assistant_page_open(&self) -> bool {
        self.settings == Some(super::super::settings::Page::Assistant) && !self.settings_ui.live
    }

    /// Abrir a página relê as máquinas: o que outra tela mudou aparece.
    pub(in crate::app) fn assistant_page_opened(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.assistant.page;
        (page.moving, page.adding_time) = (None, false);
        page.hold.clear();
        page.errors.clear();
        page.gone.clear();
        // A lista de canais relê ao abrir: o Slack pode ter sido conectado na tela de integrações.
        page.channels_for = None;
        page.overview_for = None;
        // O número de agente pode ter mudado na tela do WhatsApp.
        page.zap_line_for = None;
        // As contas também: o login de uma conta nova acontece na tela de Contas.
        page.engines.lists_for = None;
        self.discover_assistant(cx);
    }

    /// A máquina que a página mostra e onde grava: a dona; desligado, a escolhida aqui ou, entre as que já responderam, a
    /// que o interruptor ligaria.
    fn page_machine(&self) -> Option<&Machine> {
        if let Some(owner) = self.assistant_owner() { return Some(owner); }
        let a = &self.assistant;
        a.page.choice.as_ref().and_then(|key| a.machines.iter().find(|m| &m.key == key && m.status.ready().is_some()))
            .or_else(|| page_fallback(&a.machines, &self.active_key()))
    }

    /// Rodada em curso na dona, pelo estado dela; o pedido do "Rodar agora" em voo não é rodada.
    fn assistant_round_running(&self) -> bool {
        self.assistant_owner().and_then(|m| m.status.ready()).is_some_and(|s| s.running)
    }

    fn assistant_running(&self) -> bool { self.assistant_round_running() || self.assistant.busy.contains("run") }

    pub(super) fn page_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.assistant.page.toast.show(text, cx);
    }

    fn load_assistant_overview(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else { return };
        let page = &mut self.assistant.page;
        page.overview_for = Some(key.clone());
        let seq = page.overview.start();
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "overview"], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, _| {
            let page = &mut this.assistant.page;
            if page.overview_for.as_deref() != Some(key.as_str()) { return; }
            let value = match result {
                Ok(value) => serde_json::from_value::<Overview>(value).map_err(|_| tr("invalid_response")),
                Err(error) if error.status == Some(404) => Err(tr("assistant_page_overview_old")),
                Err(error) => Err(Self::assistant_failure(&error)),
            };
            if !page.overview.finish(seq, value) { return; }
            let Some(overview) = page.overview.ok() else { return };
            let rounds: Vec<String> = overview.activity.iter().map(|a| a.round.clone()).collect();
            // Na primeira leitura tudo já estava lá; depois, o que não estava entra descendo.
            page.fresh_rounds = if page.seen_rounds.is_empty() { HashSet::new() } else { rounds.iter().filter(|r| !page.seen_rounds.contains(*r)).cloned().collect() };
            page.seen_rounds.extend(rounds);
            page.overview_gen += 1;
        });
    }

    fn load_assistant_zap_line(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else { return };
        let page = &mut self.assistant.page;
        page.zap_line_for = Some(key.clone());
        let seq = page.zap_line.start();
        run_no_window(&self.runtime, async move { api.server_read(&["zap"], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, _| {
            let page = &mut this.assistant.page;
            if page.zap_line_for.as_deref() != Some(key.as_str()) { return; }
            // Servidor sem o zap (404) ou sem resposta: a linha não aparece.
            let value = result.map_err(|error| Self::assistant_failure(&error)).and_then(super::super::whatsapp::assistant_line);
            page.zap_line.finish(seq, value);
        });
    }

    /// A linha "WhatsApp do agente": a tela do WhatsApp na máquina do Assistente, já no número de agente.
    fn open_agent_whatsapp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.assistant_owner().map(|m| m.key.clone()) && !self.is_active_key(&key)
            && let Some(entry) = self.servers.iter().find(|s| super::servers::norm(&s.address) == key).cloned() {
            self.activate_server(entry, window, cx);
        }
        self.show_agent_number();
        self.open_settings(super::super::settings::Page::WhatsApp, window, cx);
    }

    fn load_assistant_channels(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else { return };
        let page = &mut self.assistant.page;
        // Outra máquina: a lista da anterior sai antes, senão os interruptores dela gravariam na nova.
        if page.channels_for.as_deref() != Some(key.as_str()) { page.channels.reset(); }
        page.channels_for = Some(key.clone());
        let seq = page.channels.start();
        run_no_window(&self.runtime, async move { api.server_read(&["assistant", "slack", "channels"], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, _| {
            if this.assistant.page.channels_for.as_deref() != Some(key.as_str()) { return; }
            // A ordem fica a da chegada: marcados primeiro; o toque não reordena sob o dedo.
            let watched = this.assistant.machines.iter().find(|m| m.key == key).and_then(|m| m.status.ready())
                .map(|s| s.settings.watched_channels.clone()).unwrap_or_default();
            let code = |error: &Failure| error.code.clone().unwrap_or_default();
            let value = match result {
                Ok(value) => serde_json::from_value::<Vec<SlackChannel>>(value["channels"].clone())
                    .map(|channels| Channels::List { channels: arrival_order(channels, &watched), complete: value["complete"] != false,
                        integration: value["integration"].as_str().map(str::to_owned) })
                    .map_err(|_| tr("invalid_response")),
                Err(error) if error.status == Some(404) && code(&error) == "assistant_slack_missing" => Ok(Channels::Missing),
                Err(error) if error.status == Some(409) && code(&error) == "assistant_slack_excluded" => Ok(Channels::Excluded),
                Err(error) => Err(Self::assistant_failure(&error)),
            };
            this.assistant.page.channels.finish(seq, value);
        });
    }

    /// Marca ou desmarca um canal do Slack; acima do teto, só o aviso. A tela muda já; sem envio em voo, este começa.
    fn set_channel(&mut self, channel: WatchedChannel, follow: bool, cx: &mut Context<Self>) {
        let Some(key) = self.page_machine_key() else { return };
        let Some(shown) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.watched_channels.clone()) else { return };
        self.assistant.page.touch(Field::Channels);
        let Some(next) = with_channel(&shown, channel, follow) else {
            self.assistant.page.fail(Field::Channels, tr("assistant_channels_full").replace("{n}", &WATCHED_MAX.to_string()));
            return cx.notify();
        };
        self.show_channels(&key, next.clone());
        match self.assistant.page.channel_sync.as_mut().filter(|sync| sync.key == key) {
            Some(sync) => sync.wanted = next,
            None => {
                self.assistant.page.channel_sync = Some(ChannelSync { key: key.clone(), confirmed: shown, wanted: next.clone(), sent: next });
                self.send_channels(key, cx);
            }
        }
        cx.notify();
    }

    /// Manda a lista da tela: relê a máquina e grava a diferença desta tela por cima da lista de agora, para não
    /// desfazer o que outro aparelho mudou no meio tempo.
    fn send_channels(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(sync) = self.assistant.page.channel_sync.as_mut().filter(|sync| sync.key == key) else { return };
        sync.sent = sync.wanted.clone();
        let (confirmed, wanted) = (sync.confirmed.clone(), sync.wanted.clone());
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else {
            return self.finish_channels(key, Err(tr("assistant_err_settings_unread")), cx);
        };
        run_no_window(&self.runtime, async move {
            let now = api.server_read(&["assistant"], &[], TIMEOUT).await?;
            // Sem a lista lida, a base é a última resposta: a diferença desta tela ainda vale sobre ela.
            let current = serde_json::from_value::<Vec<WatchedChannel>>(now["settings"]["watched_channels"].clone()).unwrap_or_else(|_| confirmed.clone());
            let body = json!({ "watched_channels": merge_channels(&current, &confirmed, &wanted) });
            api.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(body), TIMEOUT).await
        }, cx, move |this: &mut Self, result, cx| this.finish_channels(key, result.map_err(|error| Self::assistant_failure(&error)), cx));
    }

    /// A resposta da gravação dos canais: vira a lista confirmada; a tela mudou desde o envio, manda de novo; recusada,
    /// a tela volta à confirmada com o aviso.
    fn finish_channels(&mut self, key: String, result: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(sync) = self.assistant.page.channel_sync.as_mut().filter(|sync| sync.key == key) else { return };
        let saved = result.and_then(|value| serde_json::from_value::<Settings>(value).map_err(|_| tr("invalid_response")));
        let failed = match saved {
            Ok(saved) => {
                sync.confirmed = saved.watched_channels;
                if sync.wanted != sync.sent { return self.send_channels(key, cx); }
                None
            }
            Err(error) => Some(error),
        };
        let confirmed = sync.confirmed.clone();
        self.assistant.page.channel_sync = None;
        self.show_channels(&key, confirmed);
        match failed {
            None => self.page_toast(tr("assistant_page_saved"), cx),
            Some(error) => self.assistant.page.fail(Field::Channels, tr("assistant_page_save_failed").replace("{erro}", &error)),
        }
        cx.notify();
    }

    fn show_channels(&mut self, key: &str, list: Vec<WatchedChannel>) {
        if let Some(Machine { status: Probe::Ready(status), .. }) = self.assistant.machines.iter_mut().find(|m| m.key == key) {
            status.settings.watched_channels = list;
        }
    }

    /// Grava só o que mudou na máquina `key`, na fila dela; a tela já mostra a mudança, e a resposta é o que fica.
    fn patch_assistant(&mut self, key: String, field: Field, patch: Value, after: After, cx: &mut Context<Self>) {
        let Some(machine) = self.assistant.machines.iter_mut().find(|m| m.key == key) else { return };
        if let Probe::Ready(status) = &mut machine.status && let Some(next) = apply_patch(&status.settings, &patch) { status.settings = next; }
        self.queue_assistant(key, Write { field, patch, after }, cx);
    }

    fn queue_assistant(&mut self, key: String, write: Write, cx: &mut Context<Self>) {
        let Some(machine) = self.assistant.machines.iter_mut().find(|m| m.key == key) else { return };
        let queue = self.assistant.page.writes.entry(key.clone()).or_default();
        queue.push_back(write);
        let idle = queue.len() == 1;
        cx.notify();
        if idle { self.send_next_write(key, cx); }
    }

    /// Manda a primeira gravação da fila de `key`; com a fila vazia, relê a máquina se alguma foi recusada.
    fn send_next_write(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(patch) = self.assistant.page.writes.get(&key).and_then(VecDeque::front).map(|write| write.patch.clone()) else {
            self.assistant.page.writes.remove(&key);
            if self.assistant.page.reread.remove(&key) { self.discover_assistant(cx); }
            return;
        };
        let Some((api, body)) = self.assistant.machines.iter().find(|m| m.key == key)
            .and_then(|m| Some((m.api.clone(), settings_body(m.effective_api_level(), m.status.ready().map(|s| &s.settings), patch)?))) else {
            return self.finish_write(key, Err(tr("assistant_err_settings_unread")), cx);
        };
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(body), TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| this.finish_write(key, result.map_err(|error| Self::assistant_failure(&error)), cx));
    }

    /// A resposta da primeira gravação da fila de `key`: aplica e manda a seguinte.
    fn finish_write(&mut self, key: String, result: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(Write { field, after, .. }) = self.assistant.page.writes.get_mut(&key).and_then(VecDeque::pop_front) else { return };
        match result {
            Ok(value) => {
                if let Ok(saved) = serde_json::from_value::<Settings>(value)
                    && let Some(Machine { status: Probe::Ready(status), .. }) = self.assistant.machines.iter_mut().find(|m| m.key == key) {
                    status.settings = saved;
                }
                // A resposta é o gravado até esta; o que ainda espera na fila continua na tela.
                self.reapply_pending_writes(&key);
                // Ligar ou desligar o Slack em "Ele usa" muda o que a lista de canais responde: ela relê.
                if field == Field::Apps { self.assistant.page.channels_for = None; }
                match after {
                    After::Toast(text) => self.page_toast(text, cx),
                    After::Instructions(at) if self.assistant.page.instructions_seq == at => {
                        self.assistant.page.save = Save::Saved(Instant::now());
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(SAVED_FOR).await;
                            let _ = this.update(cx, |_, cx| cx.notify());
                        }).detach();
                    }
                    _ => {}
                }
            }
            Err(error) => {
                let page = &mut self.assistant.page;
                page.fail(field, tr("assistant_page_save_failed").replace("{erro}", &error));
                if let After::Instructions(_) = after { page.save = Save::Failed; }
                // A tela mostrou a mudança antes da resposta: relida quando a fila acabar, volta ao que está gravado.
                page.reread.insert(key.clone());
            }
        }
        cx.notify();
        self.send_next_write(key, cx);
    }

    /// A máquina voltou a responder: o que a página pediu com ela calada falhou junto e é lido de novo.
    pub(super) fn reread_failed_page_lists(&mut self) {
        fn failed<T>(list: &Remote<T>) -> bool { matches!(list.value, Some(Err(_))) }
        let page = &mut self.assistant.page;
        if failed(&page.overview) { page.overview_for = None; }
        if failed(&page.channels) { page.channels_for = None; }
        if failed(&page.zap_line) { page.zap_line_for = None; }
    }

    /// Põe por cima da configuração lida de `key` as gravações da fila dela que ainda não voltaram.
    /// Com os canais em gravação, a tela continua mostrando a lista dela.
    pub(super) fn reapply_pending_writes(&mut self, key: &str) {
        let page = &self.assistant.page;
        let Some(Machine { status: Probe::Ready(status), .. }) = self.assistant.machines.iter_mut().find(|m| m.key == key) else { return };
        if let Some(pending) = page.writes.get(key) { status.settings = with_pending(std::mem::take(&mut status.settings), pending); }
        if let Some(sync) = page.channel_sync.as_ref().filter(|sync| sync.key == key) { status.settings.watched_channels = sync.wanted.clone(); }
    }

    /// O "Rodar agora" recusado: o aviso fica na página, que só anuncia o fim de uma rodada que começou.
    pub(super) fn assistant_page_run_failed(&mut self, error: &Failure) {
        self.assistant.page.fail(Field::Run, tr("assistant_page_run_failed").replace("{erro}", &Self::assistant_failure(error)));
    }

    /// O interruptor de todas as máquinas e a troca de máquina se excluem: um não começa com o outro em voo.
    pub(in crate::app) fn assistant_switching(&self) -> bool { self.assistant.busy.contains("master") || self.assistant.busy.contains("move") }

    /// Grava o que a pessoa acabou de mexer em `field` na máquina da página; o aviso velho dali sai.
    fn patch_page(&mut self, field: Field, patch: Value, after: After, cx: &mut Context<Self>) {
        let Some(key) = self.page_machine().map(|m| m.key.clone()) else { return };
        self.assistant.page.touch(field);
        self.patch_assistant(key, field, patch, after, cx);
    }

    /// O interruptor do topo, que vale para todas as máquinas. Ligar: na dona (sem ela, na escolhida ou na que o Beta
    /// apontaria), com o Beta ligado antes se preciso. Desligar: em toda máquina com o Assistente ligado.
    pub(in crate::app) fn set_assistant_everywhere(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Window, &mut Context<Self>) + 'static) {
        if self.assistant_switching() { return; }
        if on {
            let Some(machine) = self.page_machine() else { return then(self, Err(tr("assistant_err_no_machine")), window, cx) };
            let Some((beta, body)) = machine.status.ready()
                .and_then(|s| Some((s.settings.beta, settings_body(machine.effective_api_level(), Some(&s.settings), json!({ "enabled": true }))?))) else {
                return then(self, Err(tr("assistant_err_settings_unread")), window, cx);
            };
            let api = machine.api.clone();
            self.assistant.busy.insert("master".into());
            run(&self.runtime, async move { enable_on(&api, beta, body).await }, window, cx, move |this: &mut Self, result, window, cx| {
                this.assistant.busy.remove("master");
                this.discover_assistant(cx);
                then(this, result.map_err(|error| Self::assistant_failure(&error)), window, cx);
            });
        } else {
            let targets: Vec<(String, Api, Option<Value>)> = self.assistant.machines.iter()
                .filter_map(|m| m.status.ready().filter(|s| s.settings.enabled)
                    .map(|s| (m.label.clone(), m.api.clone(), settings_body(m.effective_api_level(), Some(&s.settings), json!({ "enabled": false })))))
                .collect();
            // A que não respondeu não dá para desligar nem conferir: lá ele pode continuar ligado.
            let mut unchecked = unreachable_machines(&self.assistant.machines);
            unchecked.extend(self.assistant.machines.iter().filter(|m| matches!(m.status, Probe::Loading)).map(|m| m.label.clone()));
            if targets.is_empty() { return then(self, off_outcome(&[], &unchecked), window, cx); }
            self.assistant.busy.insert("master".into());
            run(&self.runtime, async move {
                // Sem corpo é servidor antigo sem a configuração lida: mandar só o campo apagaria o resto dela.
                let saves = targets.into_iter().map(|(label, api, body)| async move {
                    let Some(body) = body else { return (label, None) };
                    (label, Some(api.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(body), TIMEOUT).await))
                });
                Ok::<_, Failure>(futures::future::join_all(saves).await)
            }, window, cx, move |this: &mut Self, result, window, cx| {
                this.assistant.busy.remove("master");
                this.discover_assistant(cx);
                let failed: Vec<String> = match result {
                    Ok(saves) => saves.into_iter().filter_map(|(label, saved)| match saved {
                        None => Some(with_reason(&label, &tr("assistant_err_settings_unread"))),
                        Some(r) => r.err().map(|e| with_reason(&label, &Self::assistant_failure(&e))),
                    }).collect(),
                    Err(error) => vec![Self::assistant_failure(&error)],
                };
                then(this, off_outcome(&failed, &unchecked), window, cx);
            });
        }
    }

    /// "Mover": desliga a dona (ligada antes, ela continuaria vencendo) e liga a escolhida com a configuração da dona, o
    /// Beta antes se preciso. Se a escolhida recusar, a dona religa; se nem isso der, o aviso diz que ele ficou desligado.
    /// Resposta perdida no desligar da dona é conferida: desligada, ela religa antes de o aviso dizer que ficou.
    fn move_assistant(&mut self, to: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant_switching() { return; }
        let Some((owner, owner_label, carried, off, back)) = self.assistant_owner().and_then(|m| {
            let settings = &m.status.ready()?.settings;
            let body = |patch: Value| settings_body(m.effective_api_level(), Some(settings), patch);
            Some((m.api.clone(), m.label.clone(), settings.clone(), body(json!({ "enabled": false }))?, body(json!({ "enabled": true }))?))
        }) else { return };
        let Some((api, beta, label, on)) = self.assistant.machines.iter().find(|m| m.key == to).and_then(|m| {
            let status = m.status.ready()?;
            let mut patch = carried_settings(&carried, &status.settings);
            patch["enabled"] = json!(true);
            Some((m.api.clone(), status.settings.beta, m.label.clone(), settings_body(m.effective_api_level(), Some(&status.settings), patch)?))
        }) else { return };
        self.assistant.busy.insert("move".into());
        self.assistant.page.touch(Field::Move);
        run(&self.runtime, async move {
            let moved: Result<(), MoveFailure> = async {
                if let Err(error) = owner.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(off), TIMEOUT).await {
                    if !error.uncertain { return Err(MoveFailure::Kept(error)); }
                    // A resposta se perdeu, mas o desligar pode ter entrado.
                    let read = owner.server_read(&["assistant"], &[], TIMEOUT).await.ok().and_then(|value| serde_json::from_value::<Status>(value).ok());
                    return Err(match read {
                        Some(status) if status.settings.enabled => MoveFailure::Kept(error),
                        Some(_) => restored(owner.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(back), TIMEOUT).await, error),
                        None => MoveFailure::Unsure(error),
                    });
                }
                if let Err(error) = enable_on(&api, beta, on).await {
                    return Err(restored(owner.server_send(reqwest::Method::PUT, &["assistant", "settings"], Some(back), TIMEOUT).await, error));
                }
                Ok(())
            }.await;
            Ok::<_, Failure>(moved)
        }, window, cx, move |this: &mut Self, result, _, cx| {
            this.assistant.busy.remove("move");
            this.assistant.page.moving = None;
            match result.unwrap_or_else(|error| Err(MoveFailure::Kept(error))) {
                Ok(()) => this.page_toast(tr("assistant_page_moved").replace("{maquina}", &label), cx),
                Err(MoveFailure::Kept(error)) => this.assistant.page.fail(Field::Move,
                    tr("assistant_page_move_failed").replace("{erro}", &Self::assistant_failure(&error))),
                Err(MoveFailure::LeftOff(error)) => this.assistant.page.fail(Field::Move, tr("assistant_page_move_left_off")
                    .replace("{erro}", &Self::assistant_failure(&error)).replace("{maquina}", &owner_label)),
                Err(MoveFailure::Unsure(error)) => this.assistant.page.fail(Field::Move, tr("assistant_page_move_unsure")
                    .replace("{erro}", &Self::assistant_failure(&error)).replace("{maquina}", &owner_label)),
            }
            this.discover_assistant(cx);
        });
    }

    /// Clique numa máquina: a dona fecha a confirmação; outra abre a confirmação. Desligado, só marca onde ligar.
    fn pick_assistant_machine(&mut self, key: String, cx: &mut Context<Self>) {
        let owner = self.assistant.owner.clone();
        let page = &mut self.assistant.page;
        match owner {
            None => page.choice = Some(key),
            Some(owner) if owner == key => page.moving = None,
            Some(_) => page.moving = Some(key),
        }
        cx.notify();
    }

    /// Os campos de texto da página, criados uma vez e cheios com o que a máquina tem quando ela muda.
    fn sync_page_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant.page.instructions.is_none() {
            // O exemplo fica fora do campo: o do kit não quebra a linha, e o do desenho ocupa três.
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 16));
            let quota = cx.new(|cx| InputState::new(window, cx).placeholder("90"));
            let time = cx.new(|cx| InputState::new(window, cx).placeholder("16:00"));
            let subscriptions = vec![
                cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) {
                    this.instructions_changed(window, cx);
                }),
                cx.subscribe_in(&quota, window, |this: &mut Self, _, event: &InputEvent, _, cx| if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.save_quota(cx);
                }),
                cx.subscribe_in(&time, window, |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_time(window, cx),
                    InputEvent::Blur if input.read(cx).value().trim().is_empty() => { this.assistant.page.adding_time = false; cx.notify(); }
                    _ => {}
                }),
            ];
            let ignore = cx.new(|cx| InputState::new(window, cx).placeholder(tr("assistant_watch_ignore_placeholder")));
            let mut subscriptions = subscriptions;
            subscriptions.push(cx.subscribe_in(&ignore, window, |this: &mut Self, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) {
                this.add_ignored(window, cx);
            }));
            let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr("assistant_channels_filter")));
            subscriptions.push(cx.subscribe_in(&filter, window, |_: &mut Self, _, event: &InputEvent, _, cx| if matches!(event, InputEvent::Change) { cx.notify(); }));
            let page = &mut self.assistant.page;
            (page.instructions, page.quota, page.new_time, page.ignore_input, page._subscriptions) = (Some(input), Some(quota), Some(time), Some(ignore), subscriptions);
            page.channel_filter = Some(filter);
        }
        let Some((key, settings)) = self.page_machine().and_then(|m| Some((m.key.clone(), m.status.ready()?.settings.clone()))) else { return };
        // Outra máquina enche de novo; a mesma relida atualiza o campo que a pessoa não está mexendo.
        let page = &mut self.assistant.page;
        if let Some(input) = page.instructions.clone() {
            let current = input.read(cx).value().to_string();
            let action = if page.instructions_for.as_ref() == Some(&key) { refresh(&current, &page.instructions_shown, &settings.instructions) } else {
                page.instructions_for = Some(key.clone());
                page.save = Save::Idle;
                Refresh::Replace
            };
            if action != Refresh::Keep { page.instructions_shown = settings.instructions.clone(); }
            if action == Refresh::Replace { input.update(cx, |input, cx| input.set_value(settings.instructions.clone(), window, cx)); }
        }
        let page = &mut self.assistant.page;
        if let Some(quota) = page.quota.clone() {
            let server = settings.quota_ceiling_pct.to_string();
            let typed = quota.read(cx).value().to_string();
            // "90%" é o mesmo "90" que a leitura pôs: não é rascunho.
            let current = parse_quota(&typed).map(|v| v.to_string()).unwrap_or(typed);
            let action = if page.quota_for.as_ref() == Some(&key) { refresh(&current, &page.quota_shown, &server) } else {
                page.quota_for = Some(key);
                Refresh::Replace
            };
            if action != Refresh::Keep { page.quota_shown = server.clone(); }
            if action == Refresh::Replace { quota.update(cx, |input, cx| input.set_value(server, window, cx)); }
        }
    }

    /// O texto mudou (tecla, sugestão ou colagem): grava 700 ms depois da última mudança; acima do teto, corta e grava o
    /// cortado. O `set_value` não avisa a mudança: quem troca o texto por ele chama aqui.
    fn instructions_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.page.instructions.clone() else { return };
        let mut text = input.read(cx).value().to_string();
        if text.chars().count() > MAX_INSTRUCTIONS {
            text = text.chars().take(MAX_INSTRUCTIONS).collect();
            input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        }
        let Some(key) = self.assistant.page.instructions_for.clone() else { return };
        let saved = self.assistant.machines.iter().find(|m| m.key == key).and_then(|m| m.status.ready()).map(|s| s.settings.instructions.clone());
        let page = &mut self.assistant.page;
        page.touch(Field::Instructions);
        page.instructions_seq += 1;
        let seq = page.instructions_seq;
        // Voltou ao que está gravado (ou é o próprio texto posto pela leitura): nada a gravar.
        if saved.as_deref() == Some(text.as_str()) {
            if page.save == Save::Saving { page.save = Save::Idle; }
            return cx.notify();
        }
        page.save = Save::Saving;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let _ = this.update(cx, |this, cx| if this.assistant.page.instructions_seq == seq {
                this.patch_assistant(key, Field::Instructions, json!({ "instructions": text }), After::Instructions(seq), cx);
            });
        }).detach();
    }

    fn add_suggestion(&mut self, phrase: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.page.instructions.clone() else { return };
        let text = input.read(cx).value().trim().to_owned();
        let next = if text.is_empty() { phrase } else { format!("{text}\n{phrase}") };
        input.update(cx, |input, cx| input.set_value(next, window, cx));
        self.instructions_changed(window, cx);
    }

    fn save_quota(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.page.quota.clone() else { return };
        let Some(current) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.quota_ceiling_pct) else { return };
        match parse_quota(&input.read(cx).value()) {
            Some(value) if value == current => {}
            Some(value) => self.patch_page(Field::Quota, json!({ "quota_ceiling_pct": value }), After::Toast(tr("assistant_page_saved")), cx),
            None => { self.assistant.page.fail(Field::Quota, tr("assistant_err_quota")); cx.notify(); }
        }
    }

    fn add_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.page.new_time.clone() else { return };
        let Some(mut times) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.times.clone()) else { return };
        let Some(added) = parse_times(&input.read(cx).value()).and_then(|t| t.into_iter().next()) else {
            self.assistant.page.fail(Field::Times, tr("assistant_err_times"));
            return cx.notify();
        };
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let page = &mut self.assistant.page;
        page.adding_time = false;
        if times.contains(&added) { return cx.notify(); }
        page.fresh_times.insert(added.clone(), Instant::now());
        times.push(added);
        times.sort();
        self.patch_page(Field::Times, json!({ "times": times }), After::Toast(tr("assistant_page_saved")), cx);
    }

    /// O × do horário: a etiqueta sai em 120 ms e só então a lista nova grava, na máquina do clique (a página pode ter
    /// trocado de máquina na espera).
    fn remove_time(&mut self, time: String, cx: &mut Context<Self>) {
        let Some(key) = self.page_machine_key() else { return };
        if self.assistant.page.leaving_times.insert(time.clone(), Instant::now()).is_some() { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let _ = this.update(cx, |this, cx| {
                this.assistant.page.leaving_times.remove(&time);
                let Some(mut times) = this.assistant.machines.iter().find(|m| m.key == key).and_then(|m| m.status.ready())
                    .map(|s| s.settings.times.clone()) else { return cx.notify() };
                times.retain(|t| *t != time);
                this.assistant.page.touch(Field::Times);
                this.patch_assistant(key, Field::Times, json!({ "times": times }), After::Toast(tr("assistant_page_saved")), cx);
            });
        }).detach();
        cx.notify();
    }

    fn toggle_weekday(&mut self, day: u32, cx: &mut Context<Self>) {
        let Some(mut days) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.weekdays.clone()) else { return };
        if days.contains(&day) { days.retain(|d| *d != day) } else { days.push(day) }
        days.sort();
        self.patch_page(Field::Weekdays, json!({ "weekdays": days }), After::Toast(tr("assistant_page_saved")), cx);
    }

    /// Um dos interruptores do "O que ele acompanha": `field` é o campo da configuração.
    fn set_watch(&mut self, field: &'static str, on: bool, cx: &mut Context<Self>) {
        self.patch_page(Field::Watch, json!({ field: on }), After::Toast(tr("assistant_page_saved")), cx);
    }

    fn set_pending_after(&mut self, hours: u32, cx: &mut Context<Self>) {
        if self.page_machine().and_then(|m| m.status.ready()).is_some_and(|s| s.settings.pending_after_hours == hours) { return; }
        self.patch_page(Field::Watch, json!({ "pending_after_hours": hours }), After::Toast(tr("assistant_page_saved")), cx);
    }

    /// Adicionar do "Ignorar": o que está no campo entra no fim da lista; repetido só limpa o campo.
    fn add_ignored(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.assistant.page.ignore_input.clone() else { return };
        let Some(list) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.ignored.clone()) else { return };
        let typed = input.read(cx).value().to_string();
        if typed.trim().is_empty() { return; }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        match with_ignored(&list, &typed) {
            Some(next) => self.patch_page(Field::Ignore, json!({ "ignored": next }), After::Toast(tr("assistant_page_saved")), cx),
            None => cx.notify(),
        }
    }

    fn remove_ignored(&mut self, item: String, cx: &mut Context<Self>) {
        let Some(mut list) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.ignored.clone()) else { return };
        list.retain(|i| *i != item);
        self.patch_page(Field::Ignore, json!({ "ignored": list }), After::Toast(tr("assistant_page_saved")), cx);
    }

    fn toggle_app(&mut self, id: String, use_it: bool, cx: &mut Context<Self>) {
        let Some(mut excluded) = self.page_machine().and_then(|m| m.status.ready()).map(|s| s.settings.excluded_integrations.clone()) else { return };
        excluded.retain(|e| *e != id);
        if !use_it { excluded.push(id); }
        let toast = tr(if use_it { "assistant_page_app_on" } else { "assistant_page_app_off" });
        // A linha mostra na hora: a integração lida também diz se é usada.
        if let Some(Machine { status: Probe::Ready(status), .. }) = self.page_machine_key().and_then(|key| self.assistant.machines.iter_mut().find(|m| m.key == key)) {
            for app in &mut status.integrations { app.used = !excluded.contains(&app.id); }
        }
        self.patch_page(Field::Apps, json!({ "excluded_integrations": excluded }), After::Toast(toast), cx);
    }

    fn page_machine_key(&self) -> Option<String> { self.page_machine().map(|m| m.key.clone()) }

    /// "Conectar": as integrações da máquina do Assistente; outra máquina vira a ativa antes, como no seletor.
    pub(super) fn open_assistant_integrations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_assistant_settings(super::super::settings::Page::Integrations, window, cx);
    }

    /// Uma página das Configurações, na máquina do Assistente.
    pub(super) fn open_assistant_settings(&mut self, page: super::super::settings::Page, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.page_machine_key() && !self.is_active_key(&key)
            && let Some(entry) = self.servers.iter().find(|s| super::servers::norm(&s.address) == key).cloned() {
            self.activate_server(entry, window, cx);
        }
        self.open_settings(page, window, cx);
    }

    fn start_hold(&mut self, note: String, focus: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        // A tecla segurada se repete: a espera que já corre segue.
        if self.assistant.page.hold.holding(&note) { return; }
        let Some(machine) = self.page_machine_key() else { return };
        self.assistant.page.hold.start(note, machine, focus, window, cx, |this, note, cx| this.finish_hold(note, cx), |this, cx| this.stop_hold(cx));
    }

    fn stop_hold(&mut self, cx: &mut Context<Self>) {
        if self.assistant.page.hold.stop() { cx.notify(); }
    }

    fn finish_hold(&mut self, note: &str, cx: &mut Context<Self>) {
        let Some(machine) = self.assistant.page.hold.finish(note) else { return };
        cx.notify();
        // Fora da página, ou com outra máquina nela, a nota segurada já não está à vista: não apaga.
        if !self.assistant_page_open() || self.page_machine_key().as_deref() != Some(machine.as_str()) { return; }
        self.delete_assistant_note(machine, note.to_owned(), cx);
    }

    /// Apaga na máquina `key`, de onde vêm as notas mostradas (apagar não pede o Assistente ligado). A linha só recolhe com
    /// o DELETE a caminho; sem a máquina, fica e o aviso diz.
    fn delete_assistant_note(&mut self, key: String, note: String, cx: &mut Context<Self>) {
        self.assistant.page.touch(Field::Notes);
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else {
            return self.assistant.page.fail(Field::Notes, tr("assistant_page_note_nowhere"));
        };
        let busy = format!("note:{note}");
        if !self.assistant.busy.insert(busy.clone()) { return; }
        self.assistant.page.gone.insert(note.clone(), Instant::now());
        let id = note.clone();
        run_no_window(&self.runtime, async move { api.server_send(reqwest::Method::DELETE, &["assistant", "notes", &id], None, TIMEOUT).await }, cx,
            move |this: &mut Self, result, cx| {
                this.assistant.busy.remove(&busy);
                this.assistant.page.gone.remove(&note);
                match result {
                    Ok(_) => {
                        if let Some(Machine { status: Probe::Ready(status), .. }) = this.assistant.machines.iter_mut().find(|m| m.key == key) {
                            status.settings.notes.retain(|n| n.id != note);
                        }
                        this.page_toast(tr("assistant_page_note_deleted"), cx);
                    }
                    Err(error) => this.assistant.page.fail(Field::Notes,
                        tr("assistant_page_note_failed").replace("{erro}", &Self::assistant_failure(&error))),
                }
            });
    }
}

impl Hangar {
    pub(in crate::app) fn render_assistant_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        // Descobre de novo quando a conexão ou as máquinas mudam; a abertura da página também pede.
        self.assistant_beta(cx);
        self.sync_page_fields(window, cx);
        if let Some(key) = self.page_machine().filter(|m| m.status.ready().is_some()).map(|m| m.key.clone())
            && self.assistant.page.overview_for.as_ref() != Some(&key) {
            self.load_assistant_overview(key, cx);
        }
        if let Some(key) = self.page_machine().filter(|m| m.status.ready().is_some() && m.supports_watched_channels()).map(|m| m.key.clone())
            && self.assistant.page.channels_for.as_ref() != Some(&key) {
            self.load_assistant_channels(key, cx);
        }
        if let Some(key) = self.assistant_owner().map(|m| m.key.clone()) && self.assistant.page.zap_line_for.as_ref() != Some(&key) {
            self.load_assistant_zap_line(key, cx);
        }
        // No lugar dele, o próprio: a página inteira é do Assistente do Hangar, que fica desligado.
        if self.own_assistant_alone() {
            let errors: Vec<String> = self.assistant.page.errors.iter().map(|(_, error)| error.clone()).collect();
            return SettingsPage::bare(div().py(px(28.)).flex().flex_col().gap(px(16.))
                .children(errors.into_iter().map(|error| settings_alert_banner(theme::Alert::Danger, error)))
                .child(self.render_own_assistant_card(window, cx)).into_any_element());
        }
        let running = self.assistant_running();
        // Só a rodada que a dona mostrou rodando termina; o pedido do "Rodar agora" voltar não diz nada da rodada.
        let round = self.assistant_round_running();
        if self.assistant.page.was_running && !round {
            if let Some(key) = self.assistant.page.overview_for.clone() { self.load_assistant_overview(key, cx); }
            self.page_toast(tr("assistant_page_run_done"), cx);
        }
        self.assistant.page.was_running = round;
        let retry = cx.listener(|this, _, _, cx| this.discover_assistant(cx));
        let body = match self.page_machine().and_then(|m| Some((m, m.status.ready()?))) {
            Some((machine, status)) => {
                let (machine, status) = (machine.key.clone(), status.clone());
                self.render_assistant_page_body(&machine, &status, running, window, cx)
            }
            None => {
                let a = &self.assistant;
                let failed: Vec<String> = a.machines.iter().filter_map(|m| match &m.status { Probe::Failed(reason) => Some(format!("{} ({reason})", m.label)), _ => None }).collect();
                let text = if a.machines.is_empty() { Some(tr("assistant_err_no_machine")) }
                    else if !a.pending.is_empty() { None }
                    else if failed.is_empty() { Some(tr("assistant_page_absent")) }
                    else { Some(tr("assistant_err_unreachable").replace("{maquinas}", &failed.join(", "))) };
                match text {
                    None => div().py(px(28.)).flex().flex_col().items_start().gap(px(12.))
                        .child(scope_chip_fleet())
                        .child(div().text_size(px(13.)).text_color(theme::muted()).child(tr("loading"))).into_any_element(),
                    Some(text) => div().pt(px(28.)).flex().flex_col().items_start().gap(px(10.))
                        .child(scope_chip_fleet())
                        .child(div().w_full().child(settings_alert_banner(theme::Alert::Warning, text)))
                        .child(div().flex().child(press("assistant-page-retry", Look::Plain).child(tr("retry")).on_click(retry))).into_any_element(),
                }
            }
        };
        SettingsPage::bare(div().flex().flex_col().child(div().pt(px(28.)).child(self.render_own_assistant_card(window, cx))).child(body).into_any_element())
    }

    /// O resultado de ligar ou desligar pedido pela troca para o assistente próprio.
    pub(in crate::app) fn assistant_switch_failed(&mut self, error: Option<String>) {
        self.assistant.page.touch(Field::Master);
        if let Some(error) = error { self.assistant.page.fail(Field::Master, error); }
    }

    fn render_assistant_page_body(&mut self, key: &str, status: &Status, running: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = full_column_width(f32::from(window.viewport_size().width));
        let wide = width >= TWO_COLUMNS;
        let three = width >= THREE_COLUMNS;
        let on = self.assistant.owner.is_some();
        let reveal = |n: u64, window: &mut Window, cx: &App| motion::enter(SharedString::from(format!("assistant-page-reveal-{n}")),
            motion::PAGE_REVEAL.after(n * motion::ASSISTANT_PAGE_STEP), window, cx);
        let (r0, r1, r2) = (reveal(0, window, cx), reveal(1, window, cx), reveal(2, window, cx));
        let rise = |el: Div, t: f32| el.relative().opacity(t).top(px(8. * (1. - t)));
        let head = self.render_page_head(key, status, on, running, window, cx);
        let stats = self.render_page_stats(wide, window, cx);
        let column = || div().flex().flex_col().gap(px(24.)).min_w_0();
        let grow = |mut el: Div, by: f32| { el.style().flex_grow = Some(by); el.style().flex_basis = Some(relative(0.).into()); el };
        let watches_channels = self.page_machine().is_some_and(Machine::supports_watched_channels);
        // Fora do esmaecido: o tutorial de configurar serve justamente com o Assistente desligado.
        let video = self.render_page_video(window, cx);
        let first = column()
            .child(self.render_page_instructions(status, window, cx))
            .child(self.render_page_watch(status, window, cx))
            .children(watches_channels.then(|| self.render_page_channels(status, window, cx)));
        let second = column()
            .child(self.render_page_machines(key, window, cx))
            .child(self.render_page_apps(status, cx))
            .children(self.render_page_whatsapp_line(cx))
            .child(card(ICON_SHIELD, tr("assistant_page_can_title"), Some(tr("assistant_page_can_sub")), None, div().flex().flex_col().gap(px(8.))
                .child(permission("✓", tr("assistant_page_can_direct"), tr("assistant_page_can_direct_sub")))
                .child(permission("◇", tr("assistant_page_can_suggest"), tr("assistant_page_can_suggest_sub")))));
        // Com espaço, a coluna da esquerda vira duas; senão, uma só como antes.
        let left = if three { div().flex().items_start().gap(px(24.)).child(grow(first, 1.)).child(grow(second, 1.)) }
            else { column().child(first).child(second) };
        let engines_card = self.page_machine().and_then(Machine::supports_engines);
        // A máquina dona anterior ao cartão não o mostra: a novidade dele sai em vez de ficar pendente.
        if engines_card == Some(false) { self.settings_ui.engines_news = None; }
        if engines_card == Some(true) && let Some(note) = self.settings_ui.engines_news.take() {
            let owner = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = owner.update(cx, |app, cx| {
                    if popup::anchor_peek(&note.anchor).is_some() {
                        app.tour.show_news(note);
                        cx.notify();
                    }
                });
            });
        }
        let right = div().flex().flex_col().gap(px(24.)).min_w_0()
            .child(self.render_page_when(status, cx))
            .child(if engines_card == Some(true) {
                self.render_page_engines(key, status, window, cx)
            } else {
                self.render_page_model(status, cx)
            })
            .child(self.render_page_activity(status, window, cx));
        let columns = if wide {
            div().flex().items_start().gap(px(24.))
                .child(grow(left, if three { 2. } else { 1.6 }))
                .child(grow(right, 1.))
        } else { div().flex().flex_col().gap(px(24.)).child(left).child(right) };
        let dim = |el: Div| if on { el } else { el.opacity(0.45) };
        let silence = self.assistant.machines.iter().find(|m| m.key == key).and_then(Machine::silence);
        div().relative().w_full().flex().flex_col()
            .child(rise(div(), r0).child(head))
            .children(silence.map(|text| div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Warning, text))))
            .children(self.assistant.page.errors.iter().map(|(_, error)| div().mt(px(16.)).child(settings_alert_banner(theme::Alert::Danger, error.clone()))))
            .child(rise(div().mt(px(24.)), r1).child(video))
            .child(rise(div().mt(px(24.)), r1).child(dim(div()).child(stats)))
            .child(rise(div().mt(px(24.)), r2).child(dim(div()).child(columns)))
            .children(self.render_page_toast(window, cx))
            .into_any_element()
    }

    /// "WhatsApp do agente: conectado ›", só com o Assistente ligado; a configuração do número fica na tela do WhatsApp.
    fn render_page_whatsapp_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let owner = self.assistant_owner()?.key.clone();
        if self.assistant.page.zap_line_for.as_deref() != Some(owner.as_str()) { return None; }
        let state = self.assistant.page.zap_line.ok()?.clone();
        Some(press("assistant-page-whatsapp", Look::Plain).w_full().justify_between().px(px(16.)).py(px(12.)).rounded(px(12.))
            .child(div().flex().items_center().gap(px(10.)).child(logo_mark(Logo::Glyph("✆"), 15.))
                .child(div().text_size(px(13.5)).child(tr("assistant_page_whatsapp_line").replace("{estado}", &state))))
            .child(chrome::small_icon(IconName::ChevronRight, 14., theme::muted()))
            .on_click(cx.listener(|this, _, window, cx| this.open_agent_whatsapp(window, cx)))
            .into_any_element())
    }

    /// "Como funciona": o tutorial de como configurar o Assistente, cartão até a primeira abertura e botão depois.
    fn render_page_video(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let clip = &crate::app::tutorials::ASSISTANT_CLIP;
        // A capa larga na página inteira passava de 500 px de altura e empurrava o resto para baixo.
        let video = if appearance::get().assistant_video_seen { div().flex().child(self.video_pill(clip, window, cx)) }
            else { div().max_w(px(480.)).child(self.video_card(clip, true, window, cx)) };
        card(crate::news::ICON_PLAY, tr("assistant_page_video_title"), Some(tr("assistant_page_video_sub")), None, video)
    }

    fn render_page_head(&mut self, key: &str, status: &Status, on: bool, running: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let machine = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.label.clone()).unwrap_or_default();
        let mode = if running { MarkMode::Running } else if on { MarkMode::Idle } else { MarkMode::Still };
        let mark = head_mark("assistant-page-ring", on, AssistantMark::new("assistant-page-mark", 34., mode).colors(theme::text(), theme::accent_text()), cx);
        let state = if on { tr("assistant_page_on") } else { tr("assistant_page_off") };
        let live = live_status(on, state);
        let next = if running {
            let text = self.assistant.reading.as_deref()
                .map_or_else(|| tr("assistant_reading_any"), |what| tr("assistant_page_reading").replace("{lista}", what));
            ShimmerText::new(text).id("assistant-page-reading").duration(Duration::from_millis(1400)).highlight_color(theme::text()).into_any_element()
        } else if on {
            div().child(next_round(status.next_run_at.as_deref(), Local::now()).unwrap_or_else(|| tr("assistant_no_round"))).into_any_element()
        } else { div().child(tr("assistant_page_off_kept")).into_any_element() };
        let meta = head_meta(vec![live.into_any_element(), div().child(tr("assistant_page_runs_on").replace("{maquina}", &machine)).into_any_element(), next]);
        let busy_master = self.assistant_switching();
        let run_button = press("assistant-page-run", Look::Ghost).disabled(running || !on)
            .when(!on, |el| el.opacity(0.5))
            .when(running, |el| el.child(chrome::Spinner::new("assistant-page-run-spin", IconName::LoaderCircle, px(12.), theme::text())))
            .child(tr(if running { "assistant_page_running" } else { "assistant_run_now" }))
            .on_click(cx.listener(|this, _, _, cx| { this.assistant.page.touch(Field::Run); this.run_assistant(cx); }));
        let beta = self.assistant.beta;
        let open = press("assistant-page-open", Look::Plain).disabled(!beta).when(!beta, |el| el.opacity(0.5)).child(tr("assistant_page_open_chat"))
            .on_click(cx.listener(|this, _, window, cx| this.open_assistant_conversation(window, cx)));
        let weak = cx.entity().downgrade();
        let master = toggle("assistant-page-master".into(), on, busy_master, tr("assistant_page_master_label"), window, cx, move |next, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.assistant.page.touch(Field::Master);
                this.set_assistant_everywhere(next, window, cx, move |this, result, _, cx| {
                    // O desligar volta com erro também quando só outra máquina não respondeu: a escolha da pessoa já vale.
                    if !next || result.is_ok() { this.own_resume_settled(next); }
                    match result {
                        Ok(()) => this.page_toast(tr(if next { "assistant_page_on_everywhere" } else { "assistant_page_off_everywhere" }), cx),
                        Err(error) => this.assistant.page.fail(Field::Master, error),
                    }
                })
            });
        });
        page_head_with_badge(mark, tr("assistant_title"), Some(scope_chip_fleet().into_any_element()),
            vec![meta.into_any_element()], vec![run_button.into_any_element(), open.into_any_element(), master])
    }

    fn render_page_stats(&self, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.assistant.page;
        let overview = page.overview.ok();
        let days = overview.map(|o| o.days.as_slice()).unwrap_or_default();
        let sum = |f: fn(&hangar_api::assistant::Day) -> f64| days.iter().map(f).sum::<f64>();
        let series = |f: fn(&hangar_api::assistant::Day) -> f64| days.iter().map(f).collect::<Vec<f64>>();
        let generation = page.overview_gen;
        let count = count_progress(SharedString::from(format!("assistant-page-count-{generation}")), window, cx);
        let number = |value: f64, cents: bool| if overview.is_none() { "—".to_owned() } else if cents {
            format!("US$ {}", money(value * f64::from(count)))
        } else { ((value * f64::from(count)).round() as u64).to_string() };
        let stats = [
            (tr("assistant_page_stat_rounds"), number(sum(|d| f64::from(d.rounds)), false), series(|d| f64::from(d.rounds)),
                tr("assistant_page_stat_rounds_sub").replace("{n}", &(sum(|d| f64::from(d.with_news)) as u64).to_string())),
            (tr("assistant_page_stat_cards"), number(sum(|d| f64::from(d.cards)), false), series(|d| f64::from(d.cards)),
                tr("assistant_page_stat_cards_sub").replace("{n}", &(sum(|d| f64::from(d.cards_accepted)) as u64).to_string())),
            (tr("assistant_page_stat_sessions"), number(sum(|d| f64::from(d.sessions_opened)), false), series(|d| f64::from(d.sessions_opened)),
                tr("assistant_page_stat_sessions_sub")),
            (tr("assistant_page_stat_cost"), number(sum(|d| d.cost_usd), true), series(|d| d.cost_usd),
                tr("assistant_page_stat_cost_estimate")),
        ];
        let tiles: Vec<Div> = stats.into_iter().enumerate().map(|(n, (label, value, series, sub))| {
            let bars = spark(&format!("assistant-page-spark-{generation}-{n}"), &series, window, cx);
            stat_tile(label, value, sub, bars, false)
        }).collect();
        let error = page.overview.value.as_ref().and_then(|v| v.as_ref().err()).cloned();
        div().flex().flex_col().gap(px(10.))
            .child(div().grid().grid_cols(if wide { 4 } else { 2 }).gap(px(14.)).children(tiles))
            .children(error.map(|error| settings_alert_banner(theme::Alert::Warning, tr("assistant_page_overview_failed").replace("{erro}", &error))))
    }

    fn render_page_instructions(&mut self, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.assistant.page;
        let Some(input) = page.instructions.clone() else { return div() };
        let text = input.read(cx).value().to_string();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let accent = theme::accent();
        let chips = SUGGESTIONS.into_iter().filter(|(_, phrase)| !text.contains(tr(phrase).trim_end_matches('.'))).map(|(label, phrase)| {
            press(SharedString::from(format!("assistant-page-suggest-{label}")), Look::Ghost).px(px(10.)).py(px(4.)).rounded_full()
                .border_1().border_dashed().border_color(theme::border_strong()).text_size(px(12.)).font_weight(FontWeight::NORMAL)
                .hover(|s| s.text_color(theme::text()).border_color(theme::border_strong()))
                .child(tr(label))
                .on_click(cx.listener(move |this, _, window, cx| this.add_suggestion(tr(phrase), window, cx)))
        });
        let composer = div().rounded(px(12.)).bg(theme::inset()).border_1().border_color(if focused { accent } else { theme::border_strong() })
            .when(focused, |el| el.shadow(vec![BoxShadow { color: accent.opacity(0.18), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(4.), inset: false }]))
            .child(div().relative().min_h(px(120.)).px(px(13.)).py(px(12.)).text_size(px(14.)).line_height(relative(1.55))
                .when(text.is_empty(), |el| el.child(div().absolute().top(px(12.)).left(px(13.)).right(px(13.)).text_color(theme::faint())
                    .whitespace_normal().child(tr("assistant_page_instructions_placeholder"))))
                .child(Textarea::new(&input).appearance(false).aria_label(tr("assistant_page_instructions_title"))))
            .child(div().flex().flex_wrap().items_center().gap(px(6.)).px(px(10.)).py(px(8.)).border_t_1().border_color(theme::border())
                .children(chips)
                .child(div().ml_auto().text_size(px(12.)).text_color(theme::faint())
                    .child(format!("{} / {MAX_INSTRUCTIONS}", text.chars().count()))));
        let saved = save_indicator("assistant-page-save", page.save,
            [tr("assistant_page_autosaved"), tr("assistant_page_saving"), tr("assistant_page_saved"), tr("assistant_page_not_saved")], window, cx);
        let details = |id: &'static str, open: bool, label: String, toggle: fn(&mut PageUi)| {
            div().mt(px(14.)).pt(px(12.)).border_t_1().border_color(theme::border())
                .child(press(id, Look::Ghost).px_0().py_0().border_0().justify_start().font_weight(FontWeight::NORMAL)
                    .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 13., theme::muted()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| { toggle(&mut this.assistant.page); cx.notify(); })))
        };
        let base = details("assistant-page-base", page.base_open, tr("assistant_page_base_title"), |p| p.base_open = !p.base_open)
            .when(page.base_open, |el| el.child(div().mt(px(10.)).flex().flex_col().gap(px(6.)).text_size(px(12.5)).text_color(theme::muted())
                .children(BASE_RULES.into_iter().map(|key| div().pl(px(12.)).border_l_2().border_color(theme::border_strong()).whitespace_normal().child(tr(key))))));
        let notes_open = !page.notes_closed;
        let notes = details("assistant-page-notes", notes_open, tr("assistant_page_notes_title"), |p| p.notes_closed = !p.notes_closed)
            .when(notes_open, |el| el.child(self.render_page_notes(status, window, cx)));
        card(ICON_PEN, tr("assistant_page_instructions_title"), Some(tr("assistant_page_instructions_sub")), None,
            div().flex().flex_col().child(composer).child(saved).child(base).child(notes))
    }

    fn render_page_notes(&self, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.assistant.page;
        if status.settings.notes.is_empty() { return hint(tr("assistant_page_notes_empty")); }
        div().flex().flex_col().children(status.settings.notes.iter().map(|note| {
            let id = note.id.clone();
            let gone = page.gone.get(&note.id).map(|at| motion::ASSISTANT_COLLAPSE.ease(motion::ASSISTANT_COLLAPSE.raw(*at)));
            if gone.is_some_and(|t| t < 1.) { motion::request_frame(window, cx); }
            let level = page.hold.level(&note.id, window, cx);
            let holding = page.hold.holding(&note.id);
            let button = hold_button(SharedString::from(format!("assistant-page-note-{id}")), tr("assistant_page_hold"),
                tr("assistant_page_hold_label").replace("{nota}", &note.text), level, holding, window, cx,
                move |this: &mut Hangar, focus, window, cx| this.start_hold(id.clone(), focus, window, cx), |this: &mut Hangar, cx| this.stop_hold(cx));
            // O teto de altura só na saída: parada, a nota mostra o texto inteiro, mesmo na coluna estreita.
            div().when_some(gone, |el, t| el.overflow_hidden().max_h(px(64. * (1. - t))).opacity(1. - t))
                .child(div().flex().items_center().gap(px(10.))
                    .child(div().flex_1().min_w_0().py(px(10.)).text_size(px(13.)).text_color(theme::text()).whitespace_normal().child(note.text.clone()))
                    .child(button))
        }))
    }

    fn render_page_machines(&mut self, owner_key: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let a = &self.assistant;
        let on = a.owner.is_some();
        let selected = a.page.moving.clone().unwrap_or_else(|| owner_key.to_owned());
        let owner_label = a.machines.iter().find(|m| m.key == owner_key).map(|m| m.label.clone()).unwrap_or_default();
        let cards = a.machines.iter().map(|m| {
            let ready = m.status.ready();
            let checked = m.key == selected;
            let here = m.api.is_loopback();
            let host = match &m.status {
                Probe::Ready(status) if !status.machine.is_empty() => status.machine.clone(),
                Probe::Ready(_) => m.label.clone(),
                Probe::Loading => tr("assistant_page_machine_checking"),
                Probe::Absent => tr("assistant_page_machine_absent"),
                Probe::Failed(_) => tr("assistant_page_machine_offline"),
            };
            let offline = matches!(m.status, Probe::Failed(_) | Probe::Absent) || m.failure.is_some();
            let apps: Vec<String> = ready.map(|s| s.integrations.iter().filter(|i| i.status == IntegrationState::Connected).take(2).map(|i| i.name.clone()).collect()).unwrap_or_default();
            let runs_here = on && m.key == owner_key;
            let tag_in = since_change(SharedString::from(format!("assistant-page-tag-{}", m.key)), runs_here as u64, motion::ASSISTANT_CHIP, window, cx);
            let color = if checked { theme::accent_text() } else { theme::muted() };
            let radio = radio_dot(checked).ml_auto();
            let key = m.key.clone();
            press(SharedString::from(format!("assistant-page-machine-{}", m.key)), Look::Plain)
                .role(Role::RadioButton).selected(checked).disabled(ready.is_none())
                .flex_col().items_start().justify_start().gap(px(6.)).p(px(12.)).rounded(px(10.)).font_weight(FontWeight::NORMAL).whitespace_normal()
                .border_color(if checked { theme::accent() } else { theme::border() })
                .bg(if checked { theme::accent().opacity(0.09) } else { s2() })
                .hover(move |s| if checked { s } else { s.border_color(theme::border_strong()) })
                .when(ready.is_none(), |el| el.opacity(0.45).cursor_default())
                .child(div().w_full().flex().items_center().gap(px(8.))
                    .child(svg_icon(if laptop(&m.label, &host) { ICON_LAPTOP } else { ICON_MONITOR }, 16., color))
                    .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(m.label.clone()))
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(if offline || ready.is_none() { theme::faint() } else { theme::success() }))
                    .child(radio))
                .child(div().text_size(px(11.5)).font_family(theme::MONO).text_color(theme::faint()).truncate().child(host))
                .child(div().flex().flex_wrap().gap(px(5.))
                    .when(runs_here, |el| el.child(tag(tr("assistant_page_runs_here"), true).opacity(tag_in)))
                    .when(here, |el| el.child(tag(tr("assistant_page_this_device"), false)))
                    .when(offline, |el| el.child(tag(tr("assistant_page_offline"), false)))
                    .children(apps.into_iter().map(|app| tag(app, false))))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_assistant_machine(key.clone(), cx)))
        }).collect::<Vec<_>>();
        let moving = a.page.moving.clone().and_then(|key| a.machines.iter().find(|m| m.key == key).map(|m| m.label.clone()));
        let open = since_change("assistant-page-move", moving.is_some() as u64, motion::ASSISTANT_COLLAPSE, window, cx);
        let shown = if moving.is_some() { open } else { 1. - open };
        let (busy, switching) = (a.busy.contains("move"), self.assistant_switching());
        let callout = (shown > 0.).then(|| {
            let text = moving.clone().map(|to| tr("assistant_page_move_ask").replace("{de}", &owner_label).replace("{para}", &to)).unwrap_or_default();
            let target = a.page.moving.clone();
            let clip = |el: Div| match move_callout_cap(shown) { Some(cap) => el.overflow_hidden().max_h(px(cap)), None => el };
            clip(div()).opacity(shown).mt(px(10. * shown))
                .child(div().flex().flex_wrap().items_center().gap(px(12.)).px(px(13.)).py(px(11.)).rounded(px(10.))
                    .border_1().border_color(theme::accent().opacity(0.35)).bg(theme::accent().opacity(0.07))
                    .text_size(px(13.)).text_color(theme::body_text())
                    .child(div().flex_1().min_w(px(200.)).whitespace_normal().child(text))
                    .child(div().ml_auto().flex().gap(px(8.))
                        .child(press("assistant-page-move-cancel", Look::Ghost).child(tr("cancel"))
                            .on_click(cx.listener(|this, _, _, cx| { this.assistant.page.moving = None; cx.notify(); })))
                        .child(press("assistant-page-move-ok", Look::Primary).disabled(switching)
                            .when(busy, |el| el.child(chrome::Spinner::new("assistant-page-move-spin", IconName::LoaderCircle, px(12.), theme::on_accent())))
                            .child(tr("assistant_page_move"))
                            .on_click(cx.listener(move |this, _, window, cx| if let Some(to) = target.clone() { this.move_assistant(to, window, cx) })))))
        });
        card(ICON_MONITOR, tr("assistant_page_where_title"), Some(tr("assistant_page_where_sub")), None,
            div().flex().flex_col()
                .child(div().id("assistant-page-machines").role(Role::RadioGroup).aria_label(tr("assistant_page_where_title")).grid().grid_cols(3).gap(px(8.)).children(cards))
                .children(callout))
    }

    fn render_page_apps(&self, status: &Status, cx: &mut Context<Self>) -> Div {
        let machine = self.page_machine().map(|m| m.label.clone()).unwrap_or_default();
        // Só a conectada conta e tem o "Ele usa"; a que pede login, desativada ou com erro mostra o estado e o Conectar.
        let connected = |app: &Integration| app.status == IntegrationState::Connected;
        let listed = |app: &Integration| app.status != IntegrationState::NotConnected;
        let mut apps: Vec<&Integration> = status.integrations.iter().collect();
        apps.sort_by_key(|app| !listed(app));
        let count = apps.iter().filter(|a| connected(a)).count();
        let using = apps.iter().filter(|a| connected(a) && a.used).count();
        let pill = div().flex_shrink_0().px(px(12.)).py(px(5.)).rounded_full().bg(s2()).border_1().border_color(theme::border())
            .text_size(px(12.5)).text_color(theme::body_text()).whitespace_nowrap()
            .child(tr(if count == 1 { "assistant_page_apps_count_one" } else { "assistant_page_apps_count" }).replace("{n}", &count.to_string()).replace("{m}", &using.to_string()));
        let row = |logo: AnyElement, name: String, desc: String, right: AnyElement| div().flex().items_center().gap(px(14.)).py(px(14.))
            .child(div().size(px(40.)).flex_shrink_0().rounded(px(12.)).bg(s3()).flex().items_center().justify_center().child(logo))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(name))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(desc)))
            .child(right);
        let weak = cx.entity().downgrade();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut hangar_done = false;
        for app in &apps {
            if !listed(app) && !hangar_done {
                rows.push(row(svg().path(crate::HANGAR_MARK).size(px(20.)).text_color(theme::text()).into_any_element(), "Hangar".into(),
                    tr("assistant_page_app_hangar"),
                    div().flex().items_center().gap(px(5.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::success()).whitespace_nowrap()
                        .child(tr("assistant_page_always")).into_any_element()).into_any_element());
                hangar_done = true;
            }
            let reads = app.logo.map(app_reads);
            let state = match app.status {
                IntegrationState::Connected if app.used => None,
                IntegrationState::Connected => Some(tr("assistant_page_app_removed")),
                IntegrationState::AuthRequired => Some(tr("assistant_page_app_login")),
                IntegrationState::Disabled => Some(tr("assistant_page_app_disabled")),
                IntegrationState::Error => Some(tr("assistant_page_app_error")),
                IntegrationState::NotConnected => None,
            };
            let desc = match (reads, state) {
                (Some(reads), Some(state)) => format!("{reads} · {state}"),
                (Some(reads), None) => reads,
                (None, Some(state)) => capitalize(&state),
                (None, None) => tr("assistant_page_app_connected"),
            };
            let id = app.id.clone();
            let right = match app.status {
                IntegrationState::Connected => {
                    let weak = weak.clone();
                    let (used, label) = (app.used, tr("assistant_page_app_uses_label").replace("{app}", &app.name));
                    div().flex().items_center().gap(px(10.))
                        .child(div().text_size(px(12.)).text_color(theme::faint()).whitespace_nowrap().child(tr(if used { "assistant_page_uses" } else { "assistant_page_not_uses" })))
                        .child(AppToggle { id: SharedString::from(format!("assistant-page-app-{}", app.id)), on: used, label,
                            change: Rc::new(move |next, _, cx| { let _ = weak.update(cx, |this, cx| this.toggle_app(id.clone(), next, cx)); }) })
                        .into_any_element()
                }
                _ => {
                    let action = tr(if app.status == IntegrationState::AuthRequired { "assistant_app_login" } else { "assistant_app_connect" });
                    press(SharedString::from(format!("assistant-page-connect-{}", app.id)), Look::Plain)
                        .rounded_full().px(px(14.)).py(px(6.)).accessibility_label(format!("{action} {}", app.name)).child(action)
                        .on_click(cx.listener(|this, _, window, cx| this.open_assistant_integrations(window, cx))).into_any_element()
                }
            };
            rows.push(row(logo_mark(app_logo(app), 22.), app.name.clone(), desc, right).into_any_element());
        }
        if !hangar_done {
            rows.push(row(svg().path(crate::HANGAR_MARK).size(px(20.)).text_color(theme::text()).into_any_element(), "Hangar".into(),
                tr("assistant_page_app_hangar"),
                div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::success()).whitespace_nowrap().child(tr("assistant_page_always")).into_any_element()).into_any_element());
        }
        let add = press("assistant-page-add-app", Look::Ghost).w_full().justify_start().gap(px(12.)).mt(px(8.)).px(px(14.)).py(px(12.)).rounded(px(14.))
            .border_1().border_dashed().border_color(theme::border_strong()).text_size(px(13.5)).font_weight(FontWeight::NORMAL).whitespace_normal()
            .hover(|s| s.text_color(theme::text()).border_color(theme::muted()))
            .child(div().size(px(40.)).flex_shrink_0().rounded(px(12.)).bg(s2()).flex().items_center().justify_center().text_size(px(18.)).child("+"))
            .child(div().flex().flex_col().items_start().gap(px(2.))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("assistant_page_add_app")))
                .child(div().child(tr("assistant_page_add_app_sub"))))
            .on_click(cx.listener(|this, _, window, cx| this.open_assistant_integrations(window, cx)));
        card(ICON_BOOK, tr("assistant_page_apps_title"), Some(tr("assistant_page_apps_sub").replace("{maquina}", &machine)), Some(pill.into_any_element()),
            div().flex().flex_col().child(div().mb(px(12.)).child(Marquee))
                .child(div().flex().flex_col().children(rows.into_iter().enumerate().map(|(n, row)| div().when(n > 0, |el| el.border_t_1().border_color(theme::border())).child(row))))
                .child(add))
    }

    /// "O que ele acompanha": os tipos de pendência, depois de quanto tempo sem resposta e o que ele não lê.
    fn render_page_watch(&self, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let settings = &status.settings;
        let weak = cx.entity().downgrade();
        let line = |title: String, sub: String, right: AnyElement| div().flex().items_center().gap(px(12.)).py(px(12.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(title))
                .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(sub)))
            .child(right);
        // Servidor anterior não guarda a escolha: sem ele, o interruptor voltaria sozinho.
        let owed = self.page_machine().is_some_and(|m| m.supports_owed()).then_some(("watch_owed", settings.watch_owed));
        let switches = [("watch_waiting", settings.watch_waiting), ("watch_promised", settings.watch_promised)].into_iter().chain(owed)
            .chain([("watch_hangar", settings.watch_hangar)]).map(|(field, on)| {
                let title = tr_shared(&format!("assistant_{field}"), &[]);
                let weak = weak.clone();
                let switch = toggle(SharedString::from(format!("assistant-page-{field}")), on, false, title.clone(), window, cx,
                    move |next, _, cx| { let _ = weak.update(cx, |this, cx| this.set_watch(field, next, cx)); });
                line(title, tr_shared(&format!("assistant_{field}_hint"), &[]), switch)
            }).collect::<Vec<_>>();
        let current = settings.pending_after_hours;
        let after_weak = weak.clone();
        let after = Button::new("assistant-page-watch-after").outline().small().rounded(px(99.))
            .accessibility_label(tr("assistant_watch_after"))
            .child(div().flex().items_center().gap(px(6.)).child(hours_label(current)).child(chrome::small_icon(IconName::ChevronDown, 13., theme::muted())))
            .dropdown_menu(move |menu, _, _| PENDING_AFTER_HOURS.into_iter().fold(menu, |menu, hours| {
                let weak = after_weak.clone();
                menu.item(PopupMenuItem::new(hours_label(hours)).checked(hours == current)
                    .on_click(move |_, _, cx| { let _ = weak.update(cx, |this, cx| this.set_pending_after(hours, cx)); }))
            }));
        let chips = settings.ignored.iter().map(|item| {
            let remove = item.clone();
            removable_chip(SharedString::from(format!("assistant-page-ignore-x-{item}")), item.clone(), tr("assistant_watch_ignore_remove").replace("{name}", item),
                cx.listener(move |this, _, _, cx| this.remove_ignored(remove.clone(), cx)))
        }).collect::<Vec<_>>();
        let full = settings.ignored.len() >= IGNORED_MAX;
        let add = if full {
            Some(div().text_size(px(12.)).text_color(theme::faint()).child(tr("assistant_watch_ignore_full").replace("{n}", &IGNORED_MAX.to_string())).into_any_element())
        } else {
            self.assistant.page.ignore_input.clone().map(|input| div().flex().items_center().gap(px(6.))
                .child(div().w(px(220.)).child(Input::new(&input).small().aria_label(tr("assistant_watch_ignore"))))
                .child(press("assistant-page-ignore-add", Look::Plain).px(px(12.)).py(px(4.)).child(tr("assistant_watch_ignore_add"))
                    .on_click(cx.listener(|this, _, window, cx| this.add_ignored(window, cx))))
                .into_any_element())
        };
        let ignore = div().py(px(12.)).flex().flex_col().gap(px(8.))
            .child(div().flex().flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(tr("assistant_watch_ignore")))
                .child(div().text_size(px(12.)).text_color(theme::muted()).whitespace_normal().child(tr("assistant_watch_ignore_hint"))))
            .when(!chips.is_empty(), |el| el.child(div().flex().flex_wrap().items_center().gap(px(6.)).children(chips)))
            .children(add);
        let rows: Vec<AnyElement> = switches.into_iter().map(IntoElement::into_any_element)
            .chain([line(tr("assistant_watch_after"), tr("assistant_watch_after_hint"), after.into_any_element()).into_any_element(), ignore.into_any_element()])
            .collect();
        card(ICON_EYE, tr("assistant_watch_title"), None, None,
            div().flex().flex_col().children(rows.into_iter().enumerate().map(|(n, row)| div().when(n > 0, |el| el.border_t_1().border_color(theme::border())).child(row))))
    }

    /// Os canais do Slack que ele lê por inteiro: os marcados primeiro, um interruptor por canal.
    fn render_page_channels(&self, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let watched = &status.settings.watched_channels;
        let page = &self.assistant.page;
        let muted = |text: String| div().py(px(10.)).text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(text);
        let weak = cx.entity().downgrade();
        let row = |picked: WatchedChannel, private: bool, note: Option<String>, window: &mut Window, cx: &mut Context<Self>| {
            let (id, name) = (picked.id.clone(), picked.name.clone());
            let on = watched.iter().any(|w| w.id == id);
            let weak = weak.clone();
            let switch = toggle(SharedString::from(format!("assistant-page-channel-{id}")), on, false,
                tr("assistant_channels_label").replace("{name}", &name), window, cx,
                move |next, _, cx| { let _ = weak.update(cx, |this, cx| this.set_channel(picked.clone(), next, cx)); });
            div().flex().items_center().gap(px(12.)).py(px(10.))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().flex().items_center().gap(px(5.)).min_w_0()
                        .when(private, |el| el.child(chrome::small_icon(IconName::Lock, 12., theme::muted())))
                        .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).truncate().child(format!("#{name}"))))
                    .children(note.map(|note| div().text_size(px(12.)).text_color(theme::faint()).child(note))))
                .child(switch)
                .into_any_element()
        };
        let body = match &page.channels.value {
            None => muted(tr("assistant_channels_loading")).into_any_element(),
            Some(Ok(Channels::Missing)) => div().flex().items_center().gap(px(12.)).py(px(6.))
                .child(div().flex_1().min_w_0().child(muted(tr("assistant_channels_missing"))))
                .child(press("assistant-page-channels-connect", Look::Plain).rounded_full().px(px(14.)).py(px(6.)).child(tr("assistant_app_connect"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_assistant_integrations(window, cx))))
                .into_any_element(),
            Some(Ok(Channels::Excluded)) => muted(tr("assistant_channels_excluded")).into_any_element(),
            Some(Err(error)) => div().flex().items_center().gap(px(12.)).py(px(6.))
                .child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(theme::danger()).whitespace_normal().child(error.clone()))
                .child(press("assistant-page-channels-retry", Look::Plain).px(px(12.)).py(px(4.)).child(tr("retry"))
                    .on_click(cx.listener(|this, _, _, cx| if let Some(key) = this.assistant.page.channels_for.clone() { this.load_assistant_channels(key, cx); })))
                .into_any_element(),
            Some(Ok(Channels::List { channels, complete, integration })) => {
                let filter = page.channel_filter.clone().filter(|_| channels.len() > CHANNEL_FILTER_FROM);
                let query = filter.as_ref().map(|input| input.read(cx).value().to_string()).unwrap_or_default();
                // Marcado que a lista não trouxe (arquivado, saiu dele, além da última página) ainda ocupa vaga: fica à vista.
                let mut rows: Vec<AnyElement> = not_listed(channels, watched).into_iter()
                    .map(|w| row(w.clone(), false, Some(tr("assistant_channels_not_listed")), window, cx)).collect();
                for channel in channels_shown(channels, &query) {
                    let members = channel.num_members.filter(|n| *n > 0).map(|n| tr("assistant_channels_members").replace("{n}", &n.to_string()));
                    let picked = WatchedChannel { id: channel.id.clone(), name: channel.name.clone(), integration: integration.clone() };
                    rows.push(row(picked, channel.is_private, members, window, cx));
                }
                let empty = rows.is_empty();
                div().flex().flex_col()
                    .when(!*complete, |el| el.child(div().pb(px(8.)).text_size(px(12.)).text_color(theme::warning_text()).whitespace_normal().child(tr("assistant_channels_partial"))))
                    .children(filter.map(|input| div().pb(px(8.)).child(Input::new(&input).small().aria_label(tr("assistant_channels_filter")))))
                    .children(rows.into_iter().enumerate().map(|(n, row)| div().when(n > 0, |el| el.border_t_1().border_color(theme::border())).child(row)))
                    .when(empty, |el| el.child(muted(tr("assistant_channels_empty"))))
                    .into_any_element()
            }
        };
        card(ICON_HASH, tr("assistant_channels_title"), Some(tr("assistant_channels_sub")), None, div().flex().flex_col().child(body))
    }

    fn render_page_when(&mut self, status: &Status, cx: &mut Context<Self>) -> Div {
        let settings = &status.settings;
        let page = &self.assistant.page;
        let next = next_round(status.next_run_at.as_deref(), Local::now());
        let subtitle = match (settings.times.first(), next) {
            (None, _) => tr("assistant_page_when_none"),
            (Some(first), Some(next)) => tr("assistant_page_when_sub").replace("{hora}", first).replace("{proxima}", &next),
            (Some(first), None) => tr("assistant_page_when_first").replace("{hora}", first),
        };
        let chips = settings.times.iter().enumerate().map(|(n, time)| {
            let entering = page.fresh_times.get(time).map_or(1., |at| motion::ASSISTANT_CHIP.ease(motion::ASSISTANT_CHIP.raw(*at)));
            let leaving = page.leaving_times.get(time).map_or(0., |at| motion::ASSISTANT_CHIP.ease(motion::ASSISTANT_CHIP.raw(*at)));
            let remove = time.clone();
            let label = div().id(SharedString::from(format!("assistant-page-time-{time}"))).child(time.clone())
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tr(if n == 0 { "assistant_page_time_summary" } else { "assistant_page_time_check" })).build(window, cx));
            removable_chip(SharedString::from(format!("assistant-page-time-x-{time}")), label, tr("assistant_page_time_remove").replace("{hora}", time),
                cx.listener(move |this, _, _, cx| this.remove_time(remove.clone(), cx)))
                .when(n == 0, |el| el.border_color(theme::accent().opacity(0.55)))
                .opacity(entering * (1. - leaving))
        }).collect::<Vec<_>>();
        let add = if page.adding_time {
            page.new_time.clone().map(|input| div().w(px(84.)).child(Input::new(&input).small().rounded_full()).into_any_element())
        } else {
            Some(press("assistant-page-time-add", Look::Ghost).px(px(10.)).py(px(4.)).rounded_full().border_1().border_dashed().border_color(theme::border_strong())
                .text_size(px(12.5)).font_weight(FontWeight::NORMAL).child(tr("assistant_page_time_add"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.assistant.page.adding_time = true;
                    if let Some(input) = this.assistant.page.new_time.clone() { input.update(cx, |input, cx| input.focus(window, cx)); }
                    cx.notify();
                })).into_any_element())
        };
        let days = div().mt(px(10.)).flex().gap(px(4.)).children([1u32, 2, 3, 4, 5, 6, 0].into_iter().map(|day| {
            let on = settings.weekdays.contains(&day);
            press(SharedString::from(format!("assistant-page-day-{day}")), Look::Ghost).flex_1().h(px(32.)).py_0().px_0().rounded(px(7.))
                .border_color(if on { theme::border_strong() } else { theme::border() }).bg(if on { s3() } else { transparent_black() })
                .text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(if on { theme::text() } else { theme::muted() })
                .selected(on).child(super::scheduled::weekday(day as usize))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_weekday(day, cx)))
        }));
        card(ICON_CLOCK, tr("assistant_page_when_title"), Some(subtitle), None, div().flex().flex_col()
            .child(div().flex().flex_wrap().items_center().gap(px(6.)).children(chips).children(add))
            .child(days)
            .child(hint(days_hint(&settings.weekdays)))
            .child(hint(tr("assistant_page_when_reply"))))
    }

    fn render_page_model(&self, status: &Status, cx: &mut Context<Self>) -> Div {
        let model = status.settings.model.as_str();
        let model_hint = match model { "opus" => tr("assistant_page_model_opus"), "haiku" => tr("assistant_page_model_haiku"), _ => tr("assistant_page_model_sonnet") };
        card(ICON_STAR, tr("assistant_page_model_title"), None, None, div().flex().flex_col()
            .child(self.claude_model_seg(model, cx))
            .child(hint(model_hint))
            .children(self.page_effort(&status.settings, cx))
            .children(self.page_quota())
            .child(hint(tr("assistant_page_account_note"))))
    }

    /// Sonnet, Opus ou Haiku: o modelo do Claude na ordem automática (e o único da máquina antiga).
    fn claude_model_seg(&self, model: &str, cx: &mut Context<Self>) -> Div {
        let model = model.to_owned();
        div().flex().gap(px(2.)).p(px(3.)).rounded(px(9.)).bg(theme::inset()).border_1().border_color(theme::border())
            .children(MODELS.into_iter().map(|(id, name)| {
                let on = model == id;
                press(SharedString::from(format!("assistant-page-model-{id}")), Look::Ghost).flex_1().px(px(10.)).py(px(5.)).rounded(px(6.)).border_0()
                    .text_size(px(12.5)).font_weight(FontWeight::NORMAL).selected(on)
                    .when(on, |el| el.bg(s3()).text_color(theme::text()).border_1().border_color(theme::border_strong()))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| if this.page_machine().and_then(|m| m.status.ready()).is_some_and(|s| s.settings.model != id) {
                        this.patch_page(Field::Model, json!({ "model": id }), After::Toast(tr("assistant_page_saved")), cx);
                    }))
            }))
    }

    /// Esforço de raciocínio nas rodadas, só na máquina que conhece `EFFORT_API` (ou enviou `effort` no JSON).
    fn page_effort(&self, settings: &Settings, cx: &mut Context<Self>) -> Option<Div> {
        let effort_known = self.page_machine().is_some_and(Machine::supports_effort);
        if !effort_known {
            return None;
        }
        let current = settings.effort.clone();
        let seg = div().mt(px(8.)).flex().gap(px(2.)).p(px(3.)).rounded(px(9.)).bg(theme::inset()).border_1().border_color(theme::border())
            .children(EFFORTS.into_iter().map(|(value, label)| {
                let on = current.as_deref() == value;
                let id_suffix = value.unwrap_or("default");
                press(SharedString::from(format!("assistant-page-effort-{id_suffix}")), Look::Ghost).flex_1().px(px(6.)).py(px(5.)).rounded(px(6.)).border_0()
                    .text_size(px(12.)).font_weight(FontWeight::NORMAL).selected(on)
                    .when(on, |el| el.bg(s3()).text_color(theme::text()).border_1().border_color(theme::border_strong()))
                    .child(tr(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.page_machine().and_then(|m| m.status.ready()).is_some_and(|s| s.settings.effort.as_deref() != value) {
                            this.patch_page(Field::Effort, json!({ "effort": value }), After::Toast(tr("assistant_page_saved")), cx);
                        }
                    }))
            }));
        Some(div().mt(px(12.)).pt(px(12.)).border_t_1().border_color(theme::border()).flex().flex_col()
            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("assistant_page_effort_title")))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("assistant_page_effort_sub")))
            .child(seg))
    }

    /// O teto de uso da conta, só na máquina que o conhece: a antiga gravaria "Salvo" sem efeito.
    fn page_quota(&self) -> Option<Div> {
        let quota_known = self.page_machine().is_some_and(Machine::supports_quota);
        let input = self.assistant.page.quota.clone().filter(|_| quota_known)?;
        let field = div().flex().items_center().rounded(px(8.)).border_1().border_color(theme::border_strong())
            .bg(theme::inset()).overflow_hidden()
            .child(div().w(px(48.)).child(Input::new(&input).small().appearance(false).aria_label(tr("assistant_page_quota_label"))))
            .child(div().px(px(8.)).py(px(5.)).text_size(px(12.5)).text_color(theme::faint()).border_l_1().border_color(theme::border()).child("%"));
        Some(div().mt(px(6.)).py(px(14.)).flex().items_center().gap(px(12.))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(tr("assistant_quota")))
                .child(div().text_size(px(12.5)).text_color(theme::muted()).child(tr("assistant_page_quota_sub"))))
            .child(field))
    }

    fn render_page_activity(&self, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = &self.assistant.page;
        let names: HashMap<&str, &str> = status.integrations.iter().map(|i| (i.id.as_str(), i.name.as_str())).collect();
        let name = |id: &str| names.get(id).map_or_else(|| id.to_owned(), |n| (*n).to_owned());
        let now = Local::now();
        let body = match &page.overview.value {
            None => hint(tr("loading")),
            Some(Err(error)) => hint(error.clone()),
            Some(Ok(o)) if o.activity.is_empty() => hint(tr("assistant_page_activity_empty")),
            Some(Ok(o)) => div().relative().pl(px(40.) - px(22.))
                .child(div().absolute().left(px(5.)).top(px(14.)).bottom(px(14.)).w(px(1.)).bg(theme::border_strong()))
                .children(o.activity.iter().map(|activity| {
                    let (bold, rest) = activity_line(activity, &name);
                    let hi = !activity.actions.is_empty();
                    let t = if page.fresh_rounds.contains(&activity.round) {
                        motion::enter(SharedString::from(format!("assistant-page-act-{}", activity.round)), motion::ASSISTANT_ACTIVITY_IN, window, cx)
                    } else { 1. };
                    let dot = div().absolute().left(px(-17.)).top(px(15.)).size(px(7.)).rounded_full()
                        .map(|el| if hi { el.bg(theme::accent()).shadow(vec![BoxShadow { color: theme::accent().opacity(0.25), offset: point(px(0.), px(0.)),
                            blur_radius: px(0.), spread_radius: px(3.), inset: false }]) } else { el.bg(s3()).border(px(1.5)).border_color(theme::border_strong()) });
                    div().relative().flex().gap(px(10.)).py(px(9.)).text_size(px(13.)).opacity(t).top(px(-6. * (1. - t)))
                        .child(dot)
                        .child(div().w(px(42.)).flex_shrink_0().text_color(theme::faint()).child(activity_time(&activity.at, now)))
                        .child(div().flex_1().min_w_0().whitespace_normal().text_color(theme::body_text())
                            .child(StyledText::new(format!("{bold} {rest}")).with_highlights([(0..bold.len(), HighlightStyle {
                                font_weight: Some(FontWeight::MEDIUM), color: Some(theme::text()), ..Default::default() })])))
                })),
        };
        let all = press("assistant-page-activity-all", Look::Ghost).child(tr("assistant_page_see_all"))
            .on_click(cx.listener(|this, _, window, cx| this.open_assistant_conversation(window, cx)));
        card(ICON_ACTIVITY, tr("assistant_page_activity_title"), None, Some(all.into_any_element()), body)
    }

    fn render_page_toast(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.assistant.page.toast.render(window, cx)
    }
}

/// O interruptor de "Ele usa" numa linha de app: precisa da janela, que o desenho da lista não tem à mão.
#[derive(IntoElement)]
struct AppToggle { id: SharedString, on: bool, label: String, change: Rc<dyn Fn(bool, &mut Window, &mut App)> }

impl RenderOnce for AppToggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let change = self.change;
        toggle(self.id, self.on, false, self.label, window, cx, move |next, window, cx| change(next, window, cx))
    }
}

fn permission(glyph: &'static str, title: String, sub: String) -> Div {
    div().flex().gap(px(12.)).p(px(12.)).rounded(px(10.)).border_1().border_color(theme::border()).bg(s2())
        .child(div().size(px(28.)).flex_shrink_0().rounded(px(8.)).bg(s3()).flex().items_center().justify_center().text_size(px(14.)).text_color(theme::text()).child(glyph))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(title))
            .child(div().text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(sub)))
}

/// A lista de canais do Slack da máquina do Assistente, ou por que ela não veio.
/// `integration`: o Slack de onde veio a lista; o canal marcado grava junto.
enum Channels { List { channels: Vec<SlackChannel>, complete: bool, integration: Option<String> }, Missing, Excluded }

/// A ordem da chegada da lista: os marcados primeiro, cada grupo por nome.
fn arrival_order(mut channels: Vec<SlackChannel>, watched: &[WatchedChannel]) -> Vec<SlackChannel> {
    channels.sort_by_key(|c| !watched.iter().any(|w| w.id == c.id));
    channels
}

/// Os canais que têm `query` no nome ("#" e caixa não contam), na ordem em que estão.
fn channels_shown<'a>(channels: &'a [SlackChannel], query: &str) -> Vec<&'a SlackChannel> {
    let query = query.trim().trim_start_matches('#').to_lowercase();
    channels.iter().filter(|c| query.is_empty() || c.name.to_lowercase().contains(&query)).collect()
}

/// Os acompanhados que a lista do Slack não trouxe.
fn not_listed<'a>(channels: &[SlackChannel], watched: &'a [WatchedChannel]) -> Vec<&'a WatchedChannel> {
    watched.iter().filter(|w| !channels.iter().any(|c| c.id == w.id)).collect()
}

/// A lista que vai ao servidor: a de agora (`current`, relida) com o que esta tela marcou e desmarcou desde a última
/// resposta (`confirmed` para `wanted`). O que outro aparelho mudou no meio tempo fica.
fn merge_channels(current: &[WatchedChannel], confirmed: &[WatchedChannel], wanted: &[WatchedChannel]) -> Vec<WatchedChannel> {
    let has = |list: &[WatchedChannel], id: &str| list.iter().any(|c| c.id == id);
    let mut out: Vec<WatchedChannel> = current.iter().filter(|c| !has(confirmed, &c.id) || has(wanted, &c.id)).cloned().collect();
    let added: Vec<WatchedChannel> = wanted.iter().filter(|c| !has(confirmed, &c.id) && !has(&out, &c.id)).cloned().collect();
    out.extend(added);
    out
}

/// A lista dos acompanhados depois de marcar ou desmarcar `channel`; `None` quando marcar passaria do teto.
fn with_channel(list: &[WatchedChannel], channel: WatchedChannel, follow: bool) -> Option<Vec<WatchedChannel>> {
    let mut next: Vec<WatchedChannel> = list.iter().filter(|w| w.id != channel.id).cloned().collect();
    if follow {
        if next.len() >= WATCHED_MAX { return None; }
        next.push(channel);
    }
    Some(next)
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}


/// O que o cartão "Onde ele pensa" lê da máquina do Assistente: as contas de cada motor e os modelos de cada conta.
#[derive(Default)]
pub(super) struct EngineUi {
    lists_for: Option<String>,
    claude: Remote<Value>,
    codex: Remote<Value>,
    agy: Remote<Value>,
    models: HashMap<String, Remote<Vec<ModelOption>>>,
    /// Cada abertura da página: a resposta de modelos de uma abertura anterior não entra.
    opened: u64,
    /// A vez da animação de cada linha que entrou ou trocou de lugar: a chave nova recomeça o movimento.
    moved: HashMap<String, u64>,
    moves: u64,
}

/// Uma conta que a lista pode levar, como as rotas de contas do servidor a mostram.
#[derive(Clone, Debug, PartialEq)]
struct EngineChoice { provider: EngineProvider, account: Option<String>, label: String, signed_in: Option<bool> }

fn engine_title(provider: EngineProvider) -> &'static str {
    match provider { EngineProvider::Claude => "Claude", EngineProvider::Codex => "Codex", EngineProvider::Antigravity => "Antigravity" }
}

fn engine_key(provider: EngineProvider, account: Option<&str>) -> String { format!("{}\u{1f}{}", provider.as_str(), account.unwrap_or_default()) }

/// As contas das três rotas (`claude-configs`, `codex-contas`, `antigravity-contas`) no formato do `EngineSlot`: a padrão de
/// cada motor é `None`.
fn engine_choices(claude: Option<&Value>, codex: Option<&Value>, agy: Option<&Value>) -> Vec<EngineChoice> {
    let default = || tr("assistant_engines_default");
    let mut out = Vec::new();
    for dir in claude.and_then(Value::as_array).into_iter().flatten() {
        let Some(path) = dir["path"].as_str() else { continue };
        let active = dir["active"].as_bool() == Some(true);
        out.push(EngineChoice { provider: EngineProvider::Claude, account: (!active).then(|| path.to_owned()),
            label: if active { default() } else { dir["label"].as_str().unwrap_or(path).to_owned() }, signed_in: None });
    }
    for account in codex.and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = account["id"].as_str() else { continue };
        let main = account["is_default"].as_bool() == Some(true);
        let signed_in = match account["auth"]["status"].as_str() { Some("connected") => Some(true), Some("disconnected") => Some(false), _ => None };
        out.push(EngineChoice { provider: EngineProvider::Codex, account: (!main).then(|| id.to_owned()),
            label: if main { default() } else { account["name"].as_str().unwrap_or(id).to_owned() }, signed_in });
    }
    for account in agy.map(|v| &v["contas"]).and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = account["id"].as_str() else { continue };
        let main = account["padrao"].as_bool() == Some(true);
        out.push(EngineChoice { provider: EngineProvider::Antigravity, account: (!main).then(|| id.to_owned()),
            label: if main { default() } else { id.to_owned() }, signed_in: account["logado"].as_bool() });
    }
    out
}

/// O selo de estado da linha: a cor diz o tom, o texto diz o porquê.
pub(crate) fn engine_chip(text: String, color: Hsla) -> Div {
    div().flex_shrink_0().text_size(px(11.5)).px(px(8.)).py(px(2.)).rounded_full().border_1().border_color(color.opacity(0.35))
        .bg(color.opacity(0.12)).text_color(color).whitespace_nowrap().child(text)
}

impl Hangar {
    fn load_engine_lists(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else { return };
        let engines = &mut self.assistant.page.engines;
        engines.lists_for = Some(key.clone());
        engines.models.clear();
        engines.opened += 1;
        // Sem isto, até a resposta chegar, o menu ofereceria as contas da máquina anterior.
        engines.claude.reset();
        engines.codex.reset();
        engines.agy.reset();
        let reads = [("claude-configs", engines.claude.start()), ("codex-contas", engines.codex.start()), ("antigravity-contas", engines.agy.start())];
        for (path, seq) in reads {
            let (api, key) = (api.clone(), key.clone());
            run_no_window(&self.runtime, async move { api.server_read(&[path], &[], TIMEOUT).await }, cx, move |this: &mut Self, result, cx| {
                let engines = &mut this.assistant.page.engines;
                if engines.lists_for.as_deref() != Some(key.as_str()) { return; }
                let remote = match path { "claude-configs" => &mut engines.claude, "codex-contas" => &mut engines.codex, _ => &mut engines.agy };
                remote.finish(seq, result.map_err(|error| Self::fetch_failure(&error)));
                cx.notify();
            });
        }
    }

    /// Os modelos da conta, lidos uma vez por página: o servidor lê o catálogo de cada conta.
    fn load_engine_models(&mut self, provider: EngineProvider, account: Option<String>, cx: &mut Context<Self>) {
        let Some(key) = self.assistant.page.engines.lists_for.clone() else { return };
        let Some(api) = self.assistant.machines.iter().find(|m| m.key == key).map(|m| m.api.clone()) else { return };
        let entry = engine_key(provider, account.as_deref());
        let opened = self.assistant.page.engines.opened;
        let remote = self.assistant.page.engines.models.entry(entry.clone()).or_default();
        if remote.value.is_some() || remote.loading { return; }
        let seq = remote.start();
        let mut query = vec![("provider", provider.as_str().to_owned())];
        match (provider, account) {
            (EngineProvider::Claude, Some(dir)) => query.push(("config_dir", dir)),
            (EngineProvider::Codex, Some(id)) => query.push(("codex_account", id)),
            (EngineProvider::Antigravity, id) => query.push(("conta", id.unwrap_or_else(|| "default".to_owned()))),
            _ => {}
        }
        run_no_window(&self.runtime, async move {
            let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
            api.server_read(&["model-options"], &query, TIMEOUT * 2).await
        }, cx, move |this: &mut Self, result, cx| {
            let engines = &mut this.assistant.page.engines;
            if engines.lists_for.as_deref() != Some(key.as_str()) || engines.opened != opened { return; }
            let parsed = result.map_err(|error| Self::fetch_failure(&error)).and_then(|value| catalog_models(&value));
            engines.models.entry(entry).or_default().finish(seq, parsed);
            cx.notify();
        });
    }

    fn set_engines(&mut self, engines: Vec<EngineSlot>, cx: &mut Context<Self>) {
        self.patch_page(Field::Engines, json!({ "engines": engines }), After::Toast(tr("assistant_page_saved")), cx);
    }

    /// Marca as linhas para entrarem de novo, com o movimento de troca de lugar.
    fn mark_engines_moved(&mut self, keys: &[String]) {
        let engines = &mut self.assistant.page.engines;
        engines.moves += 1;
        for key in keys { engines.moved.insert(key.clone(), engines.moves); }
    }

    fn swap_engines(&mut self, mut slots: Vec<EngineSlot>, from: usize, to: usize, cx: &mut Context<Self>) {
        if from >= slots.len() || to >= slots.len() { return; }
        slots.swap(from, to);
        let keys = [&slots[from], &slots[to]].map(|s| engine_key(s.provider, s.account.as_deref()));
        self.mark_engines_moved(&keys);
        self.set_engines(slots, cx);
    }

    fn render_page_engines(&mut self, key: &str, status: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.assistant.page.engines.lists_for.as_deref() != Some(key) { self.load_engine_lists(key.to_owned(), cx); }
        let settings = &status.settings;
        let slots = settings.engines.clone();
        let auto = slots.is_empty();
        for slot in &slots { self.load_engine_models(slot.provider, slot.account.clone(), cx); }
        let engines = &self.assistant.page.engines;
        let choices = engine_choices(engines.claude.ok(), engines.codex.ok(), engines.agy.ok());
        let lists_loading = engines.claude.loading || engines.codex.loading || engines.agy.loading;
        let lists_error = [&engines.claude, &engines.codex, &engines.agy].into_iter()
            .find_map(|remote| remote.value.as_ref().and_then(|v| v.as_ref().err()).cloned());
        let first = settings.model.clone();
        let seg = div().flex().gap(px(2.)).p(px(3.)).rounded(px(9.)).bg(theme::inset()).border_1().border_color(theme::border())
            .children([(true, "assistant_engines_auto_tab"), (false, "assistant_engines_list_tab")].into_iter().map(|(is_auto, label)| {
                let on = auto == is_auto;
                let first = first.clone();
                press(SharedString::from(format!("assistant-engines-mode-{is_auto}")), Look::Ghost).flex_1().px(px(10.)).py(px(5.)).rounded(px(6.)).border_0()
                    .text_size(px(12.5)).font_weight(FontWeight::NORMAL).selected(on)
                    .when(on, |el| el.bg(s3()).text_color(theme::text()).border_1().border_color(theme::border_strong()))
                    .child(tr(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if on { return; }
                        // A lista nasce com o que a ordem automática já fazia primeiro: a Claude padrão, no modelo escolhido.
                        let next = if is_auto { Vec::new() } else { vec![EngineSlot { provider: EngineProvider::Claude, account: None, model: first.clone() }] };
                        if !is_auto { this.mark_engines_moved(&[engine_key(EngineProvider::Claude, None)]); }
                        this.set_engines(next, cx);
                    }))
            }));
        let body = if auto {
            div().flex().flex_col()
                .child(div().mt(px(12.)).p(px(12.)).rounded(px(10.)).border_1().border_dashed().border_color(theme::border_strong())
                    .text_size(px(12.5)).text_color(theme::muted()).whitespace_normal().child(tr("assistant_engines_auto")))
                .child(div().mt(px(12.)).text_size(px(12.)).text_color(theme::faint()).child(tr("assistant_engines_claude_model")))
                .child(div().mt(px(6.)).child(self.claude_model_seg(&settings.model, cx)))
        } else {
            let count = slots.len();
            let rows = (0..count).map(|i| self.render_engine_row(i, &slots, &choices, window, cx)).collect::<Vec<_>>();
            let present: Vec<String> = slots.iter().map(|s| engine_key(s.provider, s.account.as_deref())).collect();
            let available: Vec<EngineChoice> = choices.iter().filter(|c| !present.contains(&engine_key(c.provider, c.account.as_deref()))).cloned().collect();
            let weak = cx.entity().downgrade();
            let base = slots.clone();
            let full = count >= ENGINES_MAX;
            let add = Button::new("assistant-engines-add").outline().small().rounded(px(8.)).disabled(full)
                .child(div().flex().items_center().gap(px(6.)).child(chrome::small_icon(IconName::Plus, 13., theme::muted())).child(tr("assistant_engines_add")))
                .dropdown_menu(move |menu, _, _| {
                    if available.is_empty() {
                        let text = if lists_loading { tr("loading") } else { lists_error.clone().unwrap_or_else(|| tr("assistant_engines_add_none")) };
                        return menu.item(PopupMenuItem::new(text).disabled(true));
                    }
                    available.iter().fold(menu, |menu, choice| {
                        let (weak, base, choice) = (weak.clone(), base.clone(), choice.clone());
                        let label = format!("{} · {}", engine_title(choice.provider), choice.label);
                        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let mut next = base.clone();
                            next.push(EngineSlot { provider: choice.provider, account: choice.account.clone(), model: String::new() });
                            let key = engine_key(choice.provider, choice.account.as_deref());
                            let _ = weak.update(cx, |this, cx| { this.mark_engines_moved(&[key]); this.set_engines(next, cx); });
                        }))
                    })
                });
            div().flex().flex_col()
                .child(div().mt(px(12.)).flex().flex_col().gap(px(6.)).children(rows))
                .child(div().mt(px(10.)).flex().items_center().gap(px(10.)).child(add)
                    .child(div().text_size(px(12.)).text_color(theme::faint()).child(tr("assistant_engines_count").replace("{n}", &count.to_string()).replace("{max}", &ENGINES_MAX.to_string()))))
        };
        let card = card(ICON_STAR, tr("assistant_engines_title"), Some(tr("assistant_engines_sub")), None, div().flex().flex_col()
            .child(seg)
            .child(body)
            .children(self.page_effort(settings, cx))
            .children(self.page_quota())
            .child(hint(tr("assistant_engines_note"))));
        popup::anchor(card, crate::tour::anchors::ASSISTANT_ENGINES)
    }

    fn render_engine_row(&self, i: usize, slots: &[EngineSlot], choices: &[EngineChoice], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (slot, count) = (&slots[i], slots.len());
        let engines = &self.assistant.page.engines;
        let key = engine_key(slot.provider, slot.account.as_deref());
        let choice = choices.iter().find(|c| c.provider == slot.provider && c.account == slot.account);
        let account = choice.map(|c| c.label.clone())
            .unwrap_or_else(|| slot.account.clone().unwrap_or_else(|| tr("assistant_engines_default")));
        let models = engines.models.get(&key);
        let mut items: Vec<(String, String)> = vec![(String::new(), tr("assistant_engines_model_default"))];
        items.extend(models.and_then(Remote::ok).into_iter().flatten().map(|m| (m.value(), m.label())));
        let loading = models.is_none_or(|m| m.loading);
        let failed = models.and_then(|m| m.value.as_ref()).and_then(|v| v.as_ref().err()).cloned();
        let current = items.iter().find(|(value, _)| *value == slot.model).map_or_else(|| slot.model.clone(), |(_, label)| label.clone());
        let weak = cx.entity().downgrade();
        let base = slots.to_vec();
        let model = Button::new(SharedString::from(format!("assistant-engines-model-{i}"))).outline().small().rounded(px(8.))
            .child(div().flex().items_center().gap(px(6.)).max_w(px(190.)).child(div().truncate().child(current))
                .child(chrome::small_icon(IconName::ChevronDown, 13., theme::muted())))
            .dropdown_menu(move |menu, _, _| {
                let chosen = base[i].model.clone();
                let menu = items.iter().fold(menu, |menu, (value, label)| {
                    let (weak, base, value) = (weak.clone(), base.clone(), value.clone());
                    menu.item(PopupMenuItem::new(label.clone()).checked(value == chosen).on_click(move |_, _, cx| {
                        let mut next = base.clone();
                        next[i].model = value.clone();
                        let _ = weak.update(cx, |this, cx| this.set_engines(next, cx));
                    }))
                });
                match (&failed, loading) {
                    (Some(error), _) => menu.item(PopupMenuItem::new(error.clone()).disabled(true)),
                    (None, true) => menu.item(PopupMenuItem::new(tr("loading")).disabled(true)),
                    _ => menu,
                }
            });
        let chip = match (choice.and_then(|c| c.signed_in), slot.provider) {
            (Some(false), _) => Some(engine_chip(tr("assistant_engines_signed_out"), theme::warning())),
            (_, EngineProvider::Antigravity) => Some(engine_chip(tr("assistant_engines_cards"), theme::info())),
            _ => None,
        };
        let step = |id: &str, icon: IconName, label: &str, off: bool| press(SharedString::from(format!("assistant-engines-{id}-{i}")), Look::Ghost)
            .size(px(26.)).p_0().rounded(px(6.)).border_0().disabled(off).accessibility_label(tr(label))
            .child(chrome::small_icon(icon, 13., if off { theme::faint().opacity(0.4) } else { theme::muted() }));
        let (up, down, remove) = (slots.to_vec(), slots.to_vec(), slots.to_vec());
        let turn = engines.moved.get(&key).copied().unwrap_or_default();
        let t = motion::enter(SharedString::from(format!("assistant-engines-row-{key}-{turn}")), motion::REORDER, window, cx);
        // A linha que entrou ou trocou de lugar sobe e acende na cor da marca, e apaga devagar.
        let glow = if turn == 0 { 0. } else { 1. - t };
        let controls = [
            step("up", IconName::ChevronUp, "assistant_engines_up", i == 0)
                .on_click(cx.listener(move |this, _, _, cx| this.swap_engines(up.clone(), i, i.saturating_sub(1), cx))).into_any_element(),
            step("down", IconName::ChevronDown, "assistant_engines_down", i + 1 == count)
                .on_click(cx.listener(move |this, _, _, cx| this.swap_engines(down.clone(), i, i + 1, cx))).into_any_element(),
            step("remove", IconName::Close, "assistant_engines_remove", false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = remove.clone();
                    next.remove(i);
                    this.set_engines(next, cx);
                })).into_any_element(),
        ];
        engine_row(i, slot.provider, account, model.into_any_element(), chip, Vec::from(controls), glow)
            .relative().top(px(6. * (1. - t))).opacity(0.4 + 0.6 * t)
    }
}

/// A linha de uma conta em "Onde ele pensa": posição, logo, motor e conta, modelo, selo e o que vem no fim. `glow` (0..1)
/// acende a borda e o fundo na cor da marca. A animação da novidade desenha a mesma linha.
pub(crate) fn engine_row(index: usize, provider: EngineProvider, account: String, model: AnyElement, chip: Option<Div>, tail: Vec<AnyElement>,
    glow: f32) -> Div {
    let name = provider.as_str();
    let (brand, _) = theme::provider(name);
    // O modelo e o selo vão sob o nome: a coluna da direita da página é estreita.
    div().flex().items_center().gap(px(10.)).pl(px(8.)).pr(px(6.)).py(px(8.)).rounded(px(10.)).bg(s2()).border_1()
        .border_color(if glow > 0. { brand.opacity(0.25 + 0.4 * glow) } else { theme::border() })
        .when(glow > 0., |el| el.bg(brand.opacity(0.08 * glow)))
        .child(div().w(px(14.)).flex_shrink_0().text_size(px(12.)).text_color(theme::faint()).child((index + 1).to_string()))
        .child(chrome::provider_glyph(name, 28.))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
            .child(div().flex().flex_wrap().items_center().gap(px(8.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(engine_title(provider)))
                .children(chip))
            .child(div().truncate().font_family(theme::MONO).text_size(px(11.)).text_color(theme::muted()).child(account))
            .child(div().flex().child(model)))
        .children(tail)
}

#[cfg(test)]
mod tests {
    use super::{Activity, After, Failure, Field, IGNORED_ITEM_MAX, IGNORED_MAX, MoveFailure, PageUi, Refresh, RoundStatus, RoundTrigger, Settings, VecDeque, Write,
        activity_line, apply_patch, carried_settings, days_hint, hours_label, move_callout_cap, next_round, off_outcome, reading_list, refresh, restored,
        settings_body, tr, with_ignored, with_pending, arrival_order, channels_shown, not_listed, merge_channels, with_channel};
    use hangar_api::assistant::{CallVoice, SlackChannel, WATCHED_MAX, WatchedChannel};
    use hangar_api::assistant::RoundCall;
    use chrono::{Local, TimeZone};
    use serde_json::json;

    fn activity() -> Activity {
        Activity { round: "r".into(), at: "2026-12-16T11:00:00Z".into(), trigger: RoundTrigger::Schedule, status: RoundStatus::Done, posted: false,
            summary: false, cards: 0, actions: Vec::new(), integrations_read: Vec::new(), sessions_read: 0 }
    }

    #[test]
    fn engine_choices_name_each_default_account_none() {
        let claude = json!([{"path": "/home/d/.claude", "label": "Pessoal", "active": true}, {"path": "/home/d/.claude-b", "label": "Trabalho", "active": false}]);
        let codex = json!([{"id": "codex", "name": "Codex", "is_default": true, "auth": {"status": "connected"}},
            {"id": "work", "name": "Work", "is_default": false, "auth": {"status": "disconnected"}}]);
        let agy = json!({"instalado": true, "contas": [{"id": "default", "padrao": true, "logado": true}, {"id": "extra", "padrao": false, "logado": false}]});
        let choices = super::engine_choices(Some(&claude), Some(&codex), Some(&agy));
        let short: Vec<(&str, Option<&str>, Option<bool>)> = choices.iter().map(|c| (c.provider.as_str(), c.account.as_deref(), c.signed_in)).collect();
        assert_eq!(short, [("claude", None, None), ("claude", Some("/home/d/.claude-b"), None), ("codex", None, Some(true)), ("codex", Some("work"), Some(false)),
            ("antigravity", None, Some(true)), ("antigravity", Some("extra"), Some(false))]);
    }

    #[test]
    fn the_open_move_confirmation_grows_with_its_text() {
        assert_eq!(move_callout_cap(1.), None, "aberta, a altura é a do conteúdo: os botões não são cortados");
        assert_eq!(move_callout_cap(0.5), Some(45.), "abrindo ou fechando, o teto segue a animação");
    }

    #[test]
    fn a_patch_changes_only_the_fields_it_carries() {
        let settings = Settings { model: "opus".into(), instructions: "antes".into(), ..Settings::default() };
        let next = apply_patch(&settings, &json!({ "instructions": "depois" })).expect("junta");
        assert_eq!(next.instructions, "depois");
        assert_eq!(next.model, "opus", "o resto fica");
        assert!(apply_patch(&settings, &json!({ "times": "não é lista" })).is_none(), "o que não cabe não vira configuração");
    }

    #[test]
    fn the_activity_line_says_what_the_round_did() {
        let quiet = Activity { integrations_read: vec!["slack".into()], sessions_read: 6, ..activity() };
        let (bold, rest) = activity_line(&quiet, &|id| if id == "slack" { "Slack".into() } else { id.into() });
        assert_eq!(bold, tr("assistant_page_act_quiet"));
        assert!(rest.contains("Slack") && rest.contains('6'), "{rest}");
        let opened = Activity { trigger: RoundTrigger::Owner, actions: vec![RoundCall { tool: "new_session".into(),
            arguments: json!({ "nome": "revisar-pr-1028", "servidor": "Notebook" }), failed: false, unread: false, file: None }], ..activity() };
        let (bold, rest) = activity_line(&opened, &|id| id.into());
        assert_eq!(bold, tr("assistant_page_act_opened"));
        assert!(rest.contains("revisar-pr-1028") && rest.contains("Notebook"), "{rest}");
        let summary = Activity { summary: true, posted: true, cards: 3, ..activity() };
        assert_eq!(activity_line(&summary, &|id| id.into()).0, tr("assistant_page_act_summary"));
        let failed = Activity { status: RoundStatus::Limited, ..activity() };
        assert_eq!(activity_line(&failed, &|id| id.into()).0, tr("assistant_page_act_failed"));
    }

    #[test]
    fn days_and_reading_lists_read_like_the_mock() {
        assert_eq!(days_hint(&[5, 1, 2, 3, 4]), tr("assistant_page_days_work"));
        assert_eq!(days_hint(&[0, 1, 2, 3, 4, 5, 6]), tr("assistant_page_days_all"));
        assert_eq!(days_hint(&[]), tr("assistant_page_days_none"));
        assert_eq!(reading_list(&[], 0), "");
        assert_eq!(reading_list(&["Slack".into()], 0), "Slack");
    }

    #[test]
    fn moving_carries_the_owner_settings() {
        let settings = Settings { times: vec!["08:00".into()], weekdays: vec![1, 2], model: "opus".into(), quota_ceiling_pct: 80,
            instructions: "curto".into(), excluded_integrations: vec!["slack".into()], ..Settings::default() };
        let carried = carried_settings(&settings, &Settings::default());
        let moved = apply_patch(&Settings::default(), &carried).expect("vira configuração");
        assert_eq!((moved.times, moved.weekdays, moved.model, moved.instructions, moved.excluded_integrations),
            (settings.times, settings.weekdays, settings.model, settings.instructions, settings.excluded_integrations));
        assert_eq!(moved.quota_ceiling_pct, 80);
        assert!(carried.get("enabled").is_none() && carried.get("notes").is_none(), "ligar é de quem liga; notas não vão pelo PUT");
        assert!(["beta", "enabled_at", "configured"].iter().all(|key| carried.get(key).is_none()), "o que o servidor controla fica");
    }

    /// A voz da ligação cita uma conta Codex desta máquina: fica nela, como os motores, e a escolhida não recusa a troca.
    /// O resto do número de agente (vigiados, avisos, ligação ao dono) também é desta máquina.
    #[test]
    fn moving_leaves_the_call_voice_on_its_machine() {
        let watched = hangar_api::assistant::WatchedContact {
            number: hangar_api::assistant::WhatsappNumber::Agent, jid: "5511999990011@s.whatsapp.net".into(), name: "Ana".into(),
            mode: hangar_api::assistant::WatchMode::Notify,
        };
        let settings = Settings { call_voice: CallVoice::Codex, call_voice_account: Some("trabalho".into()), whatsapp_notify: true,
            call_owner_urgent: true, watched_contacts: vec![watched], ..Settings::default() };
        let carried = carried_settings(&settings, &Settings::default());
        for key in ["call_voice", "call_voice_account", "watched_contacts", "whatsapp_notify", "call_owner_urgent"] {
            assert!(carried.get(key).is_none(), "{key}: {carried}");
        }
    }

    #[test]
    fn assistant_watch_choices_move_with_the_owner_and_patch_alone() {
        let settings = Settings { watch_promised: false, pending_after_hours: 8, ignored: vec!["#alertas".into()], ..Settings::default() };
        let moved = apply_patch(&Settings::default(), &carried_settings(&settings, &Settings::default())).expect("vira configuração");
        assert_eq!((moved.watch_waiting, moved.watch_promised, moved.watch_hangar, moved.pending_after_hours, moved.ignored),
            (true, false, true, 8, vec!["#alertas".to_owned()]));
        let next = apply_patch(&settings, &serde_json::json!({ "watch_hangar": false })).expect("junta");
        assert!(!next.watch_hangar && !next.watch_promised && next.watch_owed && next.pending_after_hours == 8, "só o interruptor mexido muda");
        assert_eq!(hours_label(1), tr("assistant_watch_hours_one"));
        assert_eq!(hours_label(4), tr("assistant_watch_hours").replace("{n}", "4"));
    }

    #[test]
    fn assistant_ignored_list_refuses_blank_repeated_and_overflow() {
        let list = vec!["#alertas".to_owned()];
        assert_eq!(with_ignored(&list, "  @bot alerta "), Some(vec!["#alertas".to_owned(), "@bot alerta".to_owned()]));
        assert_eq!(with_ignored(&list, "#ALERTAS"), None, "maiúsculas não fazem outro item");
        assert_eq!(with_ignored(&list, "   "), None);
        let long = "x".repeat(IGNORED_ITEM_MAX + 10);
        assert_eq!(with_ignored(&[], &long).map(|l| l[0].chars().count()), Some(IGNORED_ITEM_MAX));
        let full: Vec<String> = (0..IGNORED_MAX).map(|n| format!("#c{n}")).collect();
        assert_eq!(with_ignored(&full, "#outro"), None);
    }

    #[test]
    fn turning_off_names_the_machines_left_unchecked() {
        assert_eq!(off_outcome(&[], &[]), Ok(()));
        let unchecked = off_outcome(&[], &["Notebook (sem resposta)".into()]).expect_err("sem conferir não é sucesso");
        assert!(unchecked.contains("Notebook"), "{unchecked}");
        let both = off_outcome(&["Desktop (erro)".into()], &["Notebook".into()]).expect_err("falhou");
        assert!(both.contains("Desktop") && both.contains("Notebook"), "{both}");
    }

    #[test]
    fn an_error_stays_until_its_own_field_is_touched() {
        let mut page = PageUi::default();
        page.fail(Field::Model, "modelo".into());
        page.fail(Field::Quota, "teto".into());
        page.touch(Field::Times);
        assert_eq!(page.errors.len(), 2, "mexer em outro campo não apaga");
        page.fail(Field::Model, "modelo de novo".into());
        assert_eq!(page.errors.iter().filter(|(f, _)| *f == Field::Model).count(), 1, "um aviso por campo");
        page.touch(Field::Model);
        assert_eq!(page.errors, vec![(Field::Quota, "teto".to_owned())]);
    }

    #[test]
    fn next_round_counts_days_in_local_time() {
        let now = Local.with_ymd_and_hms(2026, 12, 16, 13, 20, 0).single().expect("hora válida");
        let today = Local.with_ymd_and_hms(2026, 12, 16, 14, 0, 0).single().expect("hora válida").to_rfc3339();
        let tomorrow = Local.with_ymd_and_hms(2026, 12, 17, 8, 0, 0).single().expect("hora válida").to_rfc3339();
        assert_eq!(next_round(Some(&today), now), Some(tr("assistant_page_next_today").replace("{hora}", "14:00")));
        assert_eq!(next_round(Some(&tomorrow), now), Some(tr("assistant_page_next_tomorrow").replace("{hora}", "08:00")));
        assert_eq!(next_round(None, now), None);
    }

    #[test]
    fn an_old_server_gets_the_whole_settings_with_the_change_on_top() {
        let settings = Settings { enabled: true, configured: true, enabled_at: Some("2026-12-01T10:00:00Z".into()), times: vec!["08:00".into()],
            weekdays: vec![1, 2], model: "opus".into(), quota_ceiling_pct: 80, ..Settings::default() };
        let patch = json!({ "model": "haiku" });
        assert_eq!(settings_body(Some(48), Some(&settings), patch.clone()), Some(patch.clone()), "da 48 em diante, só a mudança");
        let full = settings_body(Some(47), Some(&settings), patch.clone()).expect("corpo inteiro");
        let saved: Settings = serde_json::from_value(full.clone()).expect("vira configuração");
        assert_eq!(saved.model, "haiku");
        assert!(saved.enabled && saved.configured && saved.enabled_at == settings.enabled_at, "ligado e a hora de ligar ficam");
        assert_eq!((saved.times, saved.weekdays), (settings.times.clone(), settings.weekdays.clone()));
        assert!(full.get("notes").is_none(), "notas não vão pelo PUT");
        assert!(settings_body(None, Some(&settings), patch.clone()).is_some_and(|body| body.get("enabled").is_some()), "versão não lida conta como antiga");
        assert!(settings_body(Some(47), None, patch).is_none(), "sem a configuração lida, o servidor antigo não recebe nada");
    }

    #[test]
    fn a_channel_write_keeps_what_another_device_changed() {
        let ch = |id: &str| WatchedChannel { id: id.into(), name: id.into(), integration: None };
        let ids = |list: Vec<WatchedChannel>| list.into_iter().map(|c| c.id).collect::<Vec<_>>();
        // Outro aparelho tirou o x enquanto esta tela marcava o y: o x não volta.
        assert_eq!(ids(merge_channels(&[ch("a")], &[ch("a"), ch("x")], &[ch("a"), ch("x"), ch("y")])), ["a", "y"]);
        // Esta tela desmarcou o a; o b que o outro aparelho marcou fica.
        assert_eq!(ids(merge_channels(&[ch("a"), ch("b")], &[ch("a")], &[])), ["b"]);
        // Já marcado lá também: não repete.
        assert_eq!(ids(merge_channels(&[ch("y")], &[], &[ch("y")])), ["y"]);
    }

    #[test]
    fn a_reply_keeps_the_writes_still_waiting() {
        let saved = Settings { model: "opus".into(), quota_ceiling_pct: 70, ..Settings::default() };
        let pending = VecDeque::from([Write { field: Field::Model, patch: json!({ "model": "haiku" }), after: After::Toast(String::new()) }]);
        let shown = with_pending(saved, &pending);
        assert_eq!(shown.model, "haiku", "a resposta do orçamento não volta o modelo que ainda vai gravar");
        assert_eq!(shown.quota_ceiling_pct, 70);
    }

    #[test]
    fn a_reread_refreshes_a_field_only_without_a_draft() {
        assert_eq!(refresh("0,50", "0,50", "1,00"), Refresh::Replace, "sem mexida, mostra o relido");
        assert_eq!(refresh("0,7", "0,50", "1,00"), Refresh::Keep, "o rascunho fica");
        assert_eq!(refresh("1,00", "0,50", "1,00"), Refresh::Adopt, "já mostra o gravado");
    }

    #[test]
    fn a_lost_reply_on_restoring_the_owner_is_not_called_kept() {
        let failure = |uncertain| Failure { status: None, detail: String::new(), retry_after: None, uncertain, code: None };
        assert!(matches!(restored(Ok(json!({})), failure(false)), MoveFailure::Kept(_)));
        assert!(matches!(restored(Err(failure(false)), failure(false)), MoveFailure::LeftOff(_)));
        assert!(matches!(restored(Err(failure(true)), failure(false)), MoveFailure::Unsure(_)));
    }

    fn channel(id: &str, name: &str) -> SlackChannel { SlackChannel { id: id.into(), name: name.into(), is_private: false, num_members: None } }
    fn watched(id: &str, name: &str) -> WatchedChannel { WatchedChannel { id: id.into(), name: name.into(), integration: None } }

    #[test]
    fn the_channel_list_puts_the_followed_first_once_and_filters_by_name() {
        let channels = arrival_order(vec![channel("C1", "geral"), channel("C2", "n3"), channel("C3", "n3-alertas")], &[watched("C2", "n3")]);
        let names = |shown: Vec<&SlackChannel>| shown.into_iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(channels_shown(&channels, "")), ["n3", "geral", "n3-alertas"]);
        assert_eq!(names(channels_shown(&channels, "#N3")), ["n3", "n3-alertas"], "o # e a caixa não contam");
        let gone = [watched("C9", "arquivado"), watched("C2", "n3")];
        assert_eq!(not_listed(&channels, &gone), [&watched("C9", "arquivado")], "o marcado que a lista não trouxe continua à vista");
    }

    #[test]
    fn following_a_channel_stops_at_the_ceiling_and_unfollowing_always_works() {
        let full: Vec<WatchedChannel> = (0..WATCHED_MAX).map(|n| watched(&format!("C{n}"), &format!("c{n}"))).collect();
        assert_eq!(with_channel(&full, watched("CX", "novo"), true), None, "acima do teto não grava");
        assert_eq!(with_channel(&full, watched("C0", "c0"), false).map(|l| l.len()), Some(WATCHED_MAX - 1));
        assert_eq!(with_channel(&[], watched("C2", "n3"), true), Some(vec![watched("C2", "n3")]));
        assert_eq!(with_channel(&[watched("C2", "n3")], watched("C2", "n3"), true), Some(vec![watched("C2", "n3")]), "marcar de novo não repete");
    }
}
