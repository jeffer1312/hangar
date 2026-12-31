//! Hangar Connect deste servidor: a ligação com a conta, o endereço público, os computadores e os celulares da conta.
//! Celular novo é liberado uma vez na conta, pela faixa do pedido, e passa a entrar em todos os computadores dela.
//! O que vale só nesta máquina fica recolhido em "Acessos só deste computador".
use super::*;
use super::device::Remote;
use super::server_config::chip;
use super::settings::{settings_alert_banner, settings_box, section_head, Disclosure, Page, PageHeader, SettingsPage};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use super::account_machines::{AccountSource, EnterFailure, FLASH, Standing, standing_label};
use super::accounts::LoginPort;
use super::sign_in::{LinkPlace, email_code, google_logo, looks_like_email};
use gpui_kit::component::switch::Switch;
use hangar_connect_client::{AccountEmail, AccountSettings, ConnectMachine, EntrySecret, GoogleLink, MachineEntry};
use hangar_api::status::{ConnectStage, ConnectStep};
use gpui_kit::component::progress::Progress;

/// O serviço é um só: ninguém digita o endereço dele.
const SERVICE_URL: &str = "https://connect.hangar.dev.br";
/// Uma volta do relógio da página; ligando, o estado é lido em cada uma.
pub(super) const POLL_EVERY: Duration = Duration::from_secs(1);
/// Ninguém avisa de aparelho novo na conta: com a página aberta, quem pede liberação aparece em até tantas voltas.
const FULL_EVERY: u32 = 10;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Status { enabled: bool, running: bool, host: Option<String>, error: Option<String>, stage: Option<ConnectStage>,
    /// O servidor entra na conta pela sessão do app, sem a senha; o de antes disso não manda o campo.
    pub(super) link_session: bool }

pub(super) fn parse_status(value: Value) -> Result<Status, String> {
    let flag = |key: &str| value.get(key).and_then(Value::as_bool).ok_or_else(|| tr("invalid_response"));
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    // Passo ilegível não derruba o resto do estado.
    let stage = value.get("stage").and_then(|stage| serde_json::from_value(stage.clone()).ok());
    Ok(Status { enabled: flag("enabled")?, running: flag("running")?, host: text("host"), error: text("error"), stage, link_session: value["link_session"] == true })
}

/// `running` é a supervisão ligada, `enabled` os dois filhos de pé: ligado e subindo ainda não é pronto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase { Unlinked, Stopped, Starting, Ready }

fn phase(status: &Status) -> Phase {
    match (status.running, status.enabled, status.host.is_some()) {
        (true, true, _) => Phase::Ready,
        (true, false, _) => Phase::Starting,
        (false, _, true) => Phase::Stopped,
        (false, _, false) => Phase::Unlinked,
    }
}

/// Os passos da ligação, na ordem da lista na tela.
pub(super) const LINK_STEPS: [ConnectStep; 7] = [ConnectStep::SigningIn, ConnectStep::Registering, ConnectStep::DownloadingCaddy, ConnectStep::TunnelLogin,
    ConnectStep::StartingSite, ConnectStep::Certificate, ConnectStep::CheckingOutside];

/// O cartão da página. A ligação andando ou parada num passo vale mais que a fase: o certificado e a conferência de fora
/// andam com o túnel e o Caddy já de pé.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Shown { Unlinked, Stopped, Steps { at: usize, download: Option<(u64, Option<u64>)> }, Starting, Failed { text: String, at: Option<ConnectStep> }, Ready }

pub(super) fn shown(status: &Status) -> Shown {
    let now = phase(status);
    if let Some(stage) = &status.stage {
        if let Some(at) = LINK_STEPS.iter().position(|step| *step == stage.step) {
            return Shown::Steps { at, download: stage.done_bytes.map(|done| (done, stage.total_bytes)) };
        }
        // Sem ligação não há o que tentar de novo: a recusa do pedido de ligar aparece no formulário.
        if stage.step == ConnectStep::Failed && now != Phase::Unlinked {
            let key = stage.code.as_deref().and_then(stage_failure).unwrap_or("connect_failed_generic");
            return Shown::Failed { text: tr_shared(key, &[]), at: stage.at.filter(|step| LINK_STEPS.contains(step)) };
        }
    }
    match now {
        Phase::Unlinked => Shown::Unlinked,
        Phase::Stopped => Shown::Stopped,
        Phase::Starting => Shown::Starting,
        Phase::Ready => Shown::Ready,
    }
}

/// O nome do passo na língua da pessoa; passo que esta versão não conhece fica sem nome.
pub(super) fn step_label(step: ConnectStep) -> Option<String> {
    (step != ConnectStep::Unknown).then(|| tr_shared(&format!("connect_step_{}", step.as_str()), &[]))
}

/// A frase de cada código da ligação que parou; `None` é código com frase própria ou que esta versão não conhece.
pub(super) fn stage_failure(code: &str) -> Option<&'static str> {
    Some(match code {
        "connect_download_failed" => "connect_failed_download",
        "connect_binary_hash" | "connect_binary_missing" => "connect_failed_binary",
        "connect_binary_write_failed" | "connect_private_failed" | "connect_path_invalid" => "connect_failed_write",
        "connect_platform_unsupported" => "connect_failed_platform",
        "connect_program_blocked" => "connect_failed_program_blocked",
        "connect_program_missing" => "connect_failed_program_missing",
        "connect_start_failed" | "connect_leftover_alive" | "connect_child_failed" | "connect_child_down" | "connect_taskkill_missing"
            | "connect_state_unreadable" | "connect_service_invalid" => "connect_failed_start",
        "connect_tunnel_login_refused" => "connect_failed_tunnel_login",
        "connect_tunnel_proxy_refused" => "connect_failed_tunnel_proxy",
        "connect_tunnel_down" => "connect_failed_tunnel_down",
        "connect_certificate_timeout" => "connect_failed_certificate",
        "connect_outside_unreachable" => "connect_failed_outside",
        "connect_port_is_main" | "connect_port_busy" => "connect_failed_port",
        _ => return None,
    })
}

const MIB: f64 = (1u64 << 20) as f64;

/// A barra (0 a 100) e o "12,0 de 40,0 MB" do download; sem o tamanho total não há conta a mostrar.
fn download_progress(done: u64, total: Option<u64>) -> Option<(f32, String)> {
    let total = total.filter(|total| *total > 0)?;
    let mb = |bytes: u64| super::costs::dec(bytes as f64 / MIB, 1);
    let percent = (done.min(total) as f64 * 100. / total as f64) as f32;
    Some((percent, tr_shared("connect_download_progress", &[("done", &mb(done)), ("total", &mb(total))])))
}

/// `Gone` junta o revogado (lápide que a conta guarda para as máquinas) e um estado que este app ainda não conhece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum DeviceStatus { Pending, Approved, #[serde(other)] Gone }

/// Serviço antigo não manda o tipo: todo mundo é aparelho.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum DeviceKind { Machine, #[default] #[serde(other)] Device }

/// Uma linha de `GET /api/connect/account-devices`: celular ou PC da conta. O PC tem o nome da máquina no serviço.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct Device {
    device_id: String, name: String, status: DeviceStatus, #[serde(default)] kind: DeviceKind, created_at: f64,
    #[serde(default)] approved_at: Option<f64>,
    /// O código que o aparelho mostra no pedido; serviço antigo não manda.
    #[serde(default)] install_code: Option<String>,
    /// Último uso (segundos), cidade aproximada e emulador: serviço antigo não manda.
    #[serde(default)] last_used: Option<f64>,
    #[serde(default)] city: Option<String>,
    #[serde(default)] test: bool,
}

impl Device {
    pub(super) fn id(&self) -> &str { &self.device_id }
    pub(super) fn name(&self) -> &str { &self.name }
    pub(super) fn install_code(&self) -> Option<&str> { self.install_code.as_deref() }
    pub(super) fn created_at(&self) -> f64 { self.created_at }
    pub(super) fn is_machine(&self) -> bool { self.kind == DeviceKind::Machine }
    #[cfg(debug_assertions)]
    pub(super) fn demo_pending(id: &str, name: &str, code: &str, created_at: f64) -> Self {
        Self { device_id: id.into(), name: name.into(), status: DeviceStatus::Pending, kind: DeviceKind::Device, created_at,
            approved_at: None, install_code: Some(code.into()), last_used: None, city: None, test: false }
    }
}

pub(super) fn parse_devices(value: Value) -> Result<Vec<Device>, String> {
    let mut all: Vec<Device> = serde_json::from_value(value).map_err(|_| tr("invalid_response"))?;
    all.retain(|device| device.status != DeviceStatus::Gone);
    // O pedido esperando liberação é o que pede ação.
    all.sort_by_key(|device| device.status != DeviceStatus::Pending);
    Ok(all)
}

/// As linhas da conta por lista. Computador liberado fica de fora: ele está em "Computadores da conta".
struct AccountGroups<'a> { requests: Vec<&'a Device>, phones: Vec<&'a Device>, tests: Vec<&'a Device> }

/// Pedido é celular ou computador esperando; os de teste viram uma linha só. Celular usado por último vem primeiro.
fn account_groups(devices: &[Device]) -> AccountGroups<'_> {
    let mut groups = AccountGroups { requests: Vec::new(), phones: Vec::new(), tests: Vec::new() };
    for device in devices {
        match (device.status, device.kind, device.test) {
            (DeviceStatus::Pending, _, _) => groups.requests.push(device),
            (DeviceStatus::Approved, DeviceKind::Device, false) => groups.phones.push(device),
            (DeviceStatus::Approved, DeviceKind::Device, true) => groups.tests.push(device),
            _ => {}
        }
    }
    groups.phones.sort_by(|a, b| used_at(b).total_cmp(&used_at(a)));
    groups
}

/// Os pedidos de acesso da conta, celulares e computadores esperando: os mesmos da faixa da página.
pub(super) fn account_requests(devices: &[Device]) -> Vec<&Device> { account_groups(devices).requests }

/// Os celulares já liberados na conta (não inclui PCs nem emuladores de teste).
pub(super) fn account_approved_phones(devices: &[Device]) -> Vec<&Device> { account_groups(devices).phones }

/// Sem uso conhecido conta como o mais antigo.
fn used_at(device: &Device) -> f64 { device.last_used.unwrap_or(f64::MIN) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum LocalStatus { Pending, Approved, #[serde(other)] Denied }

/// Uma linha de `GET /api/connect/devices`: aparelho aprovado ou esperando nesta máquina.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct LocalDevice {
    device_id: String, name: String, status: LocalStatus, #[serde(default)] last_seen: Option<u64>,
    /// O código que o celular mostra, pronto do servidor; servidor antigo não manda.
    #[serde(default)] install_code: Option<String>,
    /// Entrou pela conta: aparece em "Celulares com acesso", não aqui; o app que entrou por outro computador fica aqui.
    #[serde(default)] account_device: Option<String>,
    #[serde(default)] created_at: Option<u64>,
    /// O computador a quem esta máquina deu a chave ao adicioná-lo; sem ele, é um app.
    #[serde(default)] peer: Option<String>,
    /// O servidor leu o peers.json: só aí a falta de `peer` prova que é app. Servidor antigo não manda.
    #[serde(default)] peers_checked: bool,
    /// Desde quando o servidor grava o uso; servidor antigo não manda.
    #[serde(default)] tracked_since: Option<u64>,
}

impl LocalDevice {
    pub(super) fn id(&self) -> &str { &self.device_id }
    pub(super) fn name(&self) -> &str { &self.name }
    pub(super) fn install_code(&self) -> Option<&str> { self.install_code.as_deref() }
    pub(super) fn created_at(&self) -> Option<f64> { self.created_at.map(|ts| ts as f64) }
    pub(super) fn is_pending(&self) -> bool { self.status == LocalStatus::Pending }
    pub(super) fn is_approved_app(&self) -> bool { self.status == LocalStatus::Approved && self.peers_checked && self.peer.is_none() }
}

/// Todos os aparelhos desta máquina, inclusive os que entraram pré-aprovados pela conta (usado pelo assistente).
pub(super) fn parse_all_local_devices(value: Value) -> Result<Vec<LocalDevice>, String> {
    let mut all: Vec<LocalDevice> = serde_json::from_value(value).map_err(|_| tr("invalid_response"))?;
    all.retain(|device| device.status != LocalStatus::Denied);
    all.sort_by_key(|device| device.status != LocalStatus::Pending);
    Ok(all)
}

/// Só os que não vieram pela conta; recusado só fica guardado para o aparelho ler a recusa. Pendente primeiro.
/// O app aprovado que veio pela conta fica: quem desenha separa o que entrou por outro computador.
fn parse_local_devices(value: Value) -> Result<Vec<LocalDevice>, String> {
    let mut all: Vec<LocalDevice> = serde_json::from_value(value).map_err(|_| tr("invalid_response"))?;
    all.retain(|device| device.status != LocalStatus::Denied && (device.account_device.is_none() || device.is_approved_app()));
    all.sort_by_key(|device| device.status != LocalStatus::Pending);
    Ok(all)
}

enum DeviceView<'a, T> { Loading, Failed(&'a str), Empty, Loaded(&'a [T]) }

/// O que a lista mostra. Numa releitura o valor anterior fica na tela: `Loading` é só a primeira.
fn device_view<T>(list: &Remote<Vec<T>>) -> DeviceView<'_, T> {
    match &list.value {
        None => DeviceView::Loading,
        Some(Err(error)) => DeviceView::Failed(error),
        Some(Ok(devices)) if devices.is_empty() => DeviceView::Empty,
        Some(Ok(devices)) => DeviceView::Loaded(devices),
    }
}

/// Um pedido esperando liberação: da conta (vale em todas as máquinas) ou só desta máquina (app antigo).
/// O "Tirar os N" dos aparelhos de teste em voo, no lugar do aparelho em `Connect::answering`.
const TESTS_ROW: &str = "connect-tests";

#[derive(Clone, Copy)]
enum Request<'a> { Account(&'a Device), Local(&'a LocalDevice) }

/// As linhas de `GET /api/connect/devices` que não vieram pela conta, por destino.
struct LocalGroups<'a> { pending: Vec<&'a LocalDevice>, apps: Vec<&'a LocalDevice>, peers: Vec<&'a LocalDevice> }

/// `peer` é a chave que este computador deu a outro ao adicioná-lo; o resto é app que entrou sem a conta.
/// `machines`: os computadores da conta. App que entrou por um deles não tem linha em "Celulares com acesso", e sem ela
/// aqui ninguém tiraria o acesso dele; `None` (a conta não foi lida) mostra todos pelo mesmo motivo.
fn local_groups<'a>(devices: &'a [LocalDevice], machines: Option<&[&str]>) -> LocalGroups<'a> {
    let mut groups = LocalGroups { pending: Vec::new(), apps: Vec::new(), peers: Vec::new() };
    for device in devices {
        if device.account_device.as_deref().is_some_and(|by| machines.is_some_and(|machines| !machines.contains(&by))) { continue; }
        match (device.status, &device.peer) {
            (LocalStatus::Pending, _) => groups.pending.push(device),
            (_, Some(_)) => groups.peers.push(device),
            (_, None) => groups.apps.push(device),
        }
    }
    groups
}

const UNUSED_FOR: u64 = 30 * 24 * 60 * 60;

/// Os apps sem uso há 30 dias: do último uso ou, sem ele, da criação, nunca antes de o servidor gravar o uso
/// (`tracked_since`): uso de antes disso não ficou no disco. Fica quem não tem a data de criação, quem veio de servidor
/// antigo e quem não tem `peers_checked`, porque a chave pode ser de outro computador.
fn unused_for_30_days(apps: &[&LocalDevice], now: u64) -> Vec<String> {
    apps.iter().filter(|device| device.peers_checked && device.tracked_since.is_some_and(|tracked| {
        let since = device.last_seen.or_else(|| device.created_at.map(|created| created.max(tracked)));
        since.is_some_and(|since| now.saturating_sub(since) >= UNUSED_FOR)
    })).map(|device| device.device_id.clone()).collect()
}

/// Sem prévia aberta o Parar não faria nada; com a leitura falhando, ele fica para a prévia que talvez esteja aberta.
fn shows_stop(open: bool, read_failed: bool) -> bool { open || read_failed }

/// O cartão da prévia: com o Connect pronto, ou fora dele enquanto uma prévia talvez aberta precisa do Parar.
fn shows_site(shown: &Shown, open: bool, read_failed: bool) -> bool { *shown == Shown::Ready || shows_stop(open, read_failed) }

/// Um pedaço da legenda de uma linha.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Bit { Text(String), Place(String), Online(bool) }

/// A legenda de uma linha: grupos separados por " · ". O que o serviço não mandou (antigo, sem base de cidade) não entra.
pub(crate) type Legend = Vec<Vec<Bit>>;

fn said(text: String) -> Vec<Bit> { vec![Bit::Text(text)] }

fn used_text(at: f64, now: f64) -> String { tr("connect_used").replace("{when}", &super::side::ago(now - at)) }

/// "liberado em <data>", ou "hoje" no mesmo dia local; `plural` é a linha dos aparelhos de teste.
fn released_text(at: f64, now: f64, plural: bool) -> Option<String> {
    let day = |at: f64| chrono::DateTime::from_timestamp(at as i64, 0).map(|t| t.with_timezone(&chrono::Local).date_naive());
    let date = day(at)?;
    let (today, on) = if plural { ("connect_tests_released_today", "connect_tests_released_on") } else { ("connect_released_today", "connect_released_on") };
    if Some(date) == day(now) { return Some(tr(today)); }
    Some(tr(on).replace("{date}", &date.format(if crate::i18n::english() { "%m/%d" } else { "%d/%m" }).to_string()))
}

/// Cidade, último uso e liberação de um celular; `plural` é a linha dos de teste. A miniatura da novidade usa a mesma.
pub(crate) fn device_legend(city: Option<String>, last_used: Option<f64>, approved_at: Option<f64>, plural: bool, now: f64) -> Legend {
    let mut legend = Legend::new();
    legend.extend(city.map(|city| vec![Bit::Place(city)]));
    legend.extend(last_used.map(|at| said(used_text(at, now))));
    legend.extend(approved_at.and_then(|at| released_text(at, now, plural)).map(said));
    legend
}

fn phone_legend(device: &Device, now: f64) -> Legend { device_legend(device.city.clone(), device.last_used, device.approved_at, false, now) }

/// A linha dos de teste: cidade e uso do mais recente, e a liberação mais nova.
fn tests_legend(tests: &[&Device], now: f64) -> Legend {
    let Some(recent) = tests.iter().max_by(|a, b| used_at(a).total_cmp(&used_at(b))) else { return Legend::new() };
    let released = tests.iter().filter_map(|device| device.approved_at).max_by(f64::total_cmp);
    device_legend(recent.city.clone(), recent.last_used, released, tests.len() > 1, now)
}

fn request_legend(city: Option<&str>, created_at: Option<f64>, code: Option<&str>, now: f64) -> Legend {
    let mut legend = Legend::new();
    legend.extend(city.map(|city| vec![Bit::Place(city.to_owned())]));
    legend.extend(created_at.map(|at| said(super::side::ago(now - at))));
    legend.extend(code.map(|code| said(tr("connect_request_code").replace("{code}", code))));
    legend
}

/// No ar com a cidade; desligado, quando e onde foi visto.
pub(crate) fn computer_legend(online: bool, last_seen: Option<f64>, city: Option<String>, now: f64) -> Legend {
    let mut legend = vec![vec![Bit::Online(online)]];
    let place = city.map(Bit::Place);
    match (online, last_seen) {
        (false, Some(at)) => {
            let when = super::side::ago(now - at);
            legend.push(match place {
                Some(place) => vec![Bit::Text(tr("connect_seen_in").replace("{when}", &when)), place],
                None => said(tr("connect_seen").replace("{when}", &when)),
            });
        }
        _ => legend.extend(place.map(|place| vec![place])),
    }
    legend
}

fn machine_legend(machine: &AccountMachine, now: f64) -> Legend { computer_legend(machine.online, machine.last_seen, machine.city.clone(), now) }

fn legend_view(legend: Legend) -> Div {
    let mut line = div().flex().flex_wrap().items_center().gap_x(px(6.)).text_xs().text_color(theme::muted());
    let last = legend.len().saturating_sub(1);
    for (at, group) in legend.into_iter().enumerate() {
        // O separador fica preso ao pedaço anterior: quebrando a linha, ele não abre a seguinte.
        let mut piece = div().flex().items_center().gap_x(px(6.));
        for bit in group {
            piece = piece.child(match bit {
                Bit::Text(text) => div().child(text),
                Bit::Place(city) => div().flex().items_center().gap(px(3.)).text_color(theme::text())
                    .child(chrome::small_icon(IconName::MapPin, 12., theme::muted())).child(city),
                Bit::Online(online) => div().flex().items_center().gap(px(5.)).text_color(if online { theme::success_text() } else { theme::muted() })
                    .child(div().size(px(7.)).rounded_full().bg(if online { theme::success() } else { theme::faint() }))
                    .child(tr(if online { "connect_computer_online" } else { "connect_machine_offline" })),
            });
        }
        if at < last { piece = piece.child(div().child("·")); }
        line = line.child(piece);
    }
    line
}

/// O que uma linha das listas da conta mostra: a página e a miniatura da novidade desenham pelo mesmo `account_row`.
pub(crate) struct RowLook {
    pub(crate) id: String,
    pub(crate) name: String,
    /// A etiqueta ao lado do nome ("este", "3 de teste").
    pub(crate) badge: Option<Div>,
    pub(crate) legend: Legend,
    pub(crate) error: Option<String>,
}

/// Nome com a etiqueta, a legenda embaixo e a ação à direita.
pub(crate) fn account_row(look: RowLook, right: Option<AnyElement>, first: bool) -> Stateful<Div> {
    let RowLook { id, name, badge, legend, error } = look;
    div().id(SharedString::from(format!("connect-row-{id}"))).flex().items_center().gap_3().px_4().py_3()
        .when(!first, |el| el.border_t_1().border_color(theme::border()))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
            .child(div().flex().items_center().gap_2().min_w_0()
                .child(div().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(name))
                .children(badge.map(|badge| badge.flex_shrink_0())))
            .child(legend_view(legend))
            .children(error.map(|error| div().id(SharedString::from(format!("connect-row-error-{id}"))).role(Role::Alert)
                .text_xs().text_color(theme::danger_text()).whitespace_normal().child(error))))
        .children(right)
}

/// A etiqueta "este" da linha deste computador.
pub(crate) fn this_badge() -> Div { chip(tr("connect_this_badge"), theme::accent_text(), theme::accent_dim()) }

/// O "⋯" da linha sem o menu; quem chama pendura o menu.
pub(crate) fn computer_menu_button(id: &str, name: &str, disabled: bool) -> Button {
    Button::new(SharedString::from(format!("connect-computer-menu-{id}"))).ghost().small().icon(IconName::Ellipsis).flex_shrink_0()
        .accessibility_label(tr("connect_computer_more").replace("{name}", name)).disabled(disabled)
}

/// Largura mínima do menu do "⋯".
pub(crate) const COMPUTER_MENU_WIDTH: f32 = 200.;

/// O item "Remover da conta" do menu do "⋯", em vermelho.
pub(crate) fn computer_remove_item() -> Div { div().text_color(theme::danger()).child(tr("connect_computer_remove")) }

/// O título de seção com a contagem ao lado.
fn counted(title: String, count: Option<String>) -> Div {
    div().flex().items_baseline().gap_2().child(title)
        .children(count.map(|count| div().text_size(px(13.)).font_weight(FontWeight::NORMAL).text_color(theme::muted()).child(count)))
}

/// O cabeçalho de "Celulares com acesso", com quantos há quando a lista foi lida.
pub(crate) fn phones_head(count: Option<usize>) -> Div {
    section_head(IconName::Smartphone, counted(tr("connect_phones_title"), count.map(|n| n.to_string())), Some(tr("connect_phones_help")), None, px(0.))
}

/// O "Tirar acesso" de uma linha de celular, sem a ação.
pub(crate) fn revoke_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().flex_shrink_0().outline().label(label)
}

/// A etiqueta "3 de teste" da linha dos emuladores.
pub(crate) fn tests_badge(count: usize) -> Div {
    chip(tr("connect_tests_badge").replace("{n}", &count.to_string()), theme::warning_text(), theme::warning().alpha(0.15))
}

/// "Tirar os 3"; um só tem o Tirar acesso de sempre.
pub(crate) fn tests_revoke_label(count: usize) -> String {
    if count == 1 { tr_shared("connect_device_revoke", &[]) } else { tr("connect_tests_revoke").replace("{n}", &count.to_string()) }
}

/// O cabeçalho de "Computadores da conta", com "5 · 3 no ar" quando a lista foi lida.
pub(crate) fn computers_head(count: Option<(usize, usize)>) -> Div {
    let count = count.map(|(all, online)| tr("connect_computers_count").replace("{n}", &all.to_string()).replace("{online}", &online.to_string()));
    section_head(IconName::Monitor, counted(tr("connect_computers_title"), count), Some(tr_shared("connect_computers_subtitle", &[])), None, px(0.))
}

/// Este computador conta, sempre no ar. Lista não lida fica sem número, não com zero.
fn computer_count(list: Option<&AccountList>) -> Option<(usize, usize)> {
    list.map(|list| (1 + list.machines.len(), 1 + list.machines.iter().filter(|machine| machine.online).count()))
}

/// Os outros computadores da conta, os no ar primeiro; este computador vem antes, fora desta lista.
fn other_computers(list: Option<&AccountList>) -> Vec<&AccountMachine> {
    let mut machines: Vec<&AccountMachine> = list.into_iter().flat_map(|list| list.machines.iter()).collect();
    machines.sort_by_key(|machine| !machine.online);
    machines
}

/// O erro de uma resposta fica junto de quem foi respondido: na faixa do pedido ou na linha da lista.
fn error_of(error: &Option<(String, String)>, id: &str) -> Option<String> {
    error.as_ref().filter(|(who, _)| who == id).map(|(_, text)| text.clone())
}

/// O erro da remoção cujo computador não está na lista: a linha sumiu com ele (saiu da conta e ficou neste app),
/// então ele vai para o aviso da seção. Lista sem leitura boa também não tem a linha.
fn loose_remove_error<'a>(error: &'a Option<(String, String)>, machines: Option<&AccountList>) -> Option<&'a str> {
    let (id, text) = error.as_ref()?;
    let listed = machines.is_some_and(|list| list.machines.iter().any(|machine| &machine.machine_id == id));
    (!listed).then_some(text.as_str())
}

/// A frase da remoção que falhou; a que tirou da conta e não daqui diz o nome, porque aparece fora da linha.
fn remove_failure_text(error: &Failure, name: &str) -> String {
    match error.code.as_deref() {
        Some("connect_machine_peer_left") => tr("connect_machine_peer_left").replace("{name}", name),
        _ => failure_text(error),
    }
}

/// O botão de ligar do formulário da conta: a página e o assistente dizem o mesmo.
pub(super) fn link_button_label(saving: bool, relink: bool, create: bool) -> String {
    if saving { tr("connect_turning_on") } else if relink { tr("connect_turn_on_again") }
    else if create { tr("connect_create_and_link") } else { tr("connect_login_and_link") }
}

/// O `GET /api/connect`: a página e o assistente leem o estado pela mesma rota e prazo.
pub(super) async fn read_status(api: &Api) -> Result<Value, Failure> { api.server_read(&["connect"], &[], 10).await }

/// A rota que liga o servidor à conta.
pub(super) const LINK_PATH: [&str; 2] = ["connect", "link"];

/// Os aparelhos da conta, com os pedidos de acesso (`GET /api/connect/account-devices`).
pub(super) async fn read_account_devices(api: &Api) -> Result<Value, Failure> { api.server_read(&["connect", "account-devices"], &[], 10).await }

/// Os aparelhos desta máquina (`GET /api/connect/devices`): pedidos locais e celulares que já conectaram aqui.
pub(super) async fn read_local_devices(api: &Api) -> Result<Value, Failure> { api.server_read(&["connect", "devices"], &[], 10).await }

/// Libera ou recusa um pedido local desta máquina (`POST /api/connect/devices/{id}/approve` ou `DELETE`).
pub(super) async fn answer_local_device_api(api: &Api, device: &str, approve: bool) -> Result<Value, Failure> {
    if approve { api.server_send(reqwest::Method::POST, &["connect", "devices", device, "approve"], None, 15).await }
        else { api.server_send(reqwest::Method::DELETE, &["connect", "devices", device], None, 15).await }
}

/// Recusa conhecida na língua da pessoa; o resto, a frase do servidor.
pub(super) fn failure_text(error: &Failure) -> String {
    match error.code.as_deref() {
        Some("connect_login_refused") => tr_shared("connect_error_login", &[]),
        Some("connect_name_invalid" | "connect_service_refused") => tr_shared("connect_account_rules", &[]),
        Some("connect_service_busy") => tr_shared("connect_error_limit", &[]),
        Some("connect_service_unreachable") => tr_shared("connect_error_network", &[]),
        Some("connect_service_failed" | "connect_service_invalid") => tr_shared("connect_error_unavailable", &[]),
        Some("connect_not_linked") => tr_shared("connect_error_not_linked", &[]),
        Some("connect_already_linked") => tr("connect_error_already_linked"),
        Some("connect_machine_limit") => tr("connect_error_machine_limit"),
        Some("connect_machine_taken") => tr_shared("connect_error_machine_taken", &[]),
        Some("connect_same_login") => tr_shared("connect_error_same_login", &[]),
        Some("connect_account_taken") => tr_shared("connect_error_name_taken", &[]),
        Some("connect_account_created_link_failed") => tr("connect_error_account_created"),
        Some("connect_email_invalid") => tr_shared("connect_email_invalid", &[]),
        Some("connect_email_unavailable") => tr_shared("connect_email_unavailable", &[]),
        Some("connect_email_taken") => tr_shared("connect_email_taken", &[]),
        Some("connect_preview_port_refused") => tr("connect_preview_port_refused"),
        Some("connect_not_running") => tr("ports_link_connect_off"),
        Some("connect_link_insecure") => tr_shared("integrations_validation_url_insecure", &[]),
        Some("port_not_http") => tr("ports_not_page"),
        Some("connect_account_machine_pending") => tr_shared("connect_device_waiting_release", &[]),
        Some("connect_account_machine_unknown" | "connect_account_machine_revoked") => tr("connect_account_machine_unknown"),
        Some("connect_account_device_unknown" | "connect_account_device_revoked") => tr("connect_account_device_gone"),
        Some("connect_machine_remove_unavailable") => tr("connect_machine_remove_unavailable"),
        Some("invalid_response") => tr("invalid_response"),
        // Recusa com código de passo da ligação (porta, download, programa bloqueado): a mesma frase do cartão.
        code => code.and_then(stage_failure).map_or_else(|| Hangar::fetch_failure(error), |key| tr_shared(key, &[])),
    }
}

/// A conta ainda não liberou este servidor, ou tirou o acesso dele.
pub(super) fn account_blocked(error: &Failure) -> bool {
    matches!(error.code.as_deref(), Some("connect_account_machine_pending" | "connect_account_machine_revoked"))
}

/// `None`: servidor ou serviço sem as rotas de e-mail (404); a página fica sem a seção e sem o aviso.
fn email_read(result: Result<Value, Failure>) -> Result<Option<AccountEmail>, String> {
    match result {
        Err(error) if error.status == Some(404) => Ok(None),
        result => result.map_err(|error| failure_text(&error))
            .and_then(|value| serde_json::from_value(value).map(Some).map_err(|_| tr("invalid_response"))),
    }
}

/// `None`: servidor ou serviço de antes do interruptor; a página fica sem ele.
fn settings_read(result: Result<Value, Failure>) -> Result<Option<AccountSettings>, String> {
    match result {
        Err(error) if error.status == Some(404) => Ok(None),
        result => result.map_err(|error| failure_text(&error))
            .and_then(|value| serde_json::from_value(value).map(Some).map_err(|_| tr("invalid_response"))),
    }
}

/// O aviso de e-mail adiado volta depois disto.
const REMINDER_AGAIN: u64 = 7 * 24 * 60 * 60;

fn reminders_path() -> Option<PathBuf> { Some(appearance::dir()?.join("connect-email-reminder.json")) }

/// Quando cada conta adiou o aviso (segundos Unix). Arquivo que falta ou não lê: o aviso aparece.
fn read_reminders() -> HashMap<String, u64> {
    reminders_path().and_then(|path| std::fs::read(path).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn write_reminders(reminders: &HashMap<String, u64>) -> std::io::Result<()> {
    let path = reminders_path().ok_or_else(|| std::io::Error::other("sem pasta de configuração"))?;
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
    std::fs::write(path, serde_json::to_vec(reminders).map_err(std::io::Error::other)?)
}

fn reminder_due(postponed: Option<u64>, now: u64) -> bool {
    postponed.is_none_or(|at| now.saturating_sub(at) >= REMINDER_AGAIN)
}

/// Só sem e-mail nenhum: o pendente já aparece no bloco do e-mail, e some do serviço quando o código vence.
fn reminder_shown(email: &AccountEmail, postponed: Option<u64>, now: u64) -> bool {
    email.email.is_none() && email.pending.is_none() && reminder_due(postponed, now)
}

/// O serviço dá a cada máquina `<máquina>.<conta>.<domínio>`.
const ACCOUNT_DOMAIN: &str = "hangar.dev.br";
/// Primeira ligação: os arcos acendem um depois do outro.
const MARK_IN: Duration = Duration::from_millis(900);
const MARK_PULSE: Duration = Duration::from_millis(2400);

/// O endereço que a conta vai dar, mostrado enquanto a pessoa digita; campo vazio mostra o exemplo.
fn address_preview(machine: &str, account: &str) -> String {
    let part = |value: &str, fallback: &str| { let value = service_name(value); if value.is_empty() { fallback.to_owned() } else { value } };
    format!("{}.{}.{ACCOUNT_DOMAIN}", part(machine, "notebook"), part(account, "sua-conta"))
}

/// Nome de conta ou de máquina como vai ao serviço: a prévia do endereço e o envio usam esta mesma forma.
fn service_name(value: &str) -> String { value.trim().to_lowercase() }

/// `(máquina, conta)` do host que o serviço deu a esta máquina.
fn identity_of(host: &str) -> Option<(&str, &str)> {
    let mut labels = host.split('.');
    Some((labels.next().filter(|l| !l.is_empty())?, labels.next().filter(|l| !l.is_empty())?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry { Create, Login }

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct AccountMachine {
    machine_id: String, name: String, host: String, online: bool, added: bool,
    /// Quando o serviço viu a máquina pela última vez e de que cidade: serviço antigo não manda.
    #[serde(default)] last_seen: Option<f64>,
    #[serde(default)] city: Option<String>,
    #[serde(default)] device_status: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct ThisMachine { machine_id: String, #[serde(default)] city: Option<String> }

/// `GET /api/connect/machines`: as outras máquinas da conta; `added` diz se já estão no `peers.json` deste servidor.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct AccountList { this: ThisMachine, machines: Vec<AccountMachine> }

impl AccountMachine {
    fn target(&self) -> ConnectMachine {
        ConnectMachine { machine_id: self.machine_id.clone(), name: self.name.clone(), host: self.host.clone(), online: self.online,
            device_status: self.device_status.clone() }
    }
}

fn parse_account(value: Value) -> Result<AccountList, String> {
    serde_json::from_value(value).map_err(|_| tr("invalid_response"))
}

/// Uma linha de `GET /api/connect/peers`: o pedido de ligar esta máquina a outra.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub(super) struct PeerLink { machine_id: String, stage: String, #[serde(default)] message: Option<String> }

fn parse_links(value: Value) -> Result<Vec<PeerLink>, String> {
    serde_json::from_value(value).map_err(|_| tr("invalid_response"))
}

/// A marca do Hangar acendendo arco por arco; `pulse` repete um respiro enquanto o Connect liga.
pub(super) fn connect_mark(id: &str, size: f32, pulse: bool, reduce: bool) -> AnyElement {
    let arc = |path: &'static str| svg().path(path).absolute().top_0().left_0().size(px(size)).text_color(theme::accent());
    let mut mark = div().relative().size(px(size)).flex_shrink_0();
    if reduce { return mark.children(crate::CONNECT_MARK_ARCS.map(arc)).into_any_element(); }
    // De fora para dentro: uma animação por arco, cada um com a própria janela.
    let lit = |t: f32, from: f32| ((t - from) / 0.6).clamp(0., 1.);
    for (at, path) in crate::CONNECT_MARK_ARCS.into_iter().enumerate() {
        let from = at as f32 * 0.2;
        mark = mark.child(arc(path).with_animation(SharedString::from(format!("{id}-arc-{at}")), Animation::new(MARK_IN).with_easing(crate::motion::ease_out),
            move |el, t| el.opacity(lit(t, from)).top(px(3. * (1. - lit(t, from))))));
    }
    if !pulse || !super::chrome::window_active() { return mark.into_any_element(); }
    mark.with_animation(SharedString::from(format!("{id}-pulse")), Animation::new(MARK_PULSE).repeat(),
        |el, t| el.opacity(0.55 + 0.45 * (0.5 + 0.5 * (t * std::f32::consts::TAU).cos()))).into_any_element()
}

pub(super) fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|port| *port != 0)
}

fn parse_preview(value: Value) -> Result<String, String> {
    value.get("url").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| tr("invalid_response"))
}

fn open_preview_port(value: &Value) -> Option<u64> {
    value.get("preview")?.get("port")?.as_u64()
}

/// Devolve a senha e já esvazia o campo. `set_value` limpa também o desfazer: o Ctrl+Z não a traz de volta.
fn take_password(input: &Entity<InputState>, window: &mut Window, cx: &mut App) -> String {
    let password = input.read(cx).value().to_string();
    input.update(cx, |input, cx| input.set_value("", window, cx));
    password
}

fn submit_on_enter<T: 'static>(input: &Entity<InputState>, submit: fn(&mut T, &mut Window, &mut Context<T>), window: &mut Window,
    cx: &mut Context<T>) -> Subscription {
    cx.subscribe_in(input, window, move |this: &mut T, _, event: &InputEvent, window, cx| {
        if let InputEvent::PressEnter { .. } = event { submit(this, window, cx); }
    })
}

/// O endereço de exemplo acompanha o que se digita na conta e no nome.
fn redraw_on_change<T: 'static>(input: &Entity<InputState>, cx: &mut Context<T>) -> Subscription {
    cx.subscribe(input, |_: &mut T, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); })
}

/// O formulário de ligar, da página do Connect e do assistente de instalação: cada um diz o que o Enter envia.
pub(super) struct LinkForm { account: Entity<InputState>, password: Entity<InputState>, machine: Entity<InputState>, email: Entity<InputState>,
    _subscriptions: [Subscription; 6] }

/// O pedido de ligar já conferido, com a senha fora do campo.
pub(super) struct LinkRequest { account: String, password: String, machine_name: String, create_account: bool, email: String }

impl LinkRequest {
    /// O que a conta nova leva para a etapa do código (o Reenviar usa o e-mail e a senha).
    pub(super) fn signup(&self) -> Option<(String, String, String)> {
        self.create_account.then(|| (self.account.clone(), self.email.clone(), self.password.clone()))
    }

    pub(super) async fn send(self, api: Api) -> Result<Value, Failure> {
        let mut body = json!({"service_url": SERVICE_URL, "account": self.account, "password": self.password, "machine_name": self.machine_name,
            "create_account": self.create_account});
        if self.create_account { body["email"] = json!(self.email); }
        // Servidor antigo só responde depois de baixar o Caddy: prazo longo.
        api.server_send(reqwest::Method::POST, &["connect", "link"], Some(body), 180).await
    }
}

/// "Tentar de novo" da ligação que parou: sobe outra vez com a ligação gravada, sem pedir a senha.
pub(super) async fn retry_link(api: &Api) -> Result<Value, Failure> {
    api.server_send(reqwest::Method::POST, &["connect", "retry"], None, 30).await
}

/// A conta nasceu (mesmo que a ligação tenha falhado depois): o código já foi ao e-mail.
fn account_created(result: &Result<Value, Failure>) -> bool {
    result.as_ref().map_or_else(|error| error.code.as_deref() == Some("connect_account_created_link_failed"), |_| true)
}

/// A resposta de ligar: `created`, a conta nasceu; `to_login`, criar de novo daria nome já usado; e o estado novo ou a frase.
pub(super) struct LinkReply { pub(super) created: bool, pub(super) to_login: bool, pub(super) status: Result<Status, String> }

/// `creating`: o pedido enviado foi o de criar conta.
pub(super) fn link_reply(result: Result<Value, Failure>, creating: bool) -> LinkReply {
    let created = account_created(&result);
    // Criar sem resposta (prazo, rede): a conta pode ter nascido, com o código já no e-mail.
    let unanswered = creating && result.as_ref().is_err_and(|error| error.status.is_none());
    // A conta nasceu e só a ligação falhou: criar de novo daria nome já usado, então o formulário vira o de entrar.
    let to_login = unanswered || result.as_ref().is_err_and(|error| error.code.as_deref() == Some("connect_account_created_link_failed"));
    let status = result.map_err(|error| if unanswered { tr("connect_error_account_maybe_created") } else { failure_text(&error) }).and_then(parse_status);
    LinkReply { created, to_login, status }
}

/// Cadastrar ou trocar o e-mail da conta e confirmar pelo código. `sent`: o e-mail para o qual o código saiu e a senha
/// que o pedido usou, guardada só para o Reenviar.
pub(super) struct EmailStep {
    account: String,
    email: Entity<InputState>, password: Entity<InputState>, code: Entity<InputState>,
    sent: Option<(String, String)>,
    busy: bool,
    /// A pessoa saiu da página com o envio em voo: a senha que a resposta devolve não fica, mesmo que ela já tenha voltado.
    left_while_busy: bool,
    error: Option<String>,
    _subscriptions: [Subscription; 3],
}

impl EmailStep {
    /// `enter`: o que o Enter faz em quem mostra a etapa (enviar ou confirmar).
    pub(super) fn new<T: 'static>(account: String, sent: Option<(String, String)>, enter: fn(&mut T, &mut Window, &mut Context<T>),
        window: &mut Window, cx: &mut Context<T>) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let code = cx.new(|cx| InputState::new(window, cx));
        let _subscriptions = [&email, &password, &code].map(|input| cx.subscribe_in(input, window,
            move |this: &mut T, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => enter(this, window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }));
        Self { account, email, password, code, sent, busy: false, left_while_busy: false, error: None, _subscriptions }
    }

    /// O código já saiu: o Enter confirma em vez de enviar.
    pub(super) fn waits_code(&self) -> bool { self.sent.is_some() }

    /// Enviar e reenviar: a conta, o e-mail e a senha que vão, ou `None` (o erro, quando há, já está no passo). A senha
    /// autentica a troca: token roubado não troca o e-mail da conta.
    pub(super) fn begin_send(&mut self, window: &mut Window, cx: &mut App) -> Option<(String, String, String)> {
        if self.busy { return None; }
        let (email, password) = match self.sent.clone() {
            Some((email, password)) if !password.is_empty() => (email, password),
            // A senha saiu com a página: o Reenviar volta ao formulário, com o e-mail, para pedi-la de novo.
            Some((email, _)) => {
                self.email.update(cx, |input, cx| input.set_value(email, window, cx));
                self.sent = None;
                return None;
            }
            None => {
                let email = self.email.read(cx).value().trim().to_owned();
                if !looks_like_email(&email) {
                    self.error = Some(tr_shared("connect_email_invalid", &[]));
                    return None;
                }
                let password = take_password(&self.password, window, cx);
                if password.is_empty() { return None; }
                (email, password)
            }
        };
        (self.busy, self.left_while_busy, self.error) = (true, false, None);
        Some((self.account.clone(), email, password))
    }

    /// A conta e o código digitado, quando o código já saiu e tem a forma certa.
    pub(super) fn begin_confirm(&mut self, cx: &App) -> Option<(String, String)> {
        if self.busy || self.sent.is_none() { return None; }
        let code = email_code(&self.code.read(cx).value())?;
        (self.busy, self.error) = (true, None);
        Some((self.account.clone(), code))
    }

    /// A resposta do envio do código: o passo vira o de digitar o código, ou mostra o erro. `away`: quem mostra a etapa
    /// já não está nela; com isso, ou com a pessoa tendo saído durante o pedido, a senha não fica para o Reenviar.
    pub(super) fn sent_reply(&mut self, result: Result<(String, String), String>, away: bool, window: &mut Window, cx: &mut App) {
        self.busy = false;
        match result {
            Ok(mut sent) => {
                if std::mem::take(&mut self.left_while_busy) || away { sent.1.clear(); }
                (self.sent, self.error) = (Some(sent), None);
                self.code.update(cx, |input, cx| input.set_value("", window, cx));
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn refused(&mut self, error: String) { (self.busy, self.error) = (false, Some(error)); }
}

/// Pede ao serviço o código para `email`; devolve o e-mail e a senha, que o Reenviar usa.
pub(super) async fn send_email_code(account: String, email: String, password: String) -> Result<(String, String), String> {
    let client = super::sign_in::new_client()?;
    client.change_email(SERVICE_URL, &account, &password, &email).await.map(|()| (email, password))
        .map_err(|error| super::sign_in::change_email_failure(&error))
}

pub(super) async fn confirm_email_code(account: String, code: String) -> Result<(), String> {
    let client = super::sign_in::new_client()?;
    client.confirm_email(SERVICE_URL, &account, &code).await.map_err(|error| super::sign_in::email_failure(&error))
}

/// O que os botões da etapa do e-mail chamam em quem a mostra.
pub(super) struct EmailActions<T> {
    pub(super) send: fn(&mut T, &mut Window, &mut Context<T>),
    pub(super) confirm: fn(&mut T, &mut Context<T>),
    pub(super) close: fn(&mut T, &mut Context<T>),
}

/// Cadastrar ou trocar o e-mail (e-mail e senha atual) e, depois, o código que chegou nele.
pub(super) fn email_step_view<T: 'static>(step: &EmailStep, has_email: bool, actions: EmailActions<T>, cx: &mut Context<T>) -> Div {
    let EmailActions { send, confirm, close } = actions;
    let busy = step.busy;
    match &step.sent {
        None => {
            let ready = looks_like_email(&step.email.read(cx).value()) && !step.password.read(cx).value().is_empty();
            email_form_step(has_email, chrome::input_field(tr_shared("connect_email", &[]), &step.email, busy),
                chrome::input_field(tr_shared("connect_email_current_password", &[]), &step.password, busy), step.error.clone(), busy, ready,
                Button::new("connect-email-send").on_click(cx.listener(move |this, _, window, cx| send(this, window, cx))),
                Button::new("connect-email-cancel").on_click(cx.listener(move |this, _, _, cx| close(this, cx))))
        }
        Some((email, _)) => {
            let ready = email_code(&step.code.read(cx).value()).is_some();
            email_code_step(email, chrome::input_field(tr_shared("connect_email_code", &[]), &step.code, busy), step.error.clone(), busy, ready,
                Button::new("connect-email-confirm").on_click(cx.listener(move |this, _, _, cx| confirm(this, cx))),
                Button::new("connect-email-resend").on_click(cx.listener(move |this, _, window, cx| send(this, window, cx))),
                Button::new("connect-email-later").on_click(cx.listener(move |this, _, _, cx| close(this, cx))))
        }
    }
}

/// Servidor guardado que é esta máquina do Connect: salvo pelo endereço dela ou com ela como terceiro caminho.
fn saved_with_connect(servers: &[super::servers::ServerEntry], host: &str) -> bool {
    let address = super::servers::norm(&format!("https://{host}"));
    servers.iter().any(|entry| super::servers::norm(&entry.address) == address
        || entry.connect.as_ref().is_some_and(|c| super::servers::norm(&c.url) == address))
}

/// O que falta no formulário de ligar; `email` só ao criar conta.
fn link_fields_error(account: &str, no_password: bool, machine_name: &str, email: Option<&str>) -> Option<String> {
    if account.is_empty() || no_password || machine_name.is_empty() { return Some(tr("connect_fields_required")); }
    email.filter(|email| !looks_like_email(email)).map(|_| tr_shared("connect_email_invalid", &[]))
}

/// O nome que o app já mostra para esta máquina, no formato que o serviço aceita: minúsculas, números e hífen, sem `--`.
pub(super) fn machine_label(shown: &str) -> String {
    let mut label = String::new();
    for c in shown.trim().to_lowercase().chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if !(c == '-' && (label.is_empty() || label.ends_with('-'))) { label.push(c); }
    }
    label.truncate(32);
    label.trim_end_matches('-').to_owned()
}

impl LinkForm {
    /// `submit`: o que o Enter na senha, no nome ou no e-mail envia.
    pub(super) fn new<T: 'static>(machine_name: String, submit: fn(&mut T, &mut Window, &mut Context<T>), window: &mut Window,
        cx: &mut Context<T>) -> Self {
        let account = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let machine = cx.new(|cx| InputState::new(window, cx).default_value(machine_name));
        let email = cx.new(|cx| InputState::new(window, cx));
        let _subscriptions = [submit_on_enter(&password, submit, window, cx), submit_on_enter(&machine, submit, window, cx),
            submit_on_enter(&email, submit, window, cx), redraw_on_change(&account, cx), redraw_on_change(&machine, cx), redraw_on_change(&email, cx)];
        Self { account, password, machine, email, _subscriptions }
    }

    /// Confere antes de tirar a senha do campo: Enter com o e-mail pela metade não a apaga. `create_account` pede o e-mail.
    pub(super) fn take_request(&self, create_account: bool, window: &mut Window, cx: &mut App) -> Result<LinkRequest, String> {
        let account = service_name(&self.account.read(cx).value());
        let machine_name = service_name(&self.machine.read(cx).value());
        let email = self.email.read(cx).value().trim().to_owned();
        if let Some(error) = link_fields_error(&account, self.password.read(cx).value().is_empty(), &machine_name, create_account.then_some(email.as_str())) {
            return Err(error);
        }
        let password = take_password(&self.password, window, cx);
        Ok(LinkRequest { account, password, machine_name, create_account, email })
    }
}

/// Os campos de criar conta ou de entrar, com a prévia do endereço; quem mostra põe em volta o título e os botões.
pub(super) fn link_form_fields(form: &LinkForm, create: bool, saving: bool, cx: &App) -> Div {
    let hint = |text: String| div().text_xs().text_color(theme::muted()).whitespace_normal().child(text);
    let account_value = form.account.read(cx).value().to_string();
    let show_preview = create || !account_value.contains('@');
    let preview = address_preview(&form.machine.read(cx).value().to_string(), &account_value);
    let account_label = tr_shared(if create { "connect_account_name" } else { "connect_reset_login" }, &[]);
    div().flex().flex_col().gap_3()
        .child(div().flex().flex_col().gap_1().child(chrome::input_field(account_label, &form.account, saving))
            .when(show_preview, |el| el.child(hint(tr("connect_address_preview").replace("{address}", &preview)))))
        .when(create, |el| el.child(chrome::input_field(tr_shared("connect_email", &[]), &form.email, saving)))
        .child(div().flex().flex_col().gap_1().child(chrome::input_field(tr("connect_password"), &form.password, saving))
            .when(create, |el| el.child(hint(tr("connect_password_hint")))))
        .child(div().flex().flex_col().gap_1().child(chrome::input_field(tr("connect_machine_name"), &form.machine, saving))
            .child(hint(tr("connect_machine_hint"))))
}

/// Criar conta só envia com algo que pareça e-mail.
pub(super) fn link_form_ready(form: &LinkForm, create: bool, cx: &App) -> bool { !create || looks_like_email(&form.email.read(cx).value()) }

#[derive(Default)]
pub(in crate::app) struct Connect {
    status: Remote<Status>,
    /// Voltas do relógio de 1 s com a página aberta; a leitura completa sai a cada `FULL_EVERY`.
    ticks: u32,
    devices: Remote<Vec<Device>>,
    /// A conta não libera este servidor: os computadores dela só entram por ele depois.
    blocked: bool,
    saving: bool,
    /// O envio em voo liga pela conta que acabou de entrar no app, sem formulário na tela.
    by_session: bool,
    error: Option<String>,
    /// O aparelho da conta com Liberar, Recusar ou Tirar acesso em voo: um por vez.
    answering: Option<String>,
    /// (aparelho, frase) da última resposta que falhou.
    device_error: Option<(String, String)>,
    /// Aparelhos desta máquina que não vieram pela conta: aprovados aqui e pedidos de app antigo.
    local: Remote<Vec<LocalDevice>>,
    /// O aparelho desta máquina com Aprovar, Recusar ou Tirar acesso em voo: um por vez.
    local_answering: Option<String>,
    local_error: Option<(String, String)>,
    /// "Acessos só deste computador" aberto; fechado de início, é a parte que pouca gente precisa.
    local_open: bool,
    /// "Tirar os sem uso há 30 dias" em voo, e da última vez quantos saíram e o primeiro erro.
    pruning: bool,
    prune_note: Option<(String, Option<String>)>,
    form: Option<LinkForm>,
    /// A porta da prévia aberta no servidor e até quando (segundos Unix): o link pode ter saído da tela, a prévia não.
    preview_open: Option<(u64, Option<u64>)>,
    preview_busy: bool,
    preview_error: Option<String>,
    /// A última leitura do estado da prévia falhou: o Parar fica à vista.
    preview_read_error: Option<String>,
    /// Sem ligação: `None` mostra a abertura; escolhido, o formulário de criar conta ou de entrar.
    entry: Option<Entry>,
    machines: Remote<AccountList>,
    /// Acompanhamento dos pedidos de ligar a outra máquina: falha de leitura só deixa a linha como estava.
    links: Vec<PeerLink>,
    links_failing: bool,
    /// Última releitura da lista da conta que falhou, mostrada junto da lista boa anterior.
    machines_error: Option<String>,
    linking: Option<String>,
    link_error: Option<String>,
    /// E-mail da conta, lido pela chave desta máquina.
    email: Remote<Option<AccountEmail>>,
    email_step: Option<EmailStep>,
    /// Criar conta em voo: conta, e-mail e senha, que a etapa do código leva para o Reenviar.
    signup: Option<(String, String, String)>,
    /// Quando cada conta adiou o aviso de e-mail; lido do disco ao abrir a página.
    reminders: Option<HashMap<String, u64>>,
    /// O computador com "Remover da conta" em voo, e (computador, frase) da última remoção que falhou.
    removing: Option<String>,
    remove_error: Option<(String, String)>,
    /// "Exigir aprovação de novos aparelhos", da conta; a mudança em voo e o erro da última.
    approval: Remote<Option<AccountSettings>>,
    approval_saving: bool,
    approval_error: Option<String>,
    /// O vínculo do Google com o navegador aberto; largar fecha a porta do retorno. `google_seq`: resposta de outro número é de um
    /// pedido que já saiu.
    google: Option<LoginPort>,
    google_seq: u64,
    google_unlinking: bool,
    google_error: Option<String>,
    /// A conta da última leitura que respondeu.
    known_account: Option<String>,
    /// Vinculado há pouco: a linha brilha.
    google_linked_at: Option<Instant>,
}

impl Connect {
    /// Quem pediu o vínculo saiu, da página ou da conta.
    fn leave_google(&mut self) { (self.google, self.google_error) = (None, None); }

    /// Este pedido de vínculo ainda é o da tela.
    fn google_waits(&self, seq: u64) -> bool { self.google.is_some() && self.google_seq == seq }

    /// `false`: a resposta é de um pedido que já não vale.
    fn google_answered(&mut self, seq: u64, result: Result<GoogleLink, String>) -> bool {
        if !self.google_waits(seq) { return false; }
        self.google = None;
        match result {
            Ok(GoogleLink::Linked(settings)) => { self.approval.set(Ok(Some(settings))); self.google_linked_at = Some(Instant::now()); }
            Ok(GoogleLink::Taken { taken }) => self.google_error = Some(tr_shared("connect_google_taken", &[("email", &taken)])),
            Err(error) => self.google_error = Some(error),
        }
        true
    }

    /// A conta deste servidor, pelo endereço.
    fn account(&self) -> Option<String> { identity_of(self.status.ok()?.host.as_deref()?).map(|(_, account)| account.to_owned()) }

    /// Religar ao mesmo servidor guarda o que está na tela, inclusive o que foi digitado. As respostas da conexão
    /// anterior não chegam mais (o filtro descarta), então nada fica esperando por elas.
    pub(super) fn carry_over(mut self) -> Self {
        (self.saving, self.preview_busy, self.linking, self.answering, self.local_answering) = (false, false, None, None, None);
        (self.pruning, self.removing, self.approval_saving, self.approval.loading, self.by_session) = (false, None, false, false, false);
        (self.google, self.google_unlinking) = (None, false);
        if let Some(step) = &mut self.email_step { step.busy = false; }
        self.signup = None;
        // A leitura em voo era da conexão anterior e a resposta não chega: a rodada lê de novo.
        self.email.loading = false;
        self
    }

    /// Ligando, o passo muda em segundos: o estado é lido a cada volta do relógio.
    fn polls_fast(&self) -> bool {
        self.saving || self.status.ok().is_some_and(|status| matches!(shown(status), Shown::Steps { .. } | Shown::Starting))
    }

    /// O e-mail ainda não lido e sem pedido em voo: depois de religar ou de trocar de servidor.
    fn email_unread(&self) -> bool { self.email.value.is_none() && !self.email.loading }

    /// Resposta de ligar ou desligar: a fase nova, ou `None` com o erro já na tela.
    /// `creating`: o pedido enviado foi o de criar conta.
    fn saved(&mut self, result: Result<Value, Failure>, creating: bool) -> Option<Phase> {
        (self.saving, self.by_session) = (false, false);
        let reply = link_reply(result, creating);
        if reply.to_login { self.entry = Some(Entry::Login); }
        match reply.status {
            Ok(mut status) => {
                // Só o `GET` diz se o servidor aceita a sessão do app.
                status.link_session |= self.status.ok().is_some_and(|before| before.link_session);
                let now = phase(&status);
                // Desligado: as máquinas e os pedidos eram da ligação que acabou.
                if now == Phase::Unlinked {
                    (self.machines, self.machines_error, self.links, self.links_failing) = (Remote::default(), None, Vec::new(), false);
                    self.email.reset();
                    self.approval.reset();
                    self.leave_google();
                    self.google_unlinking = false;
                }
                self.entry = None;
                self.status.set(Ok(status));
                Some(now)
            }
            Err(error) => { self.error = Some(error); None }
        }
    }

    /// Releitura que falha não apaga a lista boa: o erro fica ao lado dela. Sem lista, o erro ocupa o lugar.
    fn machines_read(&mut self, seq: u64, result: Result<AccountList, String>) -> bool {
        let failed = result.as_ref().err().cloned();
        let previous = if matches!(self.machines.value, Some(Ok(_))) { self.machines.value.take() } else { None };
        if !self.machines.finish(seq, result) {
            if previous.is_some() { self.machines.value = previous; }
            return false;
        }
        self.machines_error = match (failed, previous) {
            (Some(error), Some(previous)) => { self.machines.value = Some(previous); Some(error) }
            _ => None,
        };
        true
    }

    /// A lista da conta só é relida em rodada enquanto um pedido de ligar ainda espera resposta.
    fn linking_in_progress(&self) -> bool {
        self.links.iter().any(|link| matches!(link.stage.as_str(), "requesting" | "waiting_approval"))
    }

    /// O formulário que está na tela: com a ligação parada é sempre o de entrar ("Ligar de novo").
    fn shown_entry(&self) -> Entry {
        match self.status.ok().map(phase) {
            Some(Phase::Stopped) => Entry::Login,
            _ => self.entry.unwrap_or(Entry::Login),
        }
    }

    /// Acompanhamento dos pedidos de ligar: a tela fica com a última leitura boa, e o log ganha uma linha só quando
    /// a leitura passa a falhar ou volta.
    fn links_read(&mut self, result: Result<Value, Failure>) -> Option<String> {
        match result.map_err(|error| failure_text(&error)).and_then(parse_links) {
            Ok(links) => {
                let line = self.links_failing.then(|| "connect: connect_links_recovered".to_owned());
                (self.links, self.links_failing) = (links, false);
                line
            }
            Err(error) => {
                let line = (!self.links_failing).then(|| format!("connect: connect_links_unreadable: {error}"));
                self.links_failing = true;
                line
            }
        }
    }
}

pub(super) enum ConnectReply {
    Loaded(u64, Result<Value, Failure>),
    Machines(u64, Result<Value, Failure>),
    Links(Result<Value, Failure>),
    LinkStarted(Result<Value, Failure>),
    Saved(Result<Value, Failure>),
    Devices(u64, Result<Value, Failure>),
    Answered(Result<Value, Failure>),
    LocalDevices(u64, Result<Value, Failure>),
    LocalAnswered(Result<Value, Failure>),
    /// "Link de fora" de uma porta da aba Contexto: (servidor, porta).
    PortLink(String, u16, Result<Value, Failure>),
    PreviewClosed(Result<Value, Failure>),
    PreviewState(Result<Value, Failure>),
    Email(u64, Result<Value, Failure>),
    /// O código saiu para o e-mail: devolve o e-mail e a senha do pedido, para o Reenviar.
    EmailSent(Result<(String, String), String>),
    EmailConfirmed(Result<(), String>),
    /// "Tirar os sem uso há 30 dias": quantos saíram, de quantos, e o primeiro erro.
    Pruned { removed: usize, total: usize, failure: Option<Failure> },
    MachineRemoved(String, Result<Value, Failure>),
    Approval(u64, Result<Value, Failure>),
    ApprovalSaved(Result<Value, Failure>),
    /// A página do Google a abrir, e o fim do vínculo.
    GoogleOpen(u64, String),
    GoogleLinked(u64, Result<GoogleLink, String>),
    GoogleUnlinked(Result<Value, Failure>),
}

/// A prévia do Connect para `port` da máquina de `api`; abrir outra fecha a anterior.
pub(super) async fn request_preview(api: &Api, port: u16) -> Result<Value, Failure> {
    // A primeira prévia reinicia o `frpc` e o Caddy e espera o site abrir de fora: prazo longo.
    let body = json!({"port": port});
    let result = api.server_send(reqwest::Method::POST, &["connect", "preview"], Some(body.clone()), 90).await;
    // Quem pede pelo próprio Connect perde a conexão na troca dos filhos.
    if result.as_ref().is_err_and(|error| error.status.is_none()) {
        tokio::time::sleep(Duration::from_secs(10)).await;
        return api.server_send(reqwest::Method::POST, &["connect", "preview"], Some(body), 90).await;
    }
    result
}

/// Pede ao servidor conectado o bilhete da conta e entra na máquina com ele. `server`: o nome dele, para a falha.
pub(super) async fn enter_machine(api: &Api, machine: &ConnectMachine, server: &str, waiting: impl FnOnce() + Send)
    -> Result<(MachineEntry, Option<String>), EnterFailure> {
    let secret = EntrySecret::new().map_err(|error| EnterFailure::of_client(&error, super::sign_in::failure_text(&error, false)))?;
    let name = super::sign_in::device_name();
    let body = json!({"device_name": name, "verifier": secret.verifier()});
    let ticket = api.server_send(reqwest::Method::POST, &["connect", "machines", &machine.machine_id, "ticket"], Some(body), 20).await
        .map_err(|error| EnterFailure::of_server(&error,
            if api::route_missing(&error) { tr("connect_computer_server_old").replace("{name}", server) } else { failure_text(&error) }))?;
    let client = super::sign_in::new_client().map_err(|text| EnterFailure { text, retry: true, dropped: true })?;
    // 401 aqui é a máquina recusando o bilhete, não a senha da conta, que ninguém digitou.
    let entry = client.enter_with_ticket(machine, &name, None, &secret, &ticket, waiting).await.map_err(|error| EnterFailure::of_client(&error,
        if error.status() == Some(401) { tr_shared("connect_error_refused", &[]) } else { super::sign_in::failure_text(&error, false) }))?;
    Ok(super::sign_in::entered(entry).await)
}

impl Hangar {
    pub(super) fn connect_send_later(&self) -> impl Fn(ConnectReply) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static {
        let (tx, connection) = (self.tx.clone(), self.connection);
        move |reply| {
            let tx = tx.clone();
            Box::pin(async move { let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Connect(reply) }).await; })
        }
    }

    /// Senha e código digitados não ficam fora da página, nem a senha guardada para o Reenviar; o resto do formulário e o
    /// passo do e-mail voltam.
    pub(super) fn connect_page_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut secrets = Vec::new();
        if let Some(form) = &self.connect.form { secrets.push(form.password.clone()); }
        if let Some(step) = self.connect.email_step.as_mut() {
            secrets.extend([step.password.clone(), step.code.clone()]);
            if let Some((_, password)) = step.sent.as_mut() { password.clear(); }
            if step.busy { step.left_while_busy = true; }
        }
        // Criar conta em voo: a etapa do código nasceria com a senha para o Reenviar.
        if let Some((_, _, password)) = self.connect.signup.as_mut() { password.clear(); }
        for input in secrets { input.update(cx, |input, cx| input.set_value("", window, cx)); }
        // Com o e-mail já provado a ligação termina mesmo com a página fechada.
        if !self.sign_in.proven() { self.sign_in_leave(LinkPlace::Page, window, cx); }
        self.connect.leave_google();
    }

    /// Conexão nova: um "Ligar" em voo da anterior deixaria a página travada, e o formulário dela montado.
    pub(super) fn connect_reset(&mut self) { self.connect = Connect::default(); }

    pub(super) fn connect_opened(&mut self, cx: &mut Context<Self>) {
        self.load_connect(cx);
        self.load_connect_devices(cx);
        self.load_local_devices(cx);
        self.load_connect_preview();
        self.load_account_machines(cx);
        self.load_peer_links();
        self.load_connect_email(cx);
        self.load_approval(cx);
        self.connect.reminders.get_or_insert_with(read_reminders);
    }

    /// A conta mudou por fora da página (computador que entrou, aparelho negado): com ela aberta, as listas são relidas.
    pub(super) fn connect_account_changed(&mut self, cx: &mut Context<Self>) {
        if self.settings != Some(Page::Connect) { return; }
        self.load_account_machines(cx);
        self.load_connect_devices(cx);
        self.load_peer_links();
    }

    fn load_approval(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.connect.approval.start();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Approval(seq, api.server_read(&["connect", "account-settings"], &[], 15).await)).await });
        cx.notify();
    }

    fn save_approval(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.connect.approval_saving { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.approval_saving, self.connect.approval_error) = (true, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            let body = json!({"require_approval": on});
            done(ConnectReply::ApprovalSaved(api.server_send(reqwest::Method::PUT, &["connect", "account-settings"], Some(body), 15).await)).await
        });
        cx.notify();
    }

    fn link_google(&mut self, cx: &mut Context<Self>) {
        if self.connect.google.is_some() || self.connect.google_unlinking { return; }
        let (Some(api), Some(host)) = (self.api.clone(), self.connect.status.ok().and_then(|status| status.host.clone())) else { return };
        self.connect.google_seq += 1;
        self.connect.google_error = None;
        let seq = self.connect.google_seq;
        let (opened, done) = (self.connect_send_later(), self.connect_send_later());
        self.connect.google = Some(LoginPort(self.runtime.spawn(async move {
            let result = super::google_login::link(&api, &host, move |url| { tokio::spawn(opened(ConnectReply::GoogleOpen(seq, url))); }).await;
            done(ConnectReply::GoogleLinked(seq, result)).await
        })));
        cx.notify();
    }

    /// O fim do vínculo pode já ter saído: os ajustes dizem se ele valeu.
    fn cancel_google(&mut self, cx: &mut Context<Self>) {
        self.connect.leave_google();
        self.load_approval(cx);
    }

    fn unlink_google(&mut self, cx: &mut Context<Self>) {
        if self.connect.google.is_some() || self.connect.google_unlinking { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.google_unlinking, self.connect.google_error) = (true, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            done(ConnectReply::GoogleUnlinked(api.server_send(reqwest::Method::DELETE, &["connect", "account-google"], None, 15).await)).await
        });
        cx.notify();
    }

    /// Pergunta ao serviço: só ao abrir a página e depois de mudar o e-mail, nunca na rodada.
    fn load_connect_email(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.connect.email.start();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Email(seq, api.server_read(&["connect", "email"], &[], 15).await)).await });
        cx.notify();
    }

    fn email_step_open(&mut self, account: String, window: &mut Window, cx: &mut Context<Self>) {
        self.connect.email_step = Some(EmailStep::new(account, None, Self::email_step_enter, window, cx));
        cx.notify();
    }

    fn close_email_step(&mut self, cx: &mut Context<Self>) {
        self.connect.email_step = None;
        cx.notify();
    }

    fn email_step_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.connect.email_step.as_ref().map(EmailStep::waits_code) {
            Some(false) => self.email_step_send(window, cx),
            Some(true) => self.email_step_confirm(cx),
            None => {}
        }
    }

    /// Enviar e reenviar o código.
    fn email_step_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let done = self.connect_send_later();
        let Some(step) = &mut self.connect.email_step else { return };
        let Some((account, email, password)) = step.begin_send(window, cx) else { return cx.notify() };
        self.runtime.spawn(async move { done(ConnectReply::EmailSent(send_email_code(account, email, password).await)).await });
        cx.notify();
    }

    fn email_step_confirm(&mut self, cx: &mut Context<Self>) {
        let done = self.connect_send_later();
        let Some(step) = &mut self.connect.email_step else { return };
        let Some((account, code)) = step.begin_confirm(cx) else { return };
        self.runtime.spawn(async move { done(ConnectReply::EmailConfirmed(confirm_email_code(account, code).await)).await });
        cx.notify();
    }

    /// "Depois" no aviso: some por uma semana, nesta conta e neste computador.
    fn postpone_email_reminder(&mut self, account: String, cx: &mut Context<Self>) {
        let reminders = self.connect.reminders.get_or_insert_with(read_reminders);
        reminders.insert(account, super::side::now_seconds() as u64);
        let copy = reminders.clone();
        self.runtime.spawn_blocking(move || if let Err(error) = write_reminders(&copy) {
            crate::log_line(&format!("connect: o adiamento do aviso de e-mail não foi guardado codigo={:?}", error.kind()));
        });
        cx.notify();
    }

    fn load_account_machines(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.connect.machines.start();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Machines(seq, api.server_read(&["connect", "machines"], &[], 15).await)).await });
        cx.notify();
    }

    fn load_peer_links(&self) {
        let Some(api) = self.api.clone() else { return };
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Links(api.server_read(&["connect", "peers"], &[], 10).await)).await });
    }

    /// "Adicionar" e "Tentar de novo": este app entra na máquina com credencial própria.
    fn add_account_machine(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(source), Some(list)) = (self.page_source(), self.connect.machines.ok()) else { return };
        let Some(target) = list.machines.iter().find(|machine| machine.machine_id == id).map(AccountMachine::target) else { return };
        (self.connect.link_error, self.connect.remove_error) = (None, None);
        self.add_by_hand(target, Some(source), window, cx);
    }

    /// A lista da página é a da conta do servidor conectado: quem falta entra por ele.
    fn page_source(&self) -> Option<AccountSource> {
        Some(AccountSource::Server { api: self.api.clone()?, label: self.connect.machines.ok()?.this.machine_id.clone() })
    }

    /// Já no app, só a ligação entre os dois computadores, que falhou, é refeita.
    fn relink_account_machine(&mut self, id: String, cx: &mut Context<Self>) {
        if self.connect.linking.is_some() { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.linking, self.connect.link_error, self.connect.remove_error) = (Some(id.clone()), None, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            done(ConnectReply::LinkStarted(api.server_send(reqwest::Method::POST, &["connect", "peers", &id, "link"], None, 15).await)).await
        });
        cx.notify();
    }

    /// "Tirar deste app": sai só daqui e não volta sozinho; na conta ele continua.
    fn take_from_app(&mut self, host: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries_at(&[host.to_owned()]);
        self.forget_entries(&entries, window, cx);
        cx.notify();
    }

    /// Quem falta entra pelo servidor da página. Antes de saber se a conta o liberou ninguém entra: a recusa só sairia no toque.
    fn add_page_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connect.blocked || self.connect.devices.value.is_none() { return; }
        let Some(source) = self.page_source() else { return };
        let machines: Vec<ConnectMachine> = self.connect.machines.ok().into_iter().flat_map(|list| list.machines.iter().map(AccountMachine::target)).collect();
        self.add_missing(&source, &machines, window, cx);
    }

    fn load_connect_preview(&self) {
        let Some(api) = self.api.clone() else { return };
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::PreviewState(api.server_read(&["connect", "preview"], &[], 10).await)).await });
    }

    fn load_connect(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.connect.status.start();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Loaded(seq, read_status(&api).await)).await });
        cx.notify();
    }

    fn load_connect_devices(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.connect.devices.start();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Devices(seq, read_account_devices(&api).await)).await });
        cx.notify();
    }

    fn load_local_devices(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.connect.local.start();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::LocalDevices(seq, api.server_read(&["connect", "devices"], &[], 10).await)).await });
        cx.notify();
    }

    /// Aprovar aqui dá acesso de dono a esta máquina: pede confirmação, como Tirar acesso.
    fn confirm_local_approve(&mut self, device: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let machine = self.vault_machine_label(&self.active_key(), cx);
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("connect_local_approve_title").replace("{name}", &name),
            tr("connect_local_approve_body").replace("{machine}", &machine), tr_shared("connect_device_approve", &[]), ButtonVariant::Primary,
            move |_, cx| {
                let _ = this.update(cx, |this, cx| this.answer_local_device(device.clone(), true, cx));
                true
            });
    }

    fn confirm_local_revoke(&mut self, device: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let machine = self.vault_machine_label(&self.active_key(), cx);
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr_shared("connect_device_revoke_title", &[("name", &name)]),
            tr("connect_local_revoke_body").replace("{machine}", &machine), tr_shared("connect_device_revoke", &[]), ButtonVariant::Danger,
            move |_, cx| {
                let _ = this.update(cx, |this, cx| this.answer_local_device(device.clone(), false, cx));
                true
            });
    }

    /// `approve` aprova o pendente; sem ele, a máquina o apaga: é o Recusar do pendente e o Tirar acesso do aprovado.
    fn answer_local_device(&mut self, device: String, approve: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.connect.local_answering.is_some() || self.connect.pruning { return; }
        (self.connect.local_answering, self.connect.local_error) = (Some(device.clone()), None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            let result = if approve { api.server_send(reqwest::Method::POST, &["connect", "devices", &device, "approve"], None, 15).await }
                else { api.server_send(reqwest::Method::DELETE, &["connect", "devices", &device], None, 15).await };
            done(ConnectReply::LocalAnswered(result)).await
        });
        cx.notify();
    }

    fn confirm_prune(&mut self, devices: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let count = devices.len().to_string();
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("connect_local_prune_title").replace("{n}", &count), tr("connect_local_prune_body"),
            tr("connect_local_prune").replace("{n}", &count), ButtonVariant::Danger, move |_, cx| {
                let _ = this.update(cx, |this, cx| this.prune_local(devices.clone(), cx));
                true
            });
    }

    /// Um DELETE por vez, até o fim: a que falha não impede as outras, e a tela diz quantas saíram.
    fn prune_local(&mut self, devices: Vec<String>, cx: &mut Context<Self>) {
        if devices.is_empty() || self.connect.pruning || self.connect.local_answering.is_some() { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.pruning, self.connect.prune_note, self.connect.local_error) = (true, None, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            let (total, mut removed, mut failure) = (devices.len(), 0, None);
            for device in &devices {
                match api.server_send(reqwest::Method::DELETE, &["connect", "devices", device], None, 15).await {
                    Ok(_) => removed += 1,
                    Err(error) => { failure.get_or_insert(error); }
                }
            }
            done(ConnectReply::Pruned { removed, total, failure }).await
        });
        cx.notify();
    }

    fn confirm_remove_machine(&mut self, machine: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("connect_computer_remove_title").replace("{name}", &name), tr("connect_computer_remove_body"),
            tr("connect_computer_remove"), ButtonVariant::Danger, move |_, cx| {
                let _ = this.update(cx, |this, cx| this.remove_machine(machine.clone(), cx));
                true
            });
    }

    /// Tira o computador da conta; o servidor também o apaga dos peers deste.
    fn remove_machine(&mut self, machine: String, cx: &mut Context<Self>) {
        if self.connect.removing.is_some() { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.removing, self.connect.remove_error) = (Some(machine.clone()), None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            let result = api.server_send(reqwest::Method::DELETE, &["connect", "machines", &machine], None, 15).await;
            done(ConnectReply::MachineRemoved(machine, result)).await
        });
        cx.notify();
    }

    fn submit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connect.saving { return; }
        let Some(form) = &self.connect.form else { return };
        let create_account = self.connect.shown_entry() == Entry::Create;
        let request = match form.take_request(create_account, window, cx) {
            Ok(request) => request,
            Err(error) => {
                self.connect.error = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(api) = self.api.clone() else { return };
        (self.connect.saving, self.connect.error) = (true, None);
        self.connect.signup = request.signup();
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Saved(request.send(api).await)).await });
        cx.notify();
    }

    /// O servidor entra na conta pela sessão do app, e o caminho até ele não a mostra à rede; senão, só a senha.
    fn takes_session(&self) -> bool {
        self.connect.status.ok().is_some_and(|status| status.link_session) && self.api.as_ref().is_some_and(|api| api.sends_privately(&LINK_PATH))
    }

    /// O e-mail foi provado na página: o servidor a ligar, com as etapas já na tela.
    pub(super) fn connect_link_started(&mut self) -> Option<Api> {
        let api = self.api.clone().filter(|_| !self.connect.saving)?;
        (self.connect.saving, self.connect.by_session, self.connect.entry, self.connect.error) = (true, true, None, None);
        Some(api)
    }

    /// O formulário de conta e senha no lugar da entrada; `error` diz por que ele abriu.
    pub(super) fn connect_by_password(&mut self, error: Option<String>) { (self.connect.entry, self.connect.error) = (Some(Entry::Login), error); }

    fn confirm_unlink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("connect_off_title"), tr("connect_off_body"), tr("connect_off"), ButtonVariant::Danger, move |_, cx| {
            let _ = this.update(cx, |this, cx| this.unlink_connect(cx));
            true
        });
    }

    fn unlink_connect(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.connect.saving { return; }
        (self.connect.saving, self.connect.error) = (true, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Saved(api.server_send(reqwest::Method::DELETE, &["connect"], None, 30).await)).await });
        cx.notify();
    }

    fn retry_connect(&mut self, cx: &mut Context<Self>) {
        if self.connect.saving { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.saving, self.connect.error) = (true, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Saved(retry_link(&api).await)).await });
        cx.notify();
    }

    fn stop_preview(&mut self, cx: &mut Context<Self>) {
        if self.connect.preview_busy { return; }
        let Some(api) = self.api.clone() else { return };
        (self.connect.preview_busy, self.connect.preview_error) = (true, None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            done(ConnectReply::PreviewClosed(api.server_send(reqwest::Method::DELETE, &["connect", "preview"], None, 15).await)).await
        });
        cx.notify();
    }

    /// Liberar vale para todas as máquinas da conta: pede confirmação, como Tirar acesso.
    fn confirm_release(&mut self, device: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr_shared("connect_account_device_release_title", &[("name", &name)]),
            tr_shared("connect_account_device_release_body", &[]), tr_shared("connect_account_device_release", &[]), ButtonVariant::Primary,
            move |_, cx| {
                let _ = this.update(cx, |this, cx| this.answer_device(device.clone(), true, cx));
                true
            });
    }

    fn confirm_revoke(&mut self, device: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr_shared("connect_device_revoke_title", &[("name", &name)]), tr_shared("connect_account_device_revoke_body", &[]),
            tr_shared("connect_device_revoke", &[]), ButtonVariant::Danger, move |_, cx| {
                let _ = this.update(cx, |this, cx| this.answer_device(device.clone(), false, cx));
                true
            });
    }

    fn confirm_revoke_tests(&mut self, devices: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let count = devices.len().to_string();
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, tr("connect_tests_revoke_title").replace("{n}", &count), tr("connect_tests_revoke_body"),
            tr("connect_tests_revoke").replace("{n}", &count), ButtonVariant::Danger, move |_, cx| {
                let _ = this.update(cx, |this, cx| this.revoke_tests(devices.clone(), cx));
                true
            });
    }

    /// Um DELETE por vez, até o fim: o que falha não impede os outros, e o primeiro erro aparece na seção.
    fn revoke_tests(&mut self, devices: Vec<String>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.connect.answering.is_some() { return; }
        (self.connect.answering, self.connect.device_error) = (Some(TESTS_ROW.to_owned()), None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move {
            let mut result = Ok(Value::Null);
            for device in &devices {
                if let Err(error) = api.server_send(reqwest::Method::DELETE, &["connect", "account-devices", device], None, 15).await {
                    if result.is_ok() { result = Err(error); }
                }
            }
            done(ConnectReply::Answered(result)).await
        });
        cx.notify();
    }

    /// `release` libera o pendente; sem ele, a conta revoga: é o Recusar do pendente e o Tirar acesso do liberado.
    fn answer_device(&mut self, device: String, release: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.connect.answering.is_some() { return; }
        (self.connect.answering, self.connect.device_error) = (Some(device.clone()), None);
        let done = self.connect_send_later();
        self.runtime.spawn(async move { done(ConnectReply::Answered(answer_account_device(&api, &device, release).await)).await });
        cx.notify();
    }

    pub(super) fn receive_connect(&mut self, reply: ConnectReply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            ConnectReply::Loaded(seq, result) => {
                let result = result.map_err(|error| failure_text(&error)).and_then(parse_status);
                let ready = |value: &Option<Result<Status, String>>| matches!(value, Some(Ok(status)) if matches!(phase(status), Phase::Ready));
                let was_ready = ready(&self.connect.status.value);
                if !self.connect.status.finish(seq, result) { return; }
                // O servidor foi para outra conta por fora: o Google e os ajustes na tela eram da anterior.
                let now = self.connect.account();
                // Leitura que falhou não diz nada da conta.
                if self.connect.status.ok().is_some() && self.connect.known_account != now {
                    if self.connect.known_account.is_some() {
                        self.connect.leave_google();
                        self.connect.google_unlinking = false;
                        self.connect.approval.reset();
                    }
                    // Ao abrir a página a leitura já está em voo.
                    if now.is_some() && self.settings == Some(Page::Connect) && !self.connect.approval.loading { self.load_approval(cx); }
                    self.connect.known_account = now;
                }
                // Só a passagem para pronto reabre a consulta: reler o mesmo estado não desfaz a espera da máquina recusada.
                if !was_ready && ready(&self.connect.status.value) { self.wake_company_inbox(); }
            }
            ConnectReply::Saved(result) => {
                let created = account_created(&result);
                let signup = self.connect.signup.take();
                let creating = signup.is_some();
                if let Some((account, email, password)) = signup.filter(|_| created) {
                    self.connect.email_step = Some(EmailStep::new(account, Some((email, password)), Self::email_step_enter, window, cx));
                }
                match self.connect.saved(result, creating) {
                    Some(Phase::Unlinked) => {}
                    Some(_) => { self.wake_company_inbox(); self.load_account_machines(cx); }
                    // O envio pode ter estourado o prazo com o servidor já ligado: relê em vez de supor.
                    None => { self.load_connect(cx); self.load_account_machines(cx); }
                }
                self.load_connect_email(cx);
                self.load_approval(cx);
                self.load_connect_devices(cx);
                self.load_local_devices(cx);
            }
            ConnectReply::Machines(seq, result) => {
                let result = result.map_err(|error| failure_text(&error)).and_then(parse_account);
                if !self.connect.machines_read(seq, result) { return; }
                self.add_page_missing(window, cx);
            }
            ConnectReply::Approval(seq, result) => if !self.connect.approval.finish(seq, settings_read(result)) { return; },
            ConnectReply::ApprovalSaved(result) => {
                self.connect.approval_saving = false;
                match settings_read(result) {
                    Ok(settings) => self.connect.approval.set(Ok(settings)),
                    Err(error) => self.connect.approval_error = Some(error),
                }
            }
            ConnectReply::GoogleOpen(seq, url) => if self.connect.google_waits(seq) { cx.open_url(&url); },
            ConnectReply::GoogleLinked(seq, result) => {
                let failed = result.is_err();
                if !self.connect.google_answered(seq, result) { return; }
                window.activate_window();
                // A resposta pode ter se perdido com o vínculo já feito.
                if failed { self.load_approval(cx); }
            }
            ConnectReply::GoogleUnlinked(result) => {
                // Desmarcado antes da resposta: ela é da conta de que o servidor saiu.
                if !std::mem::take(&mut self.connect.google_unlinking) { return; }
                match result.map_err(|error| failure_text(&error)).and_then(|value| serde_json::from_value(value).map_err(|_| tr("invalid_response"))) {
                    Ok(settings) => { self.connect.google_linked_at = None; self.connect.approval.set(Ok(Some(settings))); }
                    Err(error) => { self.connect.google_error = Some(error); self.load_approval(cx); }
                }
            }
            ConnectReply::Links(result) => if let Some(line) = self.connect.links_read(result) { crate::log_line(&line); },
            ConnectReply::LinkStarted(result) => {
                self.connect.linking = None;
                self.connect.link_error = result.err().map(|error| failure_text(&error));
                self.load_peer_links();
            }
            ConnectReply::Devices(seq, result) => {
                // Queda não é liberação: só a lista lida solta.
                let blocked = result.as_ref().is_err_and(|error| account_blocked(error) || self.connect.blocked);
                let result = result.map_err(|error| failure_text(&error)).and_then(parse_devices);
                if !self.connect.devices.finish(seq, result) { return; }
                if std::mem::replace(&mut self.connect.blocked, blocked) && !blocked { self.account.forget_failures(); }
                self.add_page_missing(window, cx);
            }
            ConnectReply::Answered(result) => {
                let device = self.connect.answering.take().unwrap_or_default();
                self.connect.device_error = result.err().map(|error| (device, failure_text(&error)));
                self.load_connect_devices(cx);
            }
            ConnectReply::LocalDevices(seq, result) => {
                let result = result.map_err(|error| failure_text(&error)).and_then(parse_local_devices);
                if !self.connect.local.finish(seq, result) { return; }
            }
            ConnectReply::LocalAnswered(result) => {
                let device = self.connect.local_answering.take().unwrap_or_default();
                self.connect.local_error = result.err().map(|error| (device, failure_text(&error)));
                self.load_local_devices(cx);
            }
            ConnectReply::PortLink(server, port, result) => {
                self.port_link_done(server, port, result.map_err(|error| failure_text(&error)).and_then(parse_preview));
                self.load_connect_preview();
            }
            ConnectReply::PreviewClosed(result) => {
                self.connect.preview_busy = false;
                match result {
                    Ok(_) => if let Some(server) = self.api.as_ref().map(Api::identity) { self.port_link_closed(&server); },
                    Err(error) => self.connect.preview_error = Some(failure_text(&error)),
                }
                self.load_connect_preview();
            }
            // Leitura que falha guarda a última prévia vista: o Parar continua alcançável.
            ConnectReply::PreviewState(result) => match result {
                Ok(value) => {
                    self.connect.preview_open = open_preview_port(&value).map(|port| (port, value["preview"]["expires_at"].as_u64()));
                    self.connect.preview_read_error = None;
                }
                Err(error) => {
                    let text = failure_text(&error);
                    crate::log_line(&format!("connect: leitura da prévia falhou: {text}"));
                    self.connect.preview_read_error = Some(text);
                }
            },
            ConnectReply::Pruned { removed, total, failure } => {
                self.connect.pruning = false;
                let summary = tr("connect_local_pruned").replace("{n}", &removed.to_string()).replace("{total}", &total.to_string());
                self.connect.prune_note = Some((summary, failure.map(|error| failure_text(&error))));
                self.load_local_devices(cx);
            }
            ConnectReply::MachineRemoved(machine, result) => {
                self.connect.removing = None;
                // O nome sai da lista de antes da releitura: depois dela o computador pode já não estar lá.
                let name = self.connect.machines.ok().and_then(|list| list.machines.iter().find(|m| m.machine_id == machine))
                    .map_or_else(|| machine.clone(), |m| m.name.clone());
                self.connect.remove_error = result.err().map(|error| { let text = remove_failure_text(&error, &name); (machine, text) });
                self.load_account_machines(cx);
                self.load_peer_links();
            }
            ConnectReply::Email(seq, result) => {
                if !self.connect.email.finish(seq, email_read(result)) { return; }
            }
            ConnectReply::EmailSent(result) => {
                let away = self.settings != Some(Page::Connect);
                if let Some(step) = &mut self.connect.email_step { step.sent_reply(result, away, window, cx); }
                self.load_connect_email(cx);
            }
            ConnectReply::EmailConfirmed(result) => {
                match result {
                    Ok(()) => {
                        self.connect.email_step = None;
                        // O e-mail novo pode desfazer o vínculo do Google do antigo.
                        self.load_approval(cx);
                        window.push_notification(Notification::success(tr_shared("connect_email_confirmed", &[])), cx);
                    }
                    Err(error) => if let Some(step) = &mut self.connect.email_step { step.refused(error); },
                }
                self.load_connect_email(cx);
            }
        }
        if self.connect.form.is_none() && self.settings == Some(Page::Connect) {
            let name = machine_label(&self.active_machine_name(cx));
            self.connect.form = Some(LinkForm::new(name, Self::submit_link, window, cx));
        }
        cx.notify();
    }

    /// O nome novo vale já, sem esperar a próxima leitura; vazio, o servidor ficou sem nome.
    pub(super) fn active_machine_renamed(&mut self, id: &str) {
        let key = self.active_key();
        if servers::is_this_computer(&key) && let Some(this) = &mut self.account.this { this.id = Some(id.to_owned()).filter(|id| !id.is_empty()); }
        self.forget_identity(&key);
    }

    /// O nome do servidor conectado no Hangar; ainda não lido, o que o app mostra.
    fn active_machine_name(&self, cx: &App) -> String {
        let key = self.active_key();
        self.account.this.as_ref().filter(|_| servers::is_this_computer(&key)).and_then(|this| this.id.as_deref())
            .or_else(|| self.machine_ident(&key)).map_or_else(|| self.vault_machine_label(&key, cx), str::to_owned)
    }

    /// Só com a página aberta: ligado e subindo vira pronto, e o aparelho que pede liberação aparece, sem ninguém clicar.
    pub(super) fn connect_tick(&mut self, cx: &mut Context<Self>) {
        if self.settings != Some(Page::Connect) { return; }
        self.connect.ticks = self.connect.ticks.wrapping_add(1);
        if self.connect.ticks % FULL_EVERY != 0 {
            // Uma leitura por vez: servidor lento não acumula pedidos.
            if self.connect.polls_fast() && !self.connect.status.loading { self.load_connect(cx); }
            return;
        }
        self.load_connect(cx);
        // Com um envio em voo só o estado, que traz o passo da ligação.
        if !self.connect.saving {
            self.load_connect_devices(cx);
            self.load_local_devices(cx);
            self.load_connect_preview();
            // A lista da conta pergunta ao serviço: a cada rodada só quando um pedido de ligar está andando.
            if self.connect.linking_in_progress() { self.load_account_machines(cx); }
            self.load_peer_links();
            if self.connect.email_unread() { self.load_connect_email(cx); }
            self.connect.reminders.get_or_insert_with(read_reminders);
        }
    }

    /// Faixa do pedido esperando: Recusar e Liberar, com a cidade, quando pediu e o código que o aparelho mostra. Pedido da
    /// conta ou só desta máquina.
    fn render_request(&self, request: Request<'_>, now: f64, cx: &mut Context<Self>) -> AnyElement {
        let (id, name, local) = match request {
            Request::Account(device) => (device.device_id.clone(), device.name.clone(), false),
            Request::Local(device) => (device.device_id.clone(), device.name.clone(), true),
        };
        let (busy, blocked, error) = if local {
            (self.connect.local_answering.as_deref() == Some(id.as_str()), self.connect.local_answering.is_some() || self.connect.pruning,
                error_of(&self.connect.local_error, &id))
        } else {
            (self.connect.answering.as_deref() == Some(id.as_str()), self.connect.answering.is_some(), error_of(&self.connect.device_error, &id))
        };
        let button = |action: &str| Button::new(SharedString::from(format!("connect-request-{action}-{id}"))).small().flex_shrink_0().disabled(blocked);
        let (deny, release, release_name) = (id.clone(), id.clone(), name.clone());
        let actions = div().flex().items_center().gap_2()
            .child(button("deny").outline().label(tr_shared("connect_device_deny", &[]))
                .on_click(cx.listener(move |this, _, _, cx| if local { this.answer_local_device(deny.clone(), false, cx) } else { this.answer_device(deny.clone(), false, cx) })))
            .child(button("release").primary().label(tr_shared("connect_account_device_release", &[])).loading(busy)
                .on_click(cx.listener(move |this, _, window, cx| if local { this.confirm_local_approve(release.clone(), release_name.clone(), window, cx) }
                    else { this.confirm_release(release.clone(), release_name.clone(), window, cx) })));
        match request {
            Request::Account(device) => account_request_strip(device, now, error, actions),
            Request::Local(device) => request_strip(&id, &name,
                request_legend(None, device.created_at.map(|at| at as f64), device.install_code.as_deref(), now), false, error, actions),
        }
    }

    /// "Pedidos de acesso": os da conta e os só desta máquina, antes das listas. Sem pedido, a seção não aparece.
    fn render_requests(&self, cx: &mut Context<Self>) -> Option<Div> {
        let account = self.connect.devices.ok().map(|devices| account_groups(devices).requests).unwrap_or_default().into_iter().map(Request::Account);
        let local = self.connect.local.ok().into_iter().flatten().filter(|device| device.status == LocalStatus::Pending).map(Request::Local);
        let requests: Vec<Request<'_>> = account.chain(local).collect();
        if requests.is_empty() { return None; }
        let now = super::side::now_seconds();
        let head = section_head(IconName::UserPlus, counted(tr("connect_requests_title"), Some(requests.len().to_string())), None, None, px(0.));
        Some(div().flex().flex_col().gap_3().child(head).children(requests.into_iter().map(|request| self.render_request(request, now, cx))))
    }

    /// Celular liberado na conta, com Tirar acesso.
    fn render_phone_row(&self, device: &Device, first: bool, now: f64, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.connect.answering.as_deref() == Some(device.device_id.as_str());
        let (id, name) = (device.device_id.clone(), device.name.clone());
        let right = revoke_button(SharedString::from(format!("connect-revoke-{}", device.device_id)), tr_shared("connect_device_revoke", &[])).loading(busy).disabled(self.connect.answering.is_some())
            .on_click(cx.listener(move |this, _, window, cx| this.confirm_revoke(id.clone(), name.clone(), window, cx))).into_any_element();
        let look = RowLook { id: device.device_id.clone(), name: device.name.clone(), badge: None, legend: phone_legend(device, now), error: None };
        account_row(look, Some(right), first).into_any_element()
    }

    /// Os emuladores e simuladores numa linha só, com "Tirar os N". Um só leva o nome dele e o Tirar acesso de sempre.
    fn render_tests_row(&self, tests: &[&Device], first: bool, now: f64, cx: &mut Context<Self>) -> AnyElement {
        let count = tests.len();
        let ids: Vec<String> = tests.iter().map(|device| device.device_id.clone()).collect();
        let single = tests.first().filter(|_| count == 1).map(|device| device.name.clone());
        let busy = self.connect.answering.as_ref().is_some_and(|id| id == TESTS_ROW || ids.contains(id));
        let name = single.clone().unwrap_or_else(|| tr("connect_tests_name"));
        let right = revoke_button("connect-revoke-tests", tests_revoke_label(count)).loading(busy)
            .disabled(self.connect.answering.is_some())
            .on_click(cx.listener(move |this, _, window, cx| match &single {
                Some(name) => this.confirm_revoke(ids[0].clone(), name.clone(), window, cx),
                None => this.confirm_revoke_tests(ids.clone(), window, cx),
            })).into_any_element();
        let look = RowLook { id: "tests".to_owned(), name, badge: Some(tests_badge(count)), legend: tests_legend(tests, now), error: None };
        account_row(look, Some(right), first).into_any_element()
    }

    /// "Celulares com acesso" e, recolhidos embaixo, os acessos que valem só aqui.
    fn render_phones(&self, cx: &mut Context<Self>) -> Div {
        let pending = |id: &str| self.connect.devices.ok().is_some_and(|devices| devices.iter().any(|d| d.device_id == id && d.status == DeviceStatus::Pending));
        let count = self.connect.devices.ok().map(|devices| { let groups = account_groups(devices); groups.phones.len() + groups.tests.len() });
        let section = div().flex().flex_col().gap_3()
            .child(phones_head(count))
            .children(self.connect.device_error.as_ref().filter(|(id, _)| !pending(id.as_str())).map(|(_, error)| settings_alert_banner(theme::Alert::Danger, error.clone())
                .id("connect-device-error").role(Role::Alert)));
        let empty = || div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("connect_phones_empty"));
        let list = match device_view(&self.connect.devices) {
            DeviceView::Loading => div().text_sm().text_color(theme::muted()).child(tr("loading")),
            DeviceView::Failed(error) => div().flex().flex_col().gap_2()
                .child(settings_alert_banner(theme::Alert::Danger, error.to_owned()).id("connect-devices-error").role(Role::Alert))
                .child(div().child(Button::new("connect-devices-retry").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_connect_devices(cx))))),
            DeviceView::Empty => empty(),
            DeviceView::Loaded(devices) => {
                let groups = account_groups(devices);
                if groups.phones.is_empty() && groups.tests.is_empty() {
                    empty()
                } else {
                    let now = super::side::now_seconds();
                    let mut rows: Vec<AnyElement> = groups.phones.iter().enumerate().map(|(at, device)| self.render_phone_row(device, at == 0, now, cx)).collect();
                    if !groups.tests.is_empty() { rows.push(self.render_tests_row(&groups.tests, groups.phones.is_empty(), now, cx)); }
                    popup::anchor(settings_box().relative().children(rows), crate::tour::anchors::CONNECT_PHONES)
                }
            }
        };
        section.child(list).child(self.render_local_access(cx))
    }

    /// Credencial só desta máquina: Tirar, com quando foi usada. A entregue a outro computador diz isso na legenda.
    fn render_local_row(&self, device: &LocalDevice, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let used = device.last_seen.map_or_else(|| tr("connect_local_never_used"),
            |at| tr("connect_local_used").replace("{when}", &super::side::ago(super::side::now_seconds() - at as f64)));
        let mut legend = Legend::new();
        legend.extend(device.peer.is_some().then(|| said(tr("connect_local_peer_caption"))));
        legend.push(said(used));
        let busy = self.connect.local_answering.as_deref() == Some(device.device_id.as_str());
        let blocked = self.connect.local_answering.is_some() || self.connect.pruning;
        let (id, name) = (device.device_id.clone(), device.name.clone());
        let right = Button::new(SharedString::from(format!("connect-local-revoke-{}", device.device_id))).small().flex_shrink_0().outline()
            .label(tr("connect_local_remove")).loading(busy).disabled(blocked)
            .on_click(cx.listener(move |this, _, window, cx| this.confirm_local_revoke(id.clone(), name.clone(), window, cx))).into_any_element();
        let look = RowLook { id: format!("local-{}", device.device_id), name: device.name.clone(), badge: None, legend, error: None };
        account_row(look, Some(right), first).into_any_element()
    }

    /// "Acessos só deste computador": fechado por padrão, com os apps antigos e as chaves dadas aos outros computadores.
    fn render_local_access(&self, cx: &mut Context<Self>) -> Div {
        let open = self.connect.local_open;
        let machines: Option<Vec<&str>> = match &self.connect.devices.value {
            Some(Err(_)) => None,
            read => Some(read.iter().flatten().flatten().filter(|device| device.is_machine()).map(Device::id).collect()),
        };
        let groups = self.connect.local.ok().map(|devices| local_groups(devices, machines.as_deref()));
        let label = groups.as_ref().map_or_else(|| tr("connect_local_title_plain"),
            |groups| tr("connect_local_title").replace("{n}", &(groups.apps.len() + groups.peers.len()).to_string()));
        let pending = |id: &str| groups.as_ref().is_some_and(|groups| groups.pending.iter().any(|d| d.device_id == id));
        let weak = cx.entity().downgrade();
        let mut section = div().flex().flex_col().gap_2()
            .child(div().flex().child(Disclosure::new("connect-local-open", open, label, false)
                .on_change(move |open, cx| { let _ = weak.update(cx, |this, cx| { this.connect.local_open = open; cx.notify(); }); })))
            .children(self.connect.local_error.as_ref().filter(|(id, _)| !pending(id.as_str())).map(|(_, error)| settings_alert_banner(theme::Alert::Danger, error.clone())
                .id("connect-local-error").role(Role::Alert)));
        // A leitura que falhou aparece mesmo fechado: senão o "(N)" sumido não diria por quê.
        if let DeviceView::Failed(error) = device_view(&self.connect.local) {
            return section
                .child(settings_alert_banner(theme::Alert::Danger, error.to_owned()).id("connect-local-devices-error").role(Role::Alert))
                .child(div().child(Button::new("connect-local-devices-retry").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_local_devices(cx)))));
        }
        if !open { return section; }
        section = section.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("connect_local_help")));
        let Some(groups) = groups else { return section.child(div().text_sm().text_color(theme::muted()).child(tr("loading"))) };
        if groups.apps.is_empty() && groups.peers.is_empty() {
            return section.child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("connect_local_empty")));
        }
        let group_title = |key: &str| div().flex_1().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::muted()).child(tr(key));
        if !groups.apps.is_empty() {
            // Sem a conta lida, os celulares dela estão nesta lista: a limpeza em massa os levaria junto.
            let unused = if machines.is_some() { unused_for_30_days(&groups.apps, super::side::now_seconds() as u64) } else { Vec::new() };
            let prune = (!unused.is_empty()).then(|| {
                let count = unused.len();
                Button::new("connect-local-prune").outline().xsmall().flex_shrink_0().label(tr("connect_local_prune").replace("{n}", &count.to_string()))
                    .loading(self.connect.pruning).disabled(self.connect.pruning || self.connect.local_answering.is_some())
                    .on_click(cx.listener(move |this, _, window, cx| this.confirm_prune(unused.clone(), window, cx)))
            });
            let rows: Vec<AnyElement> = groups.apps.iter().enumerate().map(|(at, device)| self.render_local_row(device, at == 0, cx)).collect();
            section = section.child(div().flex().flex_col().gap_2()
                .child(div().flex().items_center().gap_2().min_h(px(24.)).child(group_title("connect_local_apps")).children(prune))
                .child(settings_box().children(rows)));
        }
        if let Some((summary, error)) = self.connect.prune_note.clone() {
            section = section.child(div().id("connect-local-pruned").text_xs().text_color(theme::muted()).whitespace_normal().child(summary))
                .children(error.map(|error| settings_alert_banner(theme::Alert::Danger, error).id("connect-local-prune-error").role(Role::Alert)));
        }
        if !groups.peers.is_empty() {
            let rows: Vec<AnyElement> = groups.peers.iter().enumerate().map(|(at, device)| self.render_local_row(device, at == 0, cx)).collect();
            section = section.child(div().flex().flex_col().gap_2()
                .child(div().flex().items_center().min_h(px(24.)).child(group_title("connect_local_peers")))
                .child(settings_box().children(rows)));
        }
        section
    }

    /// A abertura de quem nunca ligou: o que o Connect dá e a entrada; sem ela (servidor de antes da ligação pela sessão), os dois
    /// caminhos do formulário.
    fn render_connect_hero(&self, sign_in: Option<Div>, cx: &mut Context<Self>) -> Div {
        let width = px(400.);
        let hero = settings_box().p_6().items_center().gap_3()
            .child(connect_mark("connect-hero-mark", 72., false, cx.reduce_motion()))
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child(tr_shared("connect_title", &[])))
            .child(div().max_w(width).text_sm().text_color(theme::muted()).text_center().whitespace_normal().child(tr_shared("connect_hero_subtitle", &[])))
            .child(chip(tr_shared("connect_free", &[]), theme::accent_text(), theme::accent_dim()))
            .child(connect_perks().w_full().max_w(width));
        if let Some(sign_in) = sign_in { return hero.child(sign_in.w_full().max_w(width).pt_2()); }
        hero.child(div().w_full().max_w(px(320.)).pt_2().flex().flex_col().gap_2()
            .child(Button::new("connect-create").primary().w_full().label(tr_shared("connect_create_free", &[]))
                .on_click(cx.listener(|this, _, _, cx| { (this.connect.entry, this.connect.error) = (Some(Entry::Create), None); cx.notify(); })))
            .child(Button::new("connect-have-account").outline().w_full().label(tr_shared("connect_have_account", &[]))
                .on_click(cx.listener(|this, _, _, cx| { (this.connect.entry, this.connect.error) = (Some(Entry::Login), None); cx.notify(); }))))
    }

    /// Criar conta ou entrar nela, e já ligar este computador. `relink` é a ligação gravada que parou.
    fn render_connect_form(&self, entry: Entry, relink: bool, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.connect.form.as_ref()?;
        let saving = self.connect.saving;
        let create = entry == Entry::Create;
        let (title, help) = if relink { (tr("connect_stopped"), tr("connect_stopped_help")) }
            else if create { (tr_shared("connect_sign_up", &[]), tr("connect_create_help")) }
            else { (tr("connect_login_title"), tr("connect_link_help")) };
        let label = link_button_label(saving, relink, create);
        let email_ok = link_form_ready(form, create, cx);
        // Com a entrada pelo e-mail na abertura, só daqui se chega ao outro formulário.
        let other = !relink && self.takes_session();
        Some(settings_box().p_5().gap_3()
            .child(div().flex().items_center().gap_2()
                .child(connect_mark("connect-form-mark", 24., false, true))
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(title)))
            .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(help))
            .child(link_form_fields(form, create, saving, cx))
            .child(div().flex().items_center().gap_2().pt_1()
                .child(Button::new("connect-on").primary().label(label).loading(saving).disabled(saving || !email_ok)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_link(window, cx))))
                .when(!relink, |el| el.child(Button::new("connect-back").ghost().label(tr_shared("comum_voltar", &[])).disabled(saving)
                    .on_click(cx.listener(|this, _, _, cx| { (this.connect.entry, this.connect.error) = (None, None); cx.notify(); }))))
                .when(other, |el| el.child(div().flex_1()).child(Button::new("connect-other-form").ghost().disabled(saving)
                    .label(tr_shared(if create { "connect_have_account" } else { "connect_create_free" }, &[]))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        (this.connect.entry, this.connect.error) = (Some(if create { Entry::Login } else { Entry::Create }), None);
                        cx.notify();
                    }))))))
    }

    /// Cadastrar ou trocar o e-mail (e-mail e senha atual) e, depois, o código que chegou nele.
    fn render_email_step(&self, cx: &mut Context<Self>) -> Option<Div> {
        let step = self.connect.email_step.as_ref()?;
        let has_email = self.connect.email.ok().is_some_and(|email| email.as_ref().is_some_and(|email| email.email.is_some()));
        Some(email_step_view(step, has_email,
            EmailActions { send: Self::email_step_send, confirm: Self::email_step_confirm, close: Self::close_email_step }, cx))
    }

    /// O e-mail da conta na página pronta: o confirmado, o que espera o código e o botão de cadastrar ou trocar. Sem
    /// e-mail confirmado, o aviso adiável vem antes e leva o mesmo botão.
    fn render_connect_email(&self, account: &str, cx: &mut Context<Self>) -> (Option<AnyElement>, Option<Div>) {
        let section = email_section();
        let email = match &self.connect.email.value {
            None => return (None, Some(section.child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("loading"))))),
            Some(Ok(None)) => return (None, None),
            Some(Err(error)) => return (None, Some(section
                .child(div().id("connect-email-load-error").role(Role::Alert).text_sm().text_color(theme::danger()).whitespace_normal().child(error.clone()))
                .child(div().child(Button::new("connect-email-retry").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_connect_email(cx))))))),
            Some(Ok(Some(email))) => email,
        };
        let open = self.connect.email_step.is_some();
        // Cadastrar e trocar pedem a senha atual, e a conta aberta pelo Google ou pelo código não tem uma.
        let editable = !open && !matches!(&self.connect.approval.value, Some(Ok(Some(settings))) if !settings.has_password);
        let postponed = self.connect.reminders.as_ref().and_then(|all| all.get(account).copied());
        let banner = (editable && reminder_shown(email, postponed, super::side::now_seconds() as u64)).then(|| {
            let (add, later) = (account.to_owned(), account.to_owned());
            email_banner(Button::new("connect-email-banner-later").on_click(cx.listener(move |this, _, _, cx| this.postpone_email_reminder(later.clone(), cx))),
                Button::new("connect-email-banner-add").on_click(cx.listener(move |this, _, window, cx| this.email_step_open(add.clone(), window, cx))))
                .into_any_element()
        });
        let account = account.to_owned();
        // O aviso já leva o botão; adiado ou com e-mail, ele fica aqui.
        let edit = (editable && banner.is_none()).then(|| Button::new("connect-email-edit")
            .on_click(cx.listener(move |this, _, window, cx| this.email_step_open(account.clone(), window, cx))));
        (banner, Some(email_section_ready(section, email.email.clone(), email.pending.as_deref(), edit)))
    }

    /// O mesmo nome de máquina num servidor desta lista: pelo endereço do Connect.
    pub(super) fn in_app_list(&self, host: &str) -> bool {
        saved_with_connect(&self.servers, host) || self.remote.contains_key(&super::servers::norm(&format!("https://{host}")))
    }

    /// Um computador da conta: estado, onde foi visto e, à direita, a situação dele neste app ou o botão que a resolve.
    fn render_account_computer(&self, machine: &AccountMachine, now: f64, cx: &mut Context<Self>) -> AnyElement {
        let id = machine.machine_id.as_str();
        let link = self.connect.links.iter().find(|link| link.machine_id == id);
        let standing = self.account_standing(&machine.target());
        let in_app = standing == Standing::InApp;
        let mut legend = machine_legend(machine, now);
        if self.connect.removing.as_deref() == Some(id) { legend.push(said(tr("connect_computer_removing"))); }
        let failed = link.filter(|link| link.stage == "failed").and_then(|link| link.message.clone());
        // A ligação que falhou depois de a máquina entrar no app se repete pelo menu.
        let relink = in_app && !machine.added && machine.online && self.connect.linking.is_none() && (failed.is_some() || self.connect.link_error.is_some());
        let refused = if let Standing::Failed(error) = &standing { Some(error.clone()) } else { None };
        let state = standing_label(&standing, false).map(IntoElement::into_any_element).unwrap_or_else(|| {
            let id = machine.machine_id.clone();
            Button::new(SharedString::from(format!("connect-computer-add-{id}"))).outline().small().flex_shrink_0()
                .label(tr_shared(if refused.is_some() { "connect_retry" } else { "connect_row_add" }, &[]))
                .on_click(cx.listener(move |this, _, window, cx| this.add_account_machine(id.clone(), window, cx))).into_any_element()
        });
        let look = RowLook { id: machine.machine_id.clone(), name: machine.name.clone(), badge: None, legend,
            error: error_of(&self.connect.remove_error, id).or(refused).or(failed) };
        let right = div().flex().items_center().gap_2().flex_shrink_0().child(state).child(self.computer_menu(machine, in_app, relink, cx));
        let row = account_row(look, Some(right.into_any_element()), false);
        if !self.just_added(&machine.host) || cx.reduce_motion() { return row.into_any_element(); }
        row.with_animation(SharedString::from(format!("connect-computer-new-{id}")), Animation::new(FLASH),
            |el, t| el.bg(theme::success().alpha(0.18 * (1. - t)))).into_any_element()
    }

    /// O "⋯" da linha: Tirar deste app, que só mexe aqui, separado de Remover da conta.
    fn computer_menu(&self, machine: &AccountMachine, in_app: bool, relink: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, name, host) = (machine.machine_id.clone(), machine.name.clone(), machine.host.clone());
        let weak = cx.entity().downgrade();
        computer_menu_button(&id, &name, self.connect.removing.is_some())
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = sidebar::menu_style(menu).min_w(px(COMPUTER_MENU_WIDTH));
                if relink {
                    let (weak, id) = (weak.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(tr_shared("connect_retry", &[])).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.relink_account_machine(id.clone(), cx));
                    }));
                }
                if in_app {
                    let (weak, host) = (weak.clone(), host.clone());
                    menu = menu.item(PopupMenuItem::new(tr_shared("connect_remove_from_app", &[])).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.take_from_app(&host, window, cx));
                    })).separator();
                }
                let (weak, id, name) = (weak.clone(), id.clone(), name.clone());
                menu.item(PopupMenuItem::element(|_, _| computer_remove_item()).on_click(move |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.root_focus.focus(window, cx);
                        this.confirm_remove_machine(id.clone(), name.clone(), window, cx);
                    });
                }))
            })
    }

    /// "Exigir aprovação de novos aparelhos": vale na conta inteira. Serviço antigo não tem, e a caixa não aparece.
    fn render_approval(&self, cx: &mut Context<Self>) -> Option<Div> {
        let on = match &self.connect.approval.value {
            Some(Ok(Some(settings))) => settings.require_approval,
            Some(Err(error)) => return Some(div().child(settings_alert_banner(theme::Alert::Danger, error.clone()).id("connect-approval-error").role(Role::Alert))),
            None | Some(Ok(None)) => return None,
        };
        let title = tr_shared("connect_require_approval_title", &[]);
        let busy = self.connect.approval_saving || self.connect.approval.loading;
        Some(div().flex().flex_col().gap_2()
            .child(settings_box().child(div().flex().items_center().gap_3().px_4().py_3()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(title.clone()))
                    .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("connect_require_approval_hint", &[]))))
                .child(Switch::new("connect-require-approval").checked(on).disabled(busy).accessibility_label(title)
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.save_approval(*on, cx))))))
            .children(self.connect.approval_error.clone().map(|error| settings_alert_banner(theme::Alert::Danger, error).id("connect-approval-save-error").role(Role::Alert))))
    }

    /// O Google que abre esta conta, com Vincular ou Desvincular. Serviço antigo não tem, e a linha não aparece.
    fn render_connect_google(&self, cx: &mut Context<Self>) -> Option<Div> {
        let settings = self.connect.approval.ok()?.as_ref().filter(|settings| settings.google_available)?;
        let (linked, linking, unlinking) = (settings.google.as_ref(), self.connect.google.is_some(), self.connect.google_unlinking);
        let text = linked.map_or_else(|| tr_shared("connect_google_hint", &[]), |google| google.email.clone());
        let action = match linked {
            _ if linking => Some(div().flex().items_center().gap_2()
                .child(div().id("connect-google-linking").role(Role::Status).text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::accent_text())
                    .child(tr_shared("connect_google_linking", &[])))
                .child(Button::new("connect-google-cancel").ghost().small().label(tr_shared("comum_cancelar", &[]))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_google(cx))))),
            None => Some(div().child(Button::new("connect-google-link").primary().small().label(tr_shared("connect_google_link", &[]))
                .loading(unlinking).disabled(unlinking).on_click(cx.listener(|this, _, _, cx| this.link_google(cx))))),
            Some(google) => google.removable.then(|| div().child(Button::new("connect-google-unlink").outline().small().label(tr_shared("connect_google_unlink", &[]))
                .loading(unlinking).disabled(unlinking).on_click(cx.listener(|this, _, _, cx| this.unlink_google(cx))))),
        };
        let row = div().flex().items_center().gap(px(14.)).px_4().py_3().rounded(px(11.))
            .child(img(google_logo()).size(px(24.)).flex_shrink_0())
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("connect_google", &[])))
                .child(div().text_xs().text_color(theme::muted()).truncate().when(linking, |el| el.invisible()).child(text)))
            .children(action.map(|action| action.flex_shrink_0()));
        let fresh = linked.is_some() && self.connect.google_linked_at.is_some_and(|at| at.elapsed() < FLASH) && !cx.reduce_motion();
        let row = if !fresh { row.into_any_element() } else {
            row.with_animation("connect-google-new", Animation::new(FLASH), |el, t| el.bg(theme::success().alpha(0.18 * (1. - t)))).into_any_element()
        };
        Some(div().flex().flex_col().gap_2().child(settings_box().child(row))
            .children(self.connect.google_error.clone().map(|error| settings_alert_banner(theme::Alert::Danger, error).id("connect-google-error").role(Role::Alert))))
    }

    /// "Computadores da conta": este computador primeiro, depois os outros, os no ar antes.
    fn render_computers(&self, host: &str, cx: &mut Context<Self>) -> Div {
        let list = self.connect.machines.ok();
        let section = div().flex().flex_col().gap_3()
            .child(computers_head(computer_count(list)))
            .children(self.connect.link_error.clone().map(|error| settings_alert_banner(theme::Alert::Danger, error).id("connect-link-error").role(Role::Alert)))
            .children(self.connect.machines_error.clone().map(|error| div().id("connect-machines-stale")
                .text_xs().text_color(theme::muted()).whitespace_normal().child(error)))
            .children(loose_remove_error(&self.connect.remove_error, list).map(|error| settings_alert_banner(theme::Alert::Danger, error.to_owned())
                .id("connect-remove-error").role(Role::Alert)));
        let now = super::side::now_seconds();
        let legend = computer_legend(true, None, list.and_then(|list| list.this.city.clone()), now);
        let this = RowLook { id: "this".to_owned(), name: self.this_name(host), badge: Some(this_badge()), legend, error: None };
        let mut rows = vec![account_row(this, None, true).into_any_element()];
        for machine in other_computers(list) { rows.push(self.render_account_computer(machine, now, cx)); }
        let section = section.child(settings_box().children(rows));
        match &self.connect.machines.value {
            None => section.child(div().text_sm().text_color(theme::muted()).child(tr("loading"))),
            Some(Err(error)) => section
                .child(settings_alert_banner(theme::Alert::Danger, error.clone()).id("connect-machines-error").role(Role::Alert))
                .child(div().child(Button::new("connect-machines-retry").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_account_machines(cx))))),
            Some(Ok(_)) => section,
        }
    }

    /// O site aberto por "Link de fora" na aba Contexto. Sem prévia aberta não há o que parar; com a leitura falhando,
    /// o Parar fica à mão para a prévia que talvez esteja aberta.
    fn render_site(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.connect.form.as_ref()?;
        let busy = self.connect.preview_busy;
        let read_error = self.connect.preview_read_error.clone();
        let body = match self.connect.preview_open {
            Some((port, expires)) => {
                let until = expires.and_then(|at| chrono::DateTime::from_timestamp(at as i64, 0))
                    .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string());
                let detail = until.map_or_else(|| tr("connect_site_open"), |time| tr("connect_site_until").replace("{time}", &time));
                // O link pedido pela aba Contexto, para esta máquina: o servidor só guarda o hash dele.
                let server = self.api.as_ref().map(Api::identity);
                let link = self.ports.link.as_ref().filter(|link| Some(&link.server) == server.as_ref()).map(|link| {
                    let copied = link.url.clone();
                    div().flex().items_center().gap_2()
                        .child(div().flex_1().min_w_0().font_family(theme::MONO).text_sm().truncate().child(link.url.clone()))
                        .child(Button::new("connect-preview-copy").outline().small().flex_shrink_0().label(tr("connect_preview_copy"))
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))))
                });
                div().id("connect-preview-open").flex().flex_col().gap_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr("connect_site_port").replace("{port}", &port.to_string())))
                    .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(detail))
                    .children(link.map(|link| div().pt_1().child(link)))
                    .into_any_element()
            }
            None if read_error.is_none() => div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("connect_site_none")).into_any_element(),
            None => div().into_any_element(),
        };
        let stop = shows_stop(self.connect.preview_open.is_some(), read_error.is_some()).then(|| div().child(Button::new("connect-preview-stop")
            .outline().small().label(tr("connect_preview_stop")).loading(busy).disabled(busy).on_click(cx.listener(|this, _, _, cx| this.stop_preview(cx)))));
        Some(div().flex().flex_col().gap_3()
            .child(section_head(IconName::Globe, tr("connect_site_title"), None, None, px(0.)))
            .child(settings_box().p_4().gap_3()
                .child(body)
                .children(self.connect.preview_error.clone().map(|error| settings_alert_banner(theme::Alert::Danger, error).id("connect-preview-error").role(Role::Alert)))
                .children(stop))
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr("connect_site_tip"))))
    }

    /// O topo ligado: este computador no Connect, o endereço com Copiar e Desligar, e o e-mail da conta.
    fn render_ready_top(&self, host: &str, email: Option<Div>, cx: &mut Context<Self>) -> Div {
        let address = format!("https://{host}");
        settings_box().p_4().child(div().flex().flex_wrap().items_center().gap_3()
            .child(div().size(px(9.)).rounded_full().flex_shrink_0().bg(theme::success()))
            .child(div().flex_1().min_w(px(240.)).flex().flex_col().gap(px(2.))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).whitespace_normal()
                    .child(tr("connect_this_on").replace("{name}", &self.this_name(host))))
                .child(div().min_w_0().font_family(theme::MONO).text_sm().text_color(theme::muted()).truncate().child(host.to_owned())))
            .child(div().flex().items_center().gap_2()
                .child(Button::new("connect-copy").outline().small().label(tr("connect_copy_address"))
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(address.clone()))))
                .child(Button::new("connect-off").outline().small().label(tr("connect_off")).disabled(self.connect.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_unlink(window, cx))))))
            .children(email.map(|email| popup::anchor(div().relative().mt_4().pt_3().border_t_1().border_color(theme::border()).child(email),
                crate::tour::anchors::CONNECT_EMAIL)))
    }

    /// O nome desta máquina: o primeiro rótulo do endereço, que o serviço monta com o id do vínculo.
    fn this_name(&self, host: &str) -> String {
        identity_of(host).map(|(machine, _)| machine.to_owned())
            .or_else(|| self.connect.machines.ok().map(|list| list.this.machine_id.clone())).unwrap_or_else(|| tr("connect_computer_this"))
    }

    /// Este app na conta: esperando a liberação, com o código a conferir, ou sem acesso, com o novo pedido.
    fn render_app_waiting(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let revoked = self.account.waiting? == hangar_connect_client::DeviceStatus::Revoked;
        let body = div().flex().flex_col().gap_2();
        let body = if revoked {
            body.child(tr_shared("connect_error_device_revoked", &[]))
                .child(div().child(Button::new("connect-request-again").outline().small().label(tr_shared("connect_device_request_again", &[]))
                    .loading(self.account.requesting).disabled(self.account.requesting)
                    .on_click(cx.listener(|this, _, window, cx| this.request_release_again(window, cx)))))
        } else {
            body.child(tr_shared("connect_device_waiting_release", &[]))
                .children(self.sign_in_install_code().map(|code| div().child(format!("{} {code}", tr_shared("connect_release_code", &[])))))
        };
        Some(settings_alert_banner(theme::Alert::Warning, body).id("connect-app-waiting").role(Role::Status))
    }

    pub(super) fn render_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) -> SettingsPage {
        let mut header = PageHeader::new(Page::Connect.title())
            .action(tutorials::connect());
        // Fora do "ligado" a página é um formulário ou um aviso: fica na largura de leitura, encostada à esquerda.
        let narrow = |page: Div| page.w_full().max_w(px(720.));
        let mut page = div().flex().flex_col().gap_4();
        if self.api.is_none() {
            return SettingsPage::new(header, narrow(page.child(div().text_sm().text_color(theme::muted()).child(tr("settings_offline")))));
        }
        if let Some(waiting) = self.render_app_waiting(cx) { header = header.note(waiting); }
        let status = match &self.connect.status.value {
            Some(Ok(status)) => status.clone(),
            Some(Err(error)) => return SettingsPage::new(header, narrow(page
                .child(settings_alert_banner(theme::Alert::Danger, error.clone()).id("connect-load-error").role(Role::Alert))
                .child(div().child(Button::new("connect-retry").outline().small().label(tr("server_retry"))
                    .on_click(cx.listener(|this, _, _, cx| { this.connect.error = None; this.load_connect(cx); })))))),
            None => return SettingsPage::new(header, narrow(page.child(div().text_sm().text_color(theme::muted()).child(tr("loading"))))),
        };
        let shown = shown(&status);
        // A subida que falhou volta no envio e também no estado: uma frase só na tela. Parada num passo, o cartão já
        // diz o motivo traduzido.
        let failed = matches!(shown, Shown::Failed { .. });
        if let Some(error) = status.error.as_ref().filter(|error| !failed && self.connect.error.as_ref() != Some(*error)) {
            header = header.note(settings_alert_banner(theme::Alert::Danger, error.clone()).id("connect-run-error").role(Role::Alert));
        }
        // O erro do último envio aparece em toda fase, inclusive sem formulário aberto.
        if let Some(error) = self.connect.error.clone() {
            header = header.note(settings_alert_banner(theme::Alert::Danger, error).id("connect-write-error").role(Role::Alert));
        }
        let (unlinked, saving) = (phase(&status) == Phase::Unlinked, self.connect.saving);
        let host = status.host.clone().unwrap_or_default();
        // Parado ou subindo dá para desligar; ligado, o Desligar mora no topo.
        let off = |cx: &mut Context<Self>| Button::new("connect-off").outline().small().label(tr("connect_off")).disabled(saving)
            .on_click(cx.listener(|this, _, window, cx| this.confirm_unlink(window, cx)));
        let ready = shown == Shown::Ready;
        let site = shows_site(&shown, self.connect.preview_open.is_some(), self.connect.preview_read_error.is_some());
        match shown {
            Shown::Unlinked => {
                page = match self.connect.entry {
                    // O envio já saiu, e o servidor só diz o passo na próxima leitura.
                    None if self.connect.by_session => page.child(link_steps(0, None, None, cx.reduce_motion())),
                    None => {
                        // O cartão de conexão aberto por cima usa a mesma entrada.
                        let sign_in = (self.takes_session() && !self.connection_dialog).then(|| self.render_link_entry(LinkPlace::Page, window, cx));
                        page.child(self.render_connect_hero(sign_in, cx))
                    }
                    Some(entry) => page.children(self.render_connect_form(entry, false, cx)),
                };
                // A conta criada com a ligação falhando chega aqui ainda com a etapa do código aberta.
                return SettingsPage::new(header, narrow(page.children(self.render_email_step(cx))));
            }
            Shown::Stopped => page = page.children(self.render_connect_form(Entry::Login, true, cx)).child(div().child(off(cx))),
            // Entrando na conta ainda não há ligação a desligar.
            Shown::Steps { at, download } => {
                let off = (!unlinked).then(|| off(cx));
                page = page.child(link_steps(at, download, off, cx.reduce_motion()));
            }
            Shown::Failed { text, at } => {
                let retry = Button::new("connect-retry-link").primary().small().label(tr_shared("connect_retry", &[])).loading(saving).disabled(saving)
                    .on_click(cx.listener(|this, _, _, cx| this.retry_connect(cx)));
                page = page.child(link_failed(text, at, retry, off(cx)));
            }
            Shown::Starting => page = page.child(settings_box().p_6().items_center().gap_2()
                .child(connect_mark("connect-starting-mark", 56., true, cx.reduce_motion()))
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr("connect_linking_title")))
                .child(div().max_w(px(400.)).text_sm().text_color(theme::muted()).text_center().whitespace_normal().child(tr("connect_linking_help")))
                .child(div().pt_1().child(off(cx)))),
            Shown::Ready => {
                let account = identity_of(&host).map_or("", |(_, account)| account);
                let (banner, email) = self.render_connect_email(account, cx);
                page = page.children(banner).child(self.render_ready_top(&host, email, cx));
            }
        }
        // A etapa do e-mail segue aberta em qualquer fase: a conta nova chega nela ainda ligando.
        page = page.children(self.render_email_step(cx));
        if ready { page = page.children(self.render_connect_google(cx)); }
        // Entrando na conta: sem ligação, a lista da conta ainda não é desta máquina.
        if unlinked { return SettingsPage::new(header, narrow(page)); }
        // A lista é da conta, lida com a chave desta máquina: parado ou subindo, os pedidos e os acessos continuam à mão.
        page = page.children(self.render_requests(cx));
        if !ready {
            // Fora do pronto a prévia ainda pode estar aberta: o Parar dela fica à mão.
            let site = site.then(|| self.render_site(cx)).flatten();
            return SettingsPage::new(header, narrow(page.child(self.render_phones(cx)).children(site).child(connect_footer())));
        }
        let page = page.gap_6().child(self.render_computers(&host, cx)).children(self.render_approval(cx)).child(self.render_phones(cx))
            .children(self.render_site(cx)).child(connect_footer());
        SettingsPage::new(header, page)
    }
}

/// A faixa do pedido esperando: quem pede, a cidade, quando e o código, e os botões de quem a mostra.
fn request_strip(id: &str, name: &str, legend: Legend, machine: bool, error: Option<String>, actions: Div) -> AnyElement {
    div().id(SharedString::from(format!("connect-request-{id}"))).flex().flex_wrap().items_center().gap_3().px_4().py_3()
        .rounded(px(14.)).border_1().border_color(theme::warning().alpha(0.45)).bg(theme::warning().alpha(0.1))
        .child(chrome::small_icon(if machine { IconName::Monitor } else { IconName::Smartphone }, 18., theme::warning()))
        .child(div().flex_1().min_w(px(240.)).flex().flex_col().gap_1()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(tr("connect_request_title").replace("{name}", name)))
            .child(legend_view(legend))
            // Quem libera confere o código: senha vazada também gera pedido.
            .child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("connect_request_help", &[])))
            .children(error.map(|error| div().id(SharedString::from(format!("connect-request-error-{id}"))).role(Role::Alert)
                .text_sm().text_color(theme::danger_text()).whitespace_normal().child(error))))
        .child(actions)
        .into_any_element()
}

/// Um pedido da conta: a página e o celular do assistente de instalação mostram a mesma faixa.
pub(super) fn account_request_strip(device: &Device, now: f64, error: Option<String>, actions: Div) -> AnyElement {
    request_strip(&device.device_id, &device.name, request_legend(device.city.as_deref(), Some(device.created_at), device.install_code.as_deref(), now),
        device.kind == DeviceKind::Machine, error, actions)
}

/// `release` libera o pendente; sem ele, a conta revoga: é o Recusar do pendente e o Tirar acesso do liberado.
pub(super) async fn answer_account_device(api: &Api, device: &str, release: bool) -> Result<Value, Failure> {
    if release { api.server_send(reqwest::Method::POST, &["connect", "account-devices", device, "approve"], None, 15).await }
        else { api.server_send(reqwest::Method::DELETE, &["connect", "account-devices", device], None, 15).await }
}

/// O que o Connect dá: na abertura da página e no assistente de instalação.
pub(super) fn connect_perks() -> Div {
    let perk = |key: &str| div().flex().items_start().gap_2()
        .child(div().pt(px(2.)).child(chrome::small_icon(IconName::Check, 14., theme::success())))
        .child(div().flex_1().min_w_0().text_sm().whitespace_normal().child(tr_shared(key, &[])));
    div().flex().flex_col().gap_2().child(perk("connect_perk_networks")).child(perk("connect_perk_approve")).child(perk("connect_perk_one_account"))
}

/// A ligação andando: os passos na ordem, feito, em andamento ou esperando, e a barra do download no passo dele.
fn link_steps(at: usize, download: Option<(u64, Option<u64>)>, off: Option<Button>, reduce: bool) -> Div {
    let current = LINK_STEPS.get(at).copied().and_then(step_label).unwrap_or_default();
    let rows = LINK_STEPS.iter().enumerate().map(|(n, step)| {
        let mark = match n.cmp(&at) {
            std::cmp::Ordering::Less => chrome::small_icon(IconName::CircleCheck, 15., theme::success()).into_any_element(),
            std::cmp::Ordering::Equal => chrome::Spinner::new(SharedString::from(format!("connect-step-{n}")), IconName::LoaderCircle, px(15.),
                theme::accent()).into_any_element(),
            std::cmp::Ordering::Greater => chrome::small_icon(IconName::Circle, 15., theme::faint()).into_any_element(),
        };
        let bar = download.filter(|_| n == at).and_then(|(done, total)| download_progress(done, total)).map(|(percent, text)| {
            div().pl(px(25.)).flex().flex_col().gap_1()
                .child(Progress::new("connect-download").value(percent).accessibility_label(text.clone()))
                .child(div().text_xs().text_color(theme::muted()).child(text))
        });
        div().flex().flex_col().gap_1()
            .child(div().flex().items_center().gap(px(10.)).text_sm()
                .text_color(if n <= at { theme::text() } else { theme::muted() })
                .when(n == at, |el| el.font_weight(FontWeight::SEMIBOLD))
                .child(mark).child(step_label(*step).unwrap_or_default()))
            .children(bar)
    });
    settings_box().p_5().gap_4()
        .child(div().flex().items_center().gap_2()
            .child(connect_mark("connect-starting-mark", 24., true, reduce))
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(tr("connect_linking_title"))))
        .child(div().id("connect-steps").role(Role::Status).aria_label(tr_shared("connect_step_now", &[("step", &current)]))
            .flex().flex_col().gap(px(8.)).children(rows))
        .children(off.map(|off| div().child(off)))
}

/// A ligação que parou: o motivo traduzido, o passo em que parou (quando o servidor diz), Tentar de novo e Desligar.
fn link_failed(text: String, at: Option<ConnectStep>, retry: Button, off: Button) -> Div {
    settings_box().p_5().gap_3()
        .child(settings_alert_banner(theme::Alert::Danger, text).id("connect-link-failed").role(Role::Alert))
        .children(at.and_then(step_label).map(|step| div().text_sm().text_color(theme::muted()).child(tr_shared("connect_failed_at", &[("step", &step)]))))
        .child(div().flex().items_center().gap_2().child(retry).child(off))
}

/// O rodapé: o que trocar a senha faz com os celulares e o crédito da base de cidades (DB-IP, CC BY 4.0, que exige crédito).
fn connect_footer() -> Div {
    div().flex().flex_col().gap_1().text_xs().text_color(theme::muted()).whitespace_normal()
        .child(div().child(tr("connect_password_note"))).child(div().child(tr("connect_city_credit")))
}

// As partes do e-mail da conta por dados simples: a miniatura da novidade `email-do-connect` desenha com as mesmas.

/// O aviso de conta sem e-mail confirmado, com o Depois e o Cadastrar e-mail.
pub(crate) fn email_banner(later: Button, add: Button) -> Stateful<Div> {
    div().id("connect-email-banner").role(Role::Status).flex().items_center().gap_3().p_3().rounded(px(10.)).border_1()
        .border_color(theme::warning()).bg(theme::warning().alpha(0.1))
        .child(div().flex_1().min_w_0().text_sm().whitespace_normal().child(tr_shared("connect_email_banner", &[])))
        .child(later.ghost().small().flex_shrink_0().label(tr_shared("connect_email_later", &[])))
        .child(add.primary().small().flex_shrink_0().label(tr_shared("connect_email_add", &[])))
}

/// O título da seção de e-mail; carregando, erro e pronta acrescentam o resto.
pub(crate) fn email_section() -> Div {
    div().flex().flex_col().gap_2().child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("connect_email", &[])))
}

/// O e-mail confirmado, o que espera o código e o botão de cadastrar ou trocar.
pub(crate) fn email_section_ready(section: Div, confirmed: Option<String>, pending: Option<&str>, edit: Option<Button>) -> Div {
    let label = tr_shared(if confirmed.is_some() { "connect_email_change" } else { "connect_email_add" }, &[]);
    section
        .children(confirmed.map(|address| div().text_sm().font_family(theme::MONO).truncate().child(address)))
        .children(pending.map(|pending| div().text_xs().text_color(theme::warning()).whitespace_normal()
            .child(tr_shared("connect_email_pending", &[("email", pending)]))))
        .children(edit.map(|edit| div().child(edit.outline().small().label(label))))
}

fn email_step_error(error: Option<String>) -> Option<Stateful<Div>> {
    error.map(|error| div().id("connect-email-error").role(Role::Alert).text_sm().text_color(theme::danger()).whitespace_normal().child(error))
}

/// Primeira etapa: o e-mail novo e a senha atual.
pub(crate) fn email_form_step(has_email: bool, email: Div, password: Div, error: Option<String>, busy: bool, ready: bool, send: Button,
    cancel: Button) -> Div {
    settings_box().p_5().gap_3()
        .child(div().text_base().font_weight(FontWeight::SEMIBOLD)
            .child(tr_shared(if has_email { "connect_email_change" } else { "connect_email_add" }, &[])))
        .child(email).child(password)
        .children(email_step_error(error))
        .child(div().flex().items_center().gap_2()
            .child(send.primary().label(tr_shared("connect_reset_send", &[])).loading(busy).disabled(busy || !ready))
            .child(cancel.ghost().small().disabled(busy).label(tr_shared("comum_cancelar", &[]))))
}

/// Segunda etapa: o código que chegou em `email`.
pub(crate) fn email_code_step(email: &str, code: Div, error: Option<String>, busy: bool, ready: bool, confirm: Button, resend: Button,
    later: Button) -> Div {
    let ghost = |button: Button, key: &str| button.ghost().small().disabled(busy).label(tr_shared(key, &[]));
    settings_box().p_5().gap_3()
        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(tr_shared("connect_email_code_title", &[])))
        .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr_shared("connect_email_code_hint", &[("email", email)])))
        .child(code)
        .children(email_step_error(error))
        .child(div().flex().items_center().gap_2()
            .child(confirm.primary().label(tr_shared("comum_confirmar", &[])).loading(busy).disabled(busy || !ready))
            .child(ghost(resend, "connect_email_resend"))
            .child(ghost(later, "connect_email_later")))
}

#[cfg(test)]
mod tests {
    use super::{download_progress, shown, stage_failure, step_label, ConnectStage, ConnectStep, Shown, Status, LINK_STEPS};
    use super::{account_groups, address_preview, computer_count, device_view, email_read, failure_text, identity_of, local_groups, machine_label, machine_legend, open_preview_port, other_computers, parse_account, parse_devices, parse_links, parse_local_devices, parse_port, parse_preview, parse_status, phase, phone_legend, released_text, reminder_due, reminder_shown, request_legend, shows_site, shows_stop, take_password, tests_legend, tr, unused_for_30_days, Bit, Device, DeviceKind, DeviceStatus, DeviceView, AccountEmail, Failure, InputState, LocalStatus, Phase, Remote, REMINDER_AGAIN};
    use crate::i18n::tr_shared;
    // O nome explícito vence qualquer `test` trazido por glob.
    use core::prelude::v1::test;
    use gpui::{Context, Entity, IntoElement, Render, TestAppContext, Window, div, prelude::*};
    use serde_json::json;

    /// "Depois" no aviso de e-mail vale uma semana; quem nunca adiou vê o aviso.
    #[test]
    fn postponed_email_reminder_comes_back_after_a_week() {
        let at = 1_000_000;
        assert!(reminder_due(None, at));
        assert!(!reminder_due(Some(at), at + REMINDER_AGAIN - 1));
        assert!(reminder_due(Some(at), at + REMINDER_AGAIN));
        // Pendente ou confirmado: sem aviso; o pendente já aparece no bloco do e-mail.
        let email = |email: Option<&str>, pending: Option<&str>| AccountEmail { email: email.map(Into::into), pending: pending.map(Into::into) };
        assert!(reminder_shown(&email(None, None), None, at));
        assert!(!reminder_shown(&email(None, Some("a@b.co")), None, at));
        assert!(!reminder_shown(&email(Some("a@b.co"), None), None, at));
        assert!(!reminder_shown(&email(None, None), Some(at), at + 1));
        // Relógio que voltou não esconde o aviso para sempre, só até a data passar de novo.
        assert!(!reminder_due(Some(at), at - 10));
    }

    #[test]
    fn account_email_reads_confirmed_and_pending() {
        let email = email_read(Ok(json!({"email": null, "pending": "a@b.co"}))).unwrap().unwrap();
        assert_eq!((email.email, email.pending.as_deref()), (None, Some("a@b.co")));
        assert!(email_read(Ok(json!({"email": 3}))).is_err());
        // Servidor ou serviço sem a rota: sem seção, sem aviso e sem erro.
        assert_eq!(email_read(Err(Failure { status: Some(404), ..Failure::local("x") })), Ok(None));
        assert!(email_read(Err(Failure { status: Some(502), ..Failure::local("x") })).is_err());
        let refused = |code: &str| failure_text(&Failure { status: Some(400), code: Some(code.into()), ..Failure::local("x") });
        assert_eq!(refused("connect_email_invalid"), tr_shared("connect_email_invalid", &[]));
        assert_eq!(refused("connect_email_unavailable"), tr_shared("connect_email_unavailable", &[]));
        assert_eq!(refused("connect_email_taken"), tr_shared("connect_email_taken", &[]));
    }

    /// O que entrou pela conta fica em "Aparelhos da conta"; aqui, só o desta máquina, com o pedido esperando primeiro.
    #[test]
    fn local_devices_leave_out_the_account_ones_and_the_refused() {
        let devices = parse_local_devices(json!([
            {"device_id": "a1", "name": "Pixel", "status": "approved", "last_seen": 10, "created_at": 1},
            {"device_id": "b2", "name": "iPhone da conta", "status": "approved", "last_seen": null, "created_at": 1, "account_device": "D"},
            {"device_id": "c3", "name": "Recusado", "status": "denied", "last_seen": null, "created_at": 1},
            {"device_id": "d4", "name": "App antigo", "status": "pending", "last_seen": null, "created_at": 2, "install_code": "123 456"}])).unwrap();
        let rows: Vec<(&str, LocalStatus, Option<&str>)> = devices.iter()
            .map(|device| (device.device_id.as_str(), device.status, device.install_code.as_deref())).collect();
        assert_eq!(rows, [("d4", LocalStatus::Pending, Some("123 456")), ("a1", LocalStatus::Approved, None)]);
        assert!(parse_local_devices(json!({"devices": []})).is_err());
        let mut list = Remote::default();
        list.set(parse_local_devices(json!([{"device_id": "b2", "name": "x", "status": "approved", "created_at": 1, "account_device": "D"}])));
        assert!(matches!(device_view(&list), DeviceView::Empty), "só aparelhos da conta: a lista desta máquina fica vazia");
    }

    /// O app que entrou por outro computador da conta aparece, para o dono poder tirá-lo; o celular da conta e a chave
    /// dada ao próprio computador, não.
    #[test]
    fn an_app_that_entered_through_another_computer_is_listed() {
        let row = |id: &str, by: &str, peer: Option<&str>| json!({"device_id": id, "name": id, "status": "approved", "created_at": 1,
            "account_device": by, "peer": peer, "peers_checked": true});
        let rows = json!([row("desktop", "casa-id", None), row("phone", "phone-id", None), row("casa", "casa-id", Some("casa"))]);
        let devices = parse_local_devices(rows).unwrap();
        let ids = |machines: Option<&[&str]>| local_groups(&devices, machines).apps.iter().map(|d| d.device_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(Some(&["casa-id"])), ["desktop"]);
        assert!(ids(Some(&[])).is_empty());
        assert_eq!(ids(None), ["desktop", "phone"], "conta sem leitura: melhor a mais que um acesso escondido");
    }

    /// A chave que este computador deu a outro ao adicioná-lo é de "Outros computadores"; o resto é app. Pendente vai ao topo.
    #[test]
    fn local_access_splits_apps_from_keys_given_to_other_computers() {
        let devices = parse_local_devices(json!([
            {"device_id": "a1", "name": "Pixel", "status": "approved", "last_seen": 10, "created_at": 1},
            {"device_id": "p1", "name": "casa", "status": "approved", "last_seen": null, "created_at": 1, "peer": "casa"},
            {"device_id": "d4", "name": "App antigo", "status": "pending", "last_seen": null, "created_at": 2, "install_code": "123 456"},
            {"device_id": "b2", "name": "iPhone da conta", "status": "approved", "last_seen": null, "created_at": 1, "account_device": "D"}])).unwrap();
        let groups = local_groups(&devices, Some(&[]));
        let ids = |rows: &[&super::LocalDevice]| rows.iter().map(|d| d.device_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&groups.pending), ["d4"]);
        assert_eq!(ids(&groups.apps), ["a1"]);
        assert_eq!(ids(&groups.peers), ["p1"], "servidor sem o campo peer deixa tudo em Apps");
    }

    /// Sem uso há 30 dias conta do último uso; sem ele, da criação, mas nunca antes de o servidor gravar o uso.
    #[test]
    fn unused_counts_thirty_days_from_the_last_use_or_from_when_use_was_tracked() {
        let day: u64 = 24 * 60 * 60;
        let now = 100 * day;
        let row = |id: &str, last_seen: Option<u64>, created_at: Option<u64>, tracked_since: Option<u64>| json!({"device_id": id, "name": id,
            "status": "approved", "last_seen": last_seen, "created_at": created_at, "tracked_since": tracked_since, "peers_checked": true});
        let devices = parse_local_devices(json!([
            row("seen-old", Some(now - 30 * day), Some(1), Some(1)),
            row("seen-recent", Some(now - 29 * day), Some(1), Some(1)),
            row("never-old", None, Some(now - 40 * day), Some(now - 40 * day)),
            // Credencial de antes do uso ir ao disco: nulo não prova que nunca entrou.
            row("tracked-late", None, Some(now - 60 * day), Some(now - 10 * day)),
            row("never-new", None, Some(now - 10 * day), Some(now - 60 * day)),
            row("old-server", None, Some(1), None),
            row("undated", None, None, Some(1)),
            json!({"device_id": "peer", "name": "f", "status": "approved", "last_seen": null, "created_at": 1, "tracked_since": 1,
                "peer": "casa", "peers_checked": true})])).unwrap();
        let groups = local_groups(&devices, Some(&[]));
        assert_eq!(unused_for_30_days(&groups.apps, now), ["seen-old", "never-old"], "exatamente 30 dias já conta");
        assert_eq!(unused_for_30_days(&groups.apps, now + 20 * day), ["seen-old", "seen-recent", "never-old", "tracked-late", "never-new"],
            "servidor antigo e linha sem criação nunca contam");
        assert!(unused_for_30_days(&groups.apps, 0).is_empty(), "relógio atrás não tira ninguém");
    }

    /// Sem peers.json lido (ou servidor antigo), a chave sem `peer` pode ser de outro computador: o botão não a conta.
    #[test]
    fn unused_skips_rows_whose_peers_were_not_checked() {
        let devices = parse_local_devices(json!([
            {"device_id": "unchecked", "name": "a", "status": "approved", "last_seen": null, "created_at": 1, "tracked_since": 1, "peers_checked": false},
            {"device_id": "old-server", "name": "b", "status": "approved", "last_seen": null, "created_at": 1, "tracked_since": 1},
            {"device_id": "checked", "name": "c", "status": "approved", "last_seen": null, "created_at": 1, "tracked_since": 1, "peers_checked": true}])).unwrap();
        let groups = local_groups(&devices, Some(&[]));
        assert_eq!(groups.apps.len(), 3, "continuam na lista de apps");
        assert_eq!(unused_for_30_days(&groups.apps, 40 * 24 * 60 * 60), ["checked"]);
    }

    /// Os outros computadores vêm com os no ar primeiro; a contagem soma este computador, sempre no ar.
    #[test]
    fn computers_list_online_first_and_count_this_one() {
        let list = parse_account(json!({"this": {"machine_id": "a"}, "machines": [
            {"machine_id": "vps", "name": "vps", "host": "vps.j.hangar.dev.br", "online": false, "added": true},
            {"machine_id": "casa", "name": "casa", "host": "casa.j.hangar.dev.br", "online": true, "added": false}]})).unwrap();
        let ids: Vec<&str> = other_computers(Some(&list)).into_iter().map(|m| m.machine_id.as_str()).collect();
        assert_eq!(ids, ["casa", "vps"]);
        assert_eq!(computer_count(Some(&list)), Some((3, 2)));
        assert_eq!(computer_count(None), None, "lista não lida não vira zero");
        assert!(other_computers(None).is_empty());
    }

    /// O erro fica na linha enquanto o computador está na lista; saído dela, vai para o aviso da seção.
    #[test]
    fn a_remove_error_without_its_block_goes_to_the_section() {
        let list = parse_account(json!({"this": {"machine_id": "a", "host": "a.j.hangar.dev.br"},
            "machines": [{"machine_id": "b", "name": "Casa", "host": "b.j.hangar.dev.br", "online": true, "added": true}]})).unwrap();
        let error = |id: &str| Some((id.to_owned(), "falhou".to_owned()));
        assert_eq!(super::loose_remove_error(&error("b"), Some(&list)), None, "na linha de b");
        assert_eq!(super::loose_remove_error(&error("c"), Some(&list)), Some("falhou"), "c saiu da lista na releitura");
        assert_eq!(super::loose_remove_error(&error("b"), None), Some("falhou"), "sem lista boa não há linha");
        assert_eq!(super::loose_remove_error(&None, None), None);
        let failure = |code: &str| crate::api::Failure { status: Some(500), detail: "do servidor".into(), retry_after: None, uncertain: false,
            code: Some(code.into()) };
        let left = super::remove_failure_text(&failure("connect_machine_peer_left"), "Casa");
        assert!(left.contains("Casa") && left != "connect_machine_peer_left", "{left}");
        assert_ne!(super::remove_failure_text(&failure("connect_machine_remove_unavailable"), "Casa"), "do servidor");
    }

    /// O Parar só aparece com prévia aberta ou com a leitura do estado falhando.
    #[test]
    fn stop_shows_only_with_an_open_preview_or_a_failed_read() {
        assert!(!shows_stop(false, false), "sem prévia, Parar não faria nada");
        assert!(shows_stop(true, false));
        assert!(shows_stop(false, true), "leitura falhou: a prévia talvez esteja aberta");
        assert!(shows_stop(true, true));
    }

    #[test]
    fn an_open_preview_keeps_its_stop_when_the_link_is_not_ready() {
        let failed = Shown::Failed { text: String::new(), at: None };
        assert!(shows_site(&Shown::Ready, false, false));
        assert!(shows_site(&failed, true, false), "prévia aberta com a conferência de fora falhando: o Parar fica");
        assert!(shows_site(&Shown::Starting, false, true), "leitura falhou: a prévia talvez esteja aberta");
        assert!(!shows_site(&failed, false, false), "sem prévia, o cartão da falha basta");
    }

    /// Pedido (celular ou computador) vai para "Pedidos de acesso"; computador liberado não é celular; os de teste ficam à parte.
    #[test]
    fn account_devices_split_into_requests_phones_and_tests() {
        let devices = parse_devices(json!([
            {"device_id": "old", "name": "iPhone 13", "status": "approved", "created_at": 1.0, "approved_at": 2.0, "last_used": 100.0},
            {"device_id": "new", "name": "iPhone 15", "status": "approved", "created_at": 1.0, "approved_at": 2.0, "last_used": 900.0},
            {"device_id": "never", "name": "Galaxy", "status": "approved", "created_at": 1.0},
            {"device_id": "pc", "name": "casa", "kind": "machine", "status": "approved", "created_at": 1.0},
            {"device_id": "pc-ask", "name": "vps", "kind": "machine", "status": "pending", "created_at": 1.0},
            {"device_id": "ask", "name": "Pixel", "status": "pending", "created_at": 5.0, "install_code": "482 913"},
            {"device_id": "emu1", "name": "sdk_gphone64_x86_64", "status": "approved", "created_at": 1.0, "test": true},
            {"device_id": "emu2", "name": "sdk_gphone64_x86_64", "status": "approved", "created_at": 1.0, "test": true}])).unwrap();
        let groups = account_groups(&devices);
        let ids = |rows: &[&Device]| rows.iter().map(|d| d.device_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&groups.requests), ["pc-ask", "ask"]);
        assert_eq!(ids(&groups.phones), ["new", "old", "never"], "computador fora dos celulares; usado por último primeiro");
        assert_eq!(ids(&groups.tests), ["emu1", "emu2"], "os de teste viram uma linha só, fora dos celulares");
        assert_eq!(groups.requests[1].install_code.as_deref(), Some("482 913"));
    }

    /// Um horário local fixo: "hoje" é o dia de `local_at(_, 0)`.
    fn local_at(hour: u32, day_offset: i64) -> f64 {
        use chrono::TimeZone;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap() + chrono::Duration::days(day_offset);
        chrono::Local.from_local_datetime(&today.and_hms_opt(hour, 0, 0).unwrap()).earliest().unwrap().timestamp() as f64
    }

    /// Cidade com o pino, uso e liberação; o que o serviço não mandou some da legenda, sem pedaço vazio.
    #[test]
    fn phone_legend_shows_what_the_service_sent() {
        crate::i18n::english_in_this_thread(false);
        let now = local_at(12, 0);
        let device = |extra: serde_json::Value| {
            let mut row = json!({"device_id": "a", "name": "iPhone", "status": "approved", "created_at": 1.0});
            row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            parse_devices(json!([row])).unwrap().remove(0)
        };
        let full = device(json!({"city": "Uberlândia, MG", "last_used": now - 300., "approved_at": local_at(12, -3)}));
        let released = released_text(local_at(12, -3), now, false).unwrap();
        assert_eq!(released, "liberado em 27/11");
        assert_eq!(phone_legend(&full, now), vec![vec![Bit::Place("Uberlândia, MG".into())], vec![Bit::Text(tr("connect_used").replace("{when}", "há 5 min"))],
            vec![Bit::Text(released)]]);
        let old = device(json!({"approved_at": now - 60.}));
        assert_eq!(phone_legend(&old, now), vec![vec![Bit::Text(tr("connect_released_today"))]], "serviço antigo: sem cidade nem uso");
        assert!(phone_legend(&device(json!({})), now).is_empty());
    }

    /// A linha dos de teste leva cidade e uso do mais recente e a liberação mais nova, no plural.
    #[test]
    fn tests_row_uses_the_most_recent_one() {
        crate::i18n::english_in_this_thread(false);
        let now = local_at(12, 0);
        let devices = parse_devices(json!([
            {"device_id": "e1", "name": "sdk", "status": "approved", "created_at": 1.0, "approved_at": local_at(8, -2), "last_used": now - 7200., "city": "Campinas, SP", "test": true},
            {"device_id": "e2", "name": "sdk", "status": "approved", "created_at": 1.0, "approved_at": local_at(9, 0), "last_used": now - 3180., "city": "Uberlândia, MG", "test": true},
            {"device_id": "e3", "name": "sdk", "status": "approved", "created_at": 1.0, "test": true}])).unwrap();
        let tests = account_groups(&devices).tests;
        assert_eq!(tests_legend(&tests, now), vec![vec![Bit::Place("Uberlândia, MG".into())],
            vec![Bit::Text(tr("connect_used").replace("{when}", "há 53 min"))], vec![Bit::Text(tr("connect_tests_released_today"))]]);
        assert!(tests_legend(&[], now).is_empty());
        // Um só de teste leva o nome dele, e a legenda no singular.
        assert_eq!(tests_legend(&tests[1..2], now).last(), Some(&vec![Bit::Text(tr("connect_released_today"))]));
    }

    #[test]
    fn request_legend_has_city_when_and_code() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(request_legend(Some("São Paulo, SP"), Some(100.), Some("4F2K"), 110.), vec![vec![Bit::Place("São Paulo, SP".into())],
            vec![Bit::Text(tr("ago_now"))], vec![Bit::Text(tr("connect_request_code").replace("{code}", "4F2K"))]]);
        assert_eq!(request_legend(None, None, Some("4F2K"), 110.).len(), 1, "pedido só desta máquina, de servidor antigo");
    }

    /// No ar: estado e cidade. Desligado: quando e onde foi visto.
    #[test]
    fn machine_legend_says_where_it_is_or_was_seen() {
        crate::i18n::english_in_this_thread(false);
        let list = parse_account(json!({"this": {"machine_id": "a"}, "machines": [
            {"machine_id": "casa", "name": "casa", "host": "casa.j.hangar.dev.br", "online": true, "added": true, "city": "Uberlândia, MG", "last_seen": 990.0},
            {"machine_id": "mac", "name": "mac", "host": "mac.j.hangar.dev.br", "online": false, "added": false, "city": "São Paulo, SP", "last_seen": 1000.0},
            {"machine_id": "old", "name": "old", "host": "old.j.hangar.dev.br", "online": false, "added": false}]})).unwrap();
        let now = 1000. + 6. * 86_400.;
        assert_eq!(machine_legend(&list.machines[0], now), vec![vec![Bit::Online(true)], vec![Bit::Place("Uberlândia, MG".into())]]);
        assert_eq!(machine_legend(&list.machines[1], now), vec![vec![Bit::Online(false)],
            vec![Bit::Text(tr("connect_seen_in").replace("{when}", "há 6 d")), Bit::Place("São Paulo, SP".into())]]);
        assert_eq!(machine_legend(&list.machines[2], now), vec![vec![Bit::Online(false)]], "serviço antigo: só o estado");
    }

    #[test]
    fn machine_saved_with_its_connect_route_is_in_the_list() {
        use crate::api::route::ConnectRoute;
        use crate::app::servers::ServerEntry;
        let saved = |address: &str, connect: Option<&str>| ServerEntry { address: address.into(),
            connect: connect.map(|url| ConnectRoute { url: url.into(), ..ConnectRoute::default() }), ..ServerEntry::default() };
        let host = "casa.jeff.hangar.dev.br";
        // Guardada pelo Tailscale, com o Connect como terceiro caminho: é ela.
        assert!(super::saved_with_connect(&[saved("https://casa.tail1.ts.net", Some("https://Casa.jeff.hangar.dev.br/"))], host));
        assert!(super::saved_with_connect(&[saved("https://casa.jeff.hangar.dev.br", None)], host));
        assert!(!super::saved_with_connect(&[saved("https://casa.tail1.ts.net", Some("https://outra.jeff.hangar.dev.br"))], host));
        assert!(!super::saved_with_connect(&[saved("https://casa.tail1.ts.net", None)], host));
    }

    struct Field { input: Entity<InputState> }

    impl Render for Field {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
    }

    #[gpui::test]
    fn link_form_never_keeps_the_password_after_submit(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| Field { input: cx.new(|cx| InputState::new(window, cx).masked(true)) });
        let input = view.update(cx, |view, _| view.input.clone());
        let taken = cx.update(|window, cx| {
            input.update(cx, |input, cx| input.set_value("segredo", window, cx));
            take_password(&input, window, cx)
        });
        assert_eq!(taken, "segredo");
        assert!(cx.update(|_, cx| input.read(cx).value().to_string()).is_empty());
    }

    #[test]
    fn device_list_handles_empty_and_error_states() {
        let mut list = Remote::<Vec<Device>>::default();
        assert!(matches!(device_view(&list), DeviceView::Loading));
        let seq = list.start();
        assert!(matches!(device_view(&list), DeviceView::Loading));
        list.finish(seq, Err("fora do ar".to_owned()));
        assert!(matches!(device_view(&list), DeviceView::Failed("fora do ar")));
        let seq = list.start();
        list.finish(seq, parse_devices(json!([{"device_id": "a", "name": "Velho", "status": "revoked", "created_at": 1.0, "revoked_at": 2.0}])));
        assert!(matches!(device_view(&list), DeviceView::Empty), "revogado é lápide: não aparece");
        let seq = list.start();
        list.finish(seq, parse_devices(json!([{"device_id": "b", "name": "Pixel", "status": "approved", "created_at": 1.0}])));
        assert!(matches!(device_view(&list), DeviceView::Loaded(rows) if rows.len() == 1 && rows[0].name == "Pixel"));
        // Releitura em curso não apaga a lista da tela.
        list.start();
        assert!(matches!(device_view(&list), DeviceView::Loaded(_)));
    }

    /// O pedido esperando liberação é o que pede ação: vem antes dos liberados. Estado que o app não conhece fica fora.
    #[test]
    fn account_devices_show_pending_first_and_tell_pcs_from_phones() {
        let devices = parse_devices(json!([
            {"device_id": "a1", "name": "iPhone", "status": "approved", "created_at": 1.0, "approved_at": 2.0},
            {"device_id": "b2", "name": "casa", "kind": "machine", "status": "approved", "created_at": 1.0},
            {"device_id": "c3", "name": "Pixel", "kind": "device", "status": "pending", "created_at": 5.0},
            {"device_id": "d4", "name": "Velho", "status": "revoked", "created_at": 1.0},
            {"device_id": "e5", "name": "Futuro", "status": "frozen", "created_at": 1.0},
            {"device_id": "f6", "name": "Tablet", "kind": "watch", "status": "approved", "created_at": 1.0}])).unwrap();
        let shape: Vec<(&str, DeviceKind, DeviceStatus)> = devices.iter().map(|d| (d.device_id.as_str(), d.kind, d.status)).collect();
        assert_eq!(shape, [("c3", DeviceKind::Device, DeviceStatus::Pending), ("a1", DeviceKind::Device, DeviceStatus::Approved),
            ("b2", DeviceKind::Machine, DeviceStatus::Approved), ("f6", DeviceKind::Device, DeviceStatus::Approved)],
            "sem `kind` (serviço antigo) ou com um desconhecido é aparelho");
        assert!(parse_devices(json!({"devices": []})).is_err());
    }

    #[test]
    fn account_device_refusals_have_their_own_text() {
        let text = |code: &str| super::failure_text(&crate::api::Failure { status: Some(403), detail: "do servidor".into(), retry_after: None,
            uncertain: false, code: Some(code.into()) });
        assert_eq!(text("connect_account_machine_pending"), tr_shared("connect_device_waiting_release", &[]));
        assert_eq!(text("connect_account_device_unknown"), text("connect_account_device_revoked"));
        assert_eq!(text("connect_account_machine_revoked"), text("connect_account_machine_unknown"));
        for code in ["connect_account_device_unknown", "connect_account_machine_unknown"] {
            assert!(!text(code).contains("do servidor"), "{code}: frase própria, nos dois idiomas");
        }
    }

    #[test]
    fn preview_form_reads_the_port_and_the_link() {
        assert_eq!(parse_port(" 3000 "), Some(3000));
        for bad in ["", "0", "65536", "porta"] {
            assert_eq!(parse_port(bad), None, "{bad}");
        }
        assert_eq!(parse_preview(json!({"url": "https://a/?hangar_preview=b"})).as_deref(), Ok("https://a/?hangar_preview=b"));
        assert!(parse_preview(json!({})).is_err());
        assert_eq!(open_preview_port(&json!({"preview": {"port": 3000}})), Some(3000));
        assert_eq!(open_preview_port(&json!({"preview": null})), None);
    }

    #[test]
    fn address_preview_follows_the_typed_names_and_identity_reads_the_host() {
        assert_eq!(address_preview(" Casa ", "jefferson"), "casa.jefferson.hangar.dev.br");
        assert_eq!(address_preview("", ""), "notebook.sua-conta.hangar.dev.br");
        assert_eq!(identity_of("notebook.jeffersonfelizardo.hangar.dev.br"), Some(("notebook", "jeffersonfelizardo")));
        assert_eq!(identity_of(""), None);
    }

    #[test]
    fn machine_name_comes_from_the_shown_label_in_the_service_format() {
        assert_eq!(machine_label("Notebook do Jefferson"), "notebook-do-jefferson");
        assert_eq!(machine_label("  casa--pc  "), "casa-pc", "sem `--`, que é do endereço do convidado");
        assert_eq!(machine_label("192.168.0.5"), "192-168-0-5");
        assert_eq!(machine_label(&"a".repeat(40)).len(), 32);
        assert_eq!(machine_label("é"), "", "nada aproveitável fica vazio para a pessoa digitar");
    }

    #[test]
    fn reconnecting_to_the_same_server_keeps_the_form_and_the_phase() {
        let mut kept = super::Connect { entry: Some(super::Entry::Create), saving: true, preview_busy: true,
            linking: Some("casa".to_owned()), answering: Some("x".to_owned()), pruning: true, removing: Some("pc".to_owned()), ..Default::default() };
        kept.status.set(Ok(parse_status(json!({"enabled": false, "running": false, "host": null, "error": null})).unwrap()));
        let kept = kept.carry_over();
        assert_eq!(kept.entry, Some(super::Entry::Create), "o formulário escolhido continua");
        assert!(kept.status.ok().is_some(), "a fase continua até a nova leitura");
        assert!(!kept.saving && !kept.preview_busy && kept.linking.is_none() && kept.answering.is_none() && !kept.pruning && kept.removing.is_none(),
            "resposta da conexão anterior não chega: nada fica travado esperando por ela");
    }

    /// Com o navegador aberto num vínculo.
    fn linking() -> super::Connect {
        let mut connect = super::Connect { google: Some(super::LoginPort(tokio::spawn(std::future::pending()))), google_seq: 2, ..Default::default() };
        connect.approval.set(Ok(Some(settings(None))));
        connect
    }

    fn settings(google: Option<&str>) -> super::AccountSettings {
        serde_json::from_value(json!({"require_approval": false, "has_password": true, "google_available": true,
            "google": google.map(|email| json!({"email": email, "removable": true}))})).unwrap()
    }

    #[tokio::test]
    async fn a_linked_google_updates_the_settings_and_a_taken_one_changes_nothing() {
        let mut connect = linking();
        assert!(connect.google_answered(2, Ok(super::GoogleLink::Linked(settings(Some("ana@gmail.com"))))));
        assert_eq!(connect.approval.ok(), Some(&Some(settings(Some("ana@gmail.com")))));
        assert!(connect.google.is_none() && connect.google_error.is_none());

        let mut connect = linking();
        assert!(connect.google_answered(2, Ok(super::GoogleLink::Taken { taken: "bia@gmail.com".into() })));
        assert_eq!(connect.approval.ok(), Some(&Some(settings(None))));
        assert_eq!(connect.google_error, Some(tr_shared("connect_google_taken", &[("email", "bia@gmail.com")])));
    }

    #[tokio::test]
    async fn a_dropped_link_never_answers() {
        let linked = || Ok(super::GoogleLink::Linked(settings(Some("ana@gmail.com"))));
        let mut other = linking();
        assert!(!other.google_answered(1, linked()) && other.google.is_some(), "resposta do pedido cancelado antes deste");
        other.leave_google();
        let mut unlinked = linking();
        unlinked.saved(Ok(json!({"enabled": false, "running": false, "host": null, "error": null})), false);
        for mut connect in [other, unlinked, linking().carry_over()] {
            assert!(!connect.google_answered(2, linked()));
            assert!(connect.approval.ok().is_none_or(|kept| *kept == Some(settings(None))), "a conta de agora fica como estava");
        }
    }

    fn refused(code: &str) -> Result<serde_json::Value, crate::api::Failure> {
        Err(crate::api::Failure { status: Some(502), detail: "x".into(), retry_after: None, uncertain: false, code: Some(code.into()) })
    }

    fn status(enabled: bool, running: bool, host: Option<&str>) -> super::Status {
        parse_status(json!({"enabled": enabled, "running": running, "host": host, "error": null})).unwrap()
    }

    #[test]
    fn turning_on_again_always_signs_in_even_after_choosing_create() {
        let mut connect = super::Connect { entry: Some(super::Entry::Create), ..Default::default() };
        connect.status.set(Ok(status(false, false, Some("mesa.conta.hangar.dev.br"))));
        assert_eq!(connect.shown_entry(), super::Entry::Login, "\"Ligar de novo\" é o formulário de entrar");
        connect.status.set(Ok(status(false, false, None)));
        assert_eq!(connect.shown_entry(), super::Entry::Create);
    }

    #[test]
    fn what_is_sent_is_what_the_preview_shows() {
        assert_eq!(super::service_name("  Casa-01 "), "casa-01");
        assert_eq!(address_preview("Casa-01", "Jefferson"), "casa-01.jefferson.hangar.dev.br");
    }

    #[test]
    fn account_machines_are_polled_only_while_a_link_waits() {
        let mut connect = super::Connect::default();
        let links = |stage: &str| Ok(json!([{"machine_id": "casa", "stage": stage, "peer": null, "code": null, "message": null}]));
        for (stage, polled) in [("requesting", true), ("waiting_approval", true), ("linked", false), ("failed", false)] {
            connect.links_read(links(stage));
            assert_eq!(connect.linking_in_progress(), polled, "{stage}");
        }
    }

    #[test]
    fn a_failed_machines_read_keeps_the_last_good_list() {
        let mut connect = super::Connect::default();
        let good = parse_account(json!({"this": {"machine_id": "a", "host": "a.j.hangar.dev.br"},
            "machines": [{"machine_id": "casa", "name": "casa", "host": "casa.j.hangar.dev.br", "online": true, "added": false}]}));
        let first = connect.machines.start();
        assert!(connect.machines_read(first, good));
        let second = connect.machines.start();
        assert!(connect.machines_read(second, Err("sem rede".into())));
        assert_eq!(connect.machines.ok().map(|list| list.machines.len()), Some(1), "a lista boa fica");
        assert_eq!(connect.machines_error.as_deref(), Some("sem rede"));
        assert!(!connect.machines.loading);

        let mut empty = super::Connect::default();
        let seq = empty.machines.start();
        empty.machines_read(seq, Err("sem rede".into()));
        assert!(matches!(empty.machines.value, Some(Err(_))) && empty.machines_error.is_none(), "sem lista, o erro ocupa o lugar");
    }

    #[test]
    fn account_created_but_not_linked_turns_the_form_into_sign_in() {
        let mut connect = super::Connect { entry: Some(super::Entry::Create), saving: true, ..Default::default() };
        assert_eq!(connect.saved(refused("connect_account_created_link_failed"), true), None);
        assert_eq!(connect.entry, Some(super::Entry::Login), "criar de novo daria nome já usado");
        assert!(!connect.saving && connect.error.is_some());

        let mut other = super::Connect { entry: Some(super::Entry::Create), ..Default::default() };
        other.saved(refused("connect_account_taken"), true);
        assert_eq!(other.entry, Some(super::Entry::Create), "outra recusa não troca o formulário");
    }

    #[test]
    fn email_is_read_again_after_reconnecting_or_switching_server() {
        let mut connect = super::Connect::default();
        assert!(connect.email_unread(), "servidor novo: a rodada lê");
        connect.email.start();
        assert!(!connect.email_unread(), "pedido em voo");
        // Religar ao mesmo servidor descarta a resposta em voo: sem soltar o pedido, ficaria carregando para sempre.
        let connect = connect.carry_over();
        assert!(connect.email_unread());
    }

    #[test]
    fn link_form_is_checked_before_the_password_leaves_the_field() {
        assert_eq!(super::link_fields_error("jeff", false, "pc", Some("jeff@")), Some(tr_shared("connect_email_invalid", &[])));
        assert_eq!(super::link_fields_error("jeff", true, "pc", None), Some(super::tr("connect_fields_required")));
        assert_eq!(super::link_fields_error("jeff", false, "pc", Some("a@b.co")), None);
        assert_eq!(super::link_fields_error("jeff", false, "pc", None), None, "entrar não pede e-mail");
    }

    #[test]
    fn creating_without_an_answer_says_the_account_may_exist() {
        let mut connect = super::Connect { entry: Some(super::Entry::Create), saving: true, ..Default::default() };
        assert_eq!(connect.saved(Err(Failure { uncertain: true, ..Failure::local("delivery_uncertain") }), true), None);
        assert_eq!(connect.error, Some(super::tr("connect_error_account_maybe_created")));
        assert_eq!(connect.entry, Some(super::Entry::Login), "criar de novo poderia dar nome já usado");

        // Vale o pedido enviado, não o formulário na tela: entrar sem resposta não fala de conta criada.
        let mut login = super::Connect { entry: Some(super::Entry::Create), ..Default::default() };
        login.saved(Err(Failure::local("network_error")), false);
        assert_ne!(login.error, Some(super::tr("connect_error_account_maybe_created")));
    }

    #[test]
    fn unlinking_forgets_the_account_machines_and_the_link_requests() {
        let mut connect = super::Connect::default();
        connect.machines.set(parse_account(json!({"this": {"machine_id": "a", "host": "a.j.hangar.dev.br"}, "machines": []})));
        connect.links_read(Ok(json!([{"machine_id": "casa", "stage": "linked", "peer": null, "code": null, "message": null}])));
        let unlinked = json!({"enabled": false, "running": false, "host": null, "error": null});
        assert_eq!(connect.saved(Ok(unlinked), false), Some(Phase::Unlinked));
        assert!(connect.machines.ok().is_none() && connect.links.is_empty());
    }

    #[test]
    fn link_requests_log_only_when_reading_starts_failing_or_comes_back() {
        let mut connect = super::Connect::default();
        let ok = || Ok(json!([{"machine_id": "casa", "stage": "waiting_approval", "peer": null, "code": null, "message": null}]));
        assert_eq!(connect.links_read(ok()), None);
        let first = connect.links_read(refused("connect_service_unreachable")).expect("a primeira falha vai ao log");
        assert!(first.contains("connect_links_unreadable"));
        assert_eq!(connect.links_read(refused("connect_service_unreachable")), None, "falha repetida não repete a linha");
        assert_eq!(connect.links.len(), 1, "a tela fica com a última leitura boa");
        assert!(connect.links_read(ok()).is_some_and(|line| line.contains("connect_links_recovered")));
    }

    #[test]
    fn account_list_reads_this_machine_and_the_others() {
        let list = parse_account(json!({"this": {"machine_id": "notebook", "host": "notebook.j.hangar.dev.br"},
            "machines": [{"machine_id": "casa", "name": "casa", "host": "casa.j.hangar.dev.br", "online": false, "added": false}]})).unwrap();
        assert_eq!(list.this.machine_id, "notebook");
        assert_eq!(list.machines[0].name, "casa");
        assert!(!list.machines[0].online && !list.machines[0].added);
        assert!(parse_account(json!({"machines": []})).is_err(), "sem a máquina atual não passa por lista");
        assert_eq!(parse_links(json!([{"machine_id": "casa", "stage": "waiting_approval", "peer": null, "code": null, "message": null}])).unwrap()[0].stage, "waiting_approval");
    }

    #[test]
    fn linked_and_starting_is_not_ready() {
        let at = |running: bool, enabled: bool, host: Option<&str>| {
            phase(&parse_status(json!({"enabled": enabled, "running": running, "host": host, "error": null})).unwrap())
        };
        assert_eq!(at(false, false, None), Phase::Unlinked);
        assert_eq!(at(false, false, Some("mesa.conta.connect.hangar.dev.br")), Phase::Stopped);
        assert_eq!(at(true, false, Some("mesa.conta.connect.hangar.dev.br")), Phase::Starting);
        assert_eq!(at(true, true, Some("mesa.conta.connect.hangar.dev.br")), Phase::Ready);
        assert!(parse_status(json!({"enabled": true})).is_err(), "formato antigo não passa por ligado");
    }

    fn linked(running: bool, enabled: bool, stage: Option<ConnectStage>) -> Status {
        Status { enabled, running, host: Some("mesa.conta.hangar.dev.br".into()), error: None, stage, link_session: false }
    }

    #[test]
    fn connect_status_reads_the_stage() {
        let read = |stage: serde_json::Value| parse_status(json!({"enabled": false, "running": true, "host": "a.b.hangar.dev.br", "stage": stage})).unwrap().stage;
        assert_eq!(read(json!({"step": "downloading_caddy", "done_bytes": 12, "total_bytes": 40})), Some(ConnectStage::downloading(12, Some(40))));
        assert_eq!(read(json!({"step": "failed", "code": "connect_tunnel_down", "at": "tunnel_login"})),
            Some(ConnectStage { at: Some(ConnectStep::TunnelLogin), ..ConnectStage::failed("connect_tunnel_down") }));
        assert_eq!(read(json!({"step": "warp_drive"})).map(|stage| stage.step), Some(ConnectStep::Unknown), "passo de servidor mais novo");
        assert_eq!(read(json!(3)), None, "passo ilegível não derruba o estado");
        assert_eq!(parse_status(json!({"enabled": false, "running": false})).unwrap().stage, None, "servidor antigo");
    }

    #[test]
    fn the_session_link_is_known_only_from_the_status_read() {
        let read = |value: serde_json::Value| parse_status(value).unwrap();
        assert!(read(json!({"enabled": false, "running": false, "link_session": true})).link_session);
        assert!(!read(json!({"enabled": false, "running": false})).link_session, "servidor antigo só tem o formulário de senha");

        let mut connect = super::Connect { saving: true, by_session: true, ..Default::default() };
        connect.status.set(Ok(read(json!({"enabled": true, "running": true, "host": "mesa.conta.hangar.dev.br", "link_session": true}))));
        connect.saved(Ok(json!({"enabled": false, "running": false})), false);
        assert!(connect.status.ok().unwrap().link_session, "a resposta de desligar não traz o campo e não tira a entrada pelo e-mail");
        assert!(!connect.saving && !connect.by_session);
    }

    #[test]
    fn a_server_waiting_for_the_account_is_told_from_other_refusals() {
        let blocked = |code: &str| super::account_blocked(&refused(code).unwrap_err());
        assert!(blocked("connect_account_machine_pending") && blocked("connect_account_machine_revoked"));
        assert!(!blocked("connect_not_linked"));
    }

    #[test]
    fn a_refused_session_link_goes_back_to_the_sign_in() {
        let mut connect = super::Connect { saving: true, by_session: true, ..Default::default() };
        connect.status.set(Ok(status(false, false, None)));
        assert!(connect.saved(refused("connect_machine_taken"), false).is_none());
        assert!(connect.entry.is_none() && !connect.by_session, "sem formulário de senha no lugar da entrada");
        assert!(connect.error.is_some());
    }

    /// Enquanto liga, a lista dos passos ocupa o lugar do cartão, também na fase já ligada (certificado, conferência).
    #[test]
    fn connect_card_follows_the_stage() {
        crate::i18n::english_in_this_thread(false);
        let at = |step| Some(ConnectStage::at(step));
        let unlinked = Status { host: None, ..linked(false, false, at(ConnectStep::SigningIn)) };
        assert_eq!(shown(&unlinked), Shown::Steps { at: 0, download: None }, "conta e registro com o pedido ainda em voo");
        assert_eq!(shown(&linked(true, false, Some(ConnectStage::downloading(5, Some(9))))),
            Shown::Steps { at: 2, download: Some((5, Some(9))) });
        assert_eq!(shown(&linked(true, true, at(ConnectStep::Certificate))), Shown::Steps { at: 5, download: None });
        assert_eq!(shown(&linked(true, true, at(ConnectStep::CheckingOutside))), Shown::Steps { at: 6, download: None });
        assert_eq!(shown(&linked(true, true, at(ConnectStep::Ready))), Shown::Ready);
        assert_eq!(shown(&linked(true, true, None)), Shown::Ready, "servidor antigo, sem passo");
        assert_eq!(shown(&linked(true, false, at(ConnectStep::Unknown))), Shown::Starting, "passo desconhecido cai no ligando de sempre");
        assert_eq!(shown(&linked(true, false, at(ConnectStep::Ready))), Shown::Starting, "túnel caiu depois de pronto");
        assert_eq!(shown(&linked(false, false, None)), Shown::Stopped);
        assert_eq!(shown(&Status { host: None, ..linked(false, false, None) }), Shown::Unlinked);

        // O passo em que parou é o que o servidor diz; sem ele (servidor antigo), só o erro.
        let failed = |running, enabled, code: &str, at| shown(&linked(running, enabled, Some(ConnectStage { at, ..ConnectStage::failed(code) })));
        assert_eq!(failed(false, false, "connect_download_failed", Some(ConnectStep::DownloadingCaddy)),
            Shown::Failed { text: tr_shared("connect_failed_download", &[]), at: Some(ConnectStep::DownloadingCaddy) });
        assert_eq!(failed(true, true, "connect_outside_unreachable", Some(ConnectStep::CheckingOutside)),
            Shown::Failed { text: tr_shared("connect_failed_outside", &[]), at: Some(ConnectStep::CheckingOutside) }, "pronto por dentro, parou na conferência");
        assert_eq!(failed(false, false, "connect_start_failed", None), Shown::Failed { text: tr_shared("connect_failed_start", &[]), at: None });
        assert_eq!(failed(false, false, "connect_from_the_future", Some(ConnectStep::Unknown)),
            Shown::Failed { text: tr_shared("connect_failed_generic", &[]), at: None }, "código e passo novos: o genérico, sem passo");
        let unlinked_failed = Status { host: None, ..linked(false, false, Some(ConnectStage::failed("connect_download_failed"))) };
        assert_eq!(shown(&unlinked_failed), Shown::Unlinked, "sem ligação não há o que tentar de novo");
    }

    #[test]
    fn connect_stage_codes_have_their_own_text() {
        let table = [
            ("connect_download_failed", "connect_failed_download"), ("connect_binary_hash", "connect_failed_binary"),
            ("connect_binary_missing", "connect_failed_binary"), ("connect_binary_write_failed", "connect_failed_write"),
            ("connect_private_failed", "connect_failed_write"), ("connect_path_invalid", "connect_failed_write"),
            ("connect_platform_unsupported", "connect_failed_platform"), ("connect_program_blocked", "connect_failed_program_blocked"),
            ("connect_program_missing", "connect_failed_program_missing"), ("connect_start_failed", "connect_failed_start"),
            ("connect_leftover_alive", "connect_failed_start"), ("connect_child_failed", "connect_failed_start"),
            ("connect_child_down", "connect_failed_start"), ("connect_taskkill_missing", "connect_failed_start"),
            ("connect_state_unreadable", "connect_failed_start"), ("connect_service_invalid", "connect_failed_start"),
            ("connect_tunnel_login_refused", "connect_failed_tunnel_login"), ("connect_tunnel_proxy_refused", "connect_failed_tunnel_proxy"),
            ("connect_tunnel_down", "connect_failed_tunnel_down"), ("connect_certificate_timeout", "connect_failed_certificate"),
            ("connect_outside_unreachable", "connect_failed_outside"), ("connect_port_is_main", "connect_failed_port"),
            ("connect_port_busy", "connect_failed_port"),
        ];
        for (code, key) in table {
            assert_eq!(stage_failure(code), Some(key), "{code}");
        }
        assert_eq!(stage_failure("connect_login_refused"), None, "recusa da conta tem frase própria");
        // A recusa do pedido de ligar com código de passo sai traduzida, não com a frase do servidor.
        crate::i18n::english_in_this_thread(false);
        let refused = Failure { code: Some("connect_port_is_main".into()), ..Failure::local("porta 8768 é a do servidor") };
        assert_eq!(failure_text(&refused), tr_shared("connect_failed_port", &[]));
        let refused = Failure { code: Some("connect_link_insecure".into()), ..Failure::local("connect_link_insecure") };
        assert_eq!(failure_text(&refused), tr_shared("integrations_validation_url_insecure", &[]));
    }

    #[test]
    fn connect_download_shows_megabytes() {
        const MIB: u64 = 1024 * 1024;
        crate::i18n::english_in_this_thread(false);
        assert_eq!(download_progress(12 * MIB, Some(40 * MIB)), Some((30., "12,0 de 40,0 MB".to_owned())));
        crate::i18n::english_in_this_thread(true);
        assert_eq!(download_progress(MIB / 2, Some(40 * MIB)).map(|(_, text)| text), Some("0.5 of 40.0 MB".to_owned()));
        assert_eq!(download_progress(12 * MIB, None), None, "sem o tamanho não há barra nem conta");
        assert_eq!(download_progress(0, Some(0)), None);
    }

    #[test]
    fn connect_step_labels_come_from_the_step() {
        crate::i18n::english_in_this_thread(false);
        assert_eq!(step_label(ConnectStep::DownloadingCaddy), Some("Baixando o Caddy".to_owned()));
        for step in LINK_STEPS {
            assert!(step_label(step).is_some_and(|label| !label.starts_with("connect_step_")), "{step:?}");
        }
        assert_eq!(step_label(ConnectStep::Unknown), None);
    }

    /// Ligando, o estado é lido a cada volta de 1 s; parado, pronto ou com erro, só na leitura completa.
    #[test]
    fn connect_polls_fast_only_while_linking() {
        let with = |status: Status, saving: bool| {
            let mut connect = super::Connect { saving, ..Default::default() };
            connect.status.set(Ok(status));
            connect.polls_fast()
        };
        assert!(with(Status { host: None, ..linked(false, false, None) }, true), "pedido de ligar em voo");
        assert!(with(linked(true, false, None), false), "subindo, servidor antigo");
        assert!(with(linked(true, true, Some(ConnectStage::at(ConnectStep::Certificate))), false));
        assert!(!with(linked(true, true, Some(ConnectStage::at(ConnectStep::Ready))), false));
        assert!(!with(linked(false, false, Some(ConnectStage::failed("connect_download_failed"))), false));
        assert!(!with(linked(false, false, None), false));
        assert!(!super::Connect::default().polls_fast(), "estado ainda não lido");
    }
}
