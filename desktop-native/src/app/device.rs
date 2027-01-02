//! Páginas Geral, Diário de uso e Sobre. Idioma e moeda são deste computador (mesmo arquivo da Aparência);
//! cotação, diário e atualização vêm do servidor conectado, em pedidos numerados: resposta de pedido anterior
//! ao último é descartada. O que a tela mostra é preparado na chegada da resposta, nunca no desenho.
use super::*;
use super::settings::{Page, SettingsPage, segments, settings_alert_banner, settings_box};
use crate::appearance::{self, Currency, DeliveryMode, Language};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::checkbox::Checkbox;
use crate::update::confirm::{Acceptance, Launch};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use chrono::{DateTime, Utc};
use crate::api::route::{RouteKind, route_kind};

/// Um pedido ao servidor e o último resultado: carregando, erro, vazio e com dados saem daqui.
pub(super) struct Remote<T> { pub(super) value: Option<Result<T, String>>, pub(super) loading: bool, pub(super) seq: u64 }

impl<T> Default for Remote<T> {
    fn default() -> Self { Self { value: None, loading: false, seq: 0 } }
}

impl<T> Remote<T> {
    pub(super) fn start(&mut self) -> u64 { self.seq += 1; self.loading = true; self.seq }
    /// Guarda o resultado só se ele for do último pedido.
    pub(super) fn finish(&mut self, seq: u64, value: Result<T, String>) -> bool {
        if seq != self.seq { return false; }
        (self.loading, self.value) = (false, Some(value));
        true
    }
    /// Como `finish`, para a releitura automática: a que falhou deixa o que já se leu, e o erro dela volta para o diário.
    pub(super) fn refresh(&mut self, seq: u64, value: Result<T, String>) -> Result<bool, String> {
        match value {
            Err(error) if seq == self.seq && self.ok().is_some() => { self.loading = false; Err(error) }
            value => Ok(self.finish(seq, value)),
        }
    }
    pub(super) fn ok(&self) -> Option<&T> { self.value.as_ref()?.as_ref().ok() }
    /// O erro do último pedido; enquanto outro corre, nenhum.
    pub(super) fn failed(&self) -> Option<String> { self.value.as_ref()?.as_ref().err().filter(|_| !self.loading).cloned() }
    /// Valor que chegou por outro caminho e é mais novo que qualquer pedido em voo: esse pedido passa a ser descartado.
    pub(super) fn set(&mut self, value: Result<T, String>) { self.seq += 1; (self.loading, self.value) = (false, Some(value)); }
    /// Volta ao vazio sem reusar o número: a resposta do pedido em voo passa a ser descartada.
    pub(super) fn reset(&mut self) { self.seq += 1; (self.loading, self.value) = (false, None); }
}

#[derive(serde::Deserialize)]
struct Channel { branch: String, checkout_branch: String, last_branch: String }

fn record_channel_404(path: &std::path::Path, saved: bool) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "[{}] update_channel.failed route=/api/update-channel method={} status=404",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), if saved { "PUT" } else { "GET" })
}

fn record_channel_404_or_report(path: &std::path::Path, saved: bool, report: impl FnOnce(std::io::Error)) {
    if let Err(error) = record_channel_404(path, saved) { report(error); }
}

#[derive(Default)]
struct ChannelEditor {
    request: Remote<()>,
    current: Option<Channel>,
    enabled: bool,
    draft: String,
    applied: bool,
    unsupported: bool,
}

impl ChannelEditor {
    fn receive_unsupported(&mut self, seq: u64, saved: bool, message: String) -> bool {
        if saved { return self.receive(seq, true, Err(message)); }
        if !self.request.finish(seq, Ok(())) { return false; }
        self.unsupported = true;
        self.current = None;
        self.applied = false;
        true
    }
    fn after_update(&mut self) { self.applied = false; self.request.reset(); }
    fn target(&self) -> &str { if self.enabled { self.draft.trim() } else { "" } }
    fn is_dirty(&self) -> bool {
        self.current.as_ref().is_some_and(|current| {
            let enabled = !current.branch.is_empty();
            self.enabled != enabled || current.branch != self.target()
        })
    }
    fn blocks_update(&self) -> bool {
        self.request.loading || self.is_dirty()
    }
    fn receive(&mut self, seq: u64, saved: bool, result: Result<Channel, String>) -> bool {
        let preserve_draft = !saved && self.is_dirty();
        if !self.request.finish(seq, result.as_ref().map(|_| ()).map_err(Clone::clone)) { return false; }
        if let Ok(channel) = result {
            self.unsupported = false;
            if !preserve_draft {
                self.enabled = !channel.branch.is_empty();
                self.draft = if self.enabled { channel.branch.clone() } else { channel.last_branch.clone() };
            }
            self.current = Some(channel);
            self.applied = saved;
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Level { Ok, Warn, Error }

struct DiaryLine { when: String, event: String, context: String, level: Level }

/// `missing`: servidor anterior à rota do diário; não é falha, só não há o que mostrar.
pub(super) struct Diary { days: u64, bytes: u64, keep: u64, lines: Vec<DiaryLine>, missing: bool }

pub(super) struct ServerVersion { version: String, local: bool, ts: Option<String>, channel: String }

/// Onde está a atualização que este app mandou (ou achou rodando).
#[derive(Clone, PartialEq)]
enum Run { Starting, Uncertain, Running { step: u64, total: u64, text: String }, Restarting, Done { ok: bool, text: String } }

/// Teto do texto da pessoa no relatório; acima disso o servidor recusa o relatório inteiro.
const REPORT_TEXT_MAX: usize = 2000;
/// Altura da lista "Últimos eventos": a mesma no PWA e no Expo.
const DIARY_LINES_MAX: f32 = 420.;

/// A roda fica na lista quando ela transborda e ainda rola nessa direção (deslocamento entre `-max` e 0).
fn lines_take_wheel(before: f32, delta: f32, max: f32) -> bool {
    max > 0. && (delta > 0. && before < 0. || delta < 0. && before > -max)
}

/// Relatório de diagnóstico (`POST /api/diag/report`), um por máquina: o envio em curso ou o desfecho do último.
/// `code`: o da primeira máquina que deu certo, que junta as outras; `missed`: as que não foram, com o rótulo.
#[derive(Clone, Debug, PartialEq)]
/// `token`: a assinatura do grupo que o primeiro relatório recebeu, para o reenvio entrar no mesmo código.
/// `ids`: as máquinas do envio, para saber se a escolha de agora ainda é a dele.
enum Report { Sending, Done { code: Option<String>, diary_sent: bool, copied: bool, missed: Vec<Missed>, ids: Vec<String>, token: Option<String> } }

/// O que o botão faz agora, igual ao `diagReportNext` do core: envio novo quando a escolha mudou ou o envio
/// expirou, só as que falharam com a mesma escolha, nada quando elas não entrariam no código (sem assinatura).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next { Send, Resend, Nothing }

fn report_next(report: Option<&Report>, targets: &[String]) -> Next {
    if targets.is_empty() { return Next::Nothing; }
    let Some(Report::Done { code, missed, ids, token, .. }) = report else { return Next::Send };
    if ids.len() != targets.len() || targets.iter().any(|t| !ids.contains(t)) { return Next::Send; }
    if missed.iter().any(|(_, _, o)| matches!(o, Outcome::Failed { retry: true, .. })) {
        // Com código e sem assinatura, as que faltam não entram nele, e outro envio também não as juntaria.
        return if code.is_some() && token.is_none() { Next::Nothing } else { Next::Resend };
    }
    // Expirado: um envio novo junta.
    if missed.iter().any(|(_, _, o)| matches!(o, Outcome::Failed { code, .. } if code == "diag_report_group_unknown")) { Next::Send } else { Next::Nothing }
}

/// O receptor não juntou a máquina ao código do envio; o servidor dela está bem.
const UNGROUPED: &str = "diag_report_ungrouped";

/// Máquina que não foi: id da entrada (para o reenvio), rótulo e desfecho.
type Missed = (String, String, Outcome);

/// O desfecho de uma máquina.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Outcome { Sent { code: String, diary_sent: bool }, Failed { code: String, retry: bool } }

/// O erro costuma estar noutra máquina da pessoa (a VM, não o PC de onde ela envia): o padrão é mandar de todas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum ReportScope { #[default] All, This, Pick }

/// `base`: o envio de que isto faz parte (código, diário, máquinas); no reenvio, o anterior.
fn report_done(results: Vec<Missed>, base: Base, token: Option<String>) -> Report {
    let (code, diary, ids) = base;
    let code = code.or_else(|| results.iter().find_map(|(_, _, o)| match o { Outcome::Sent { code, .. } => Some(code.clone()), _ => None }));
    let diary_sent = diary && results.iter().all(|(_, _, o)| !matches!(o, Outcome::Sent { diary_sent: false, .. }));
    let missed = results.into_iter().filter(|(_, _, o)| matches!(o, Outcome::Failed { .. })).collect();
    Report::Done { code, diary_sent, copied: false, missed, ids, token }
}
type Base = (Option<String>, bool, Vec<String>);

/// `group`: o código do envio que a máquina devia confirmar; servidor antigo grava avulso e não o devolve.
fn report_outcome(result: Result<Value, Failure>, group: Option<&str>) -> Outcome {
    let failed = |code: &str| Outcome::Failed { code: code.to_owned(), retry: true };
    match result {
        // Servidor antigo nem devolve o campo; o atual devolve `group: null` quando foi o receptor que não agrupou.
        Ok(value) if group.is_some() && value.get("group").and_then(Value::as_str) != group =>
            Outcome::Failed { code: if value.get("group").is_some() { UNGROUPED } else { "group_unsupported" }.into(), retry: false },
        Ok(value) => match value.get("code").and_then(Value::as_str).filter(|code| !code.is_empty()) {
            Some(code) => Outcome::Sent { code: code.to_owned(), diary_sent: value.get("diary").and_then(Value::as_str) == Some("sent") },
            None => failed("unexpected"),
        },
        // Servidor anterior à rota: repetir não muda nada, o caminho é baixar o diário.
        Err(error) if error.status == Some(404) => Outcome::Failed { code: "HTTP 404".into(), retry: false },
        Err(error) if error.status == Some(429) => failed("diag_report_rate_limited"),
        // A assinatura do envio venceu: repetir nele não adianta.
        Err(error) if error.code.as_deref() == Some("diag_report_group_unknown") => Outcome::Failed { code: "diag_report_group_unknown".into(), retry: false },
        Err(error) => match (error.code, error.status) {
            (Some(code), _) => failed(&code),
            (None, Some(status)) => failed(&format!("HTTP {status}")),
            (None, None) => failed("network"),
        },
    }
}

/// Texto da falha, no idioma de agora; sem repetição é o servidor anterior à rota.
fn report_failure_text(code: &str, retry: bool) -> String {
    match code {
        "diag_report_group_unknown" => tr("settings_diary_report_expired"),
        UNGROUPED => tr("settings_diary_report_ungrouped"),
        _ if !retry => tr("settings_diary_report_unsupported"),
        "diag_report_rate_limited" => tr("settings_diary_report_rate_limited"),
        "diag_report_unreachable" => tr("settings_diary_report_unreachable"),
        code => tr("settings_diary_report_failed").replace("{code}", code),
    }
}

#[derive(Default)]
pub(super) struct Device {
    rate: Remote<Option<f64>>,
    diary: Remote<Diary>,
    report: Option<Report>,
    report_scope: ReportScope,
    /// Marcadas no "Escolher", por id da entrada; ausente = só a ativa vem marcada.
    report_picked: HashMap<String, bool>,
    report_input: Option<Entity<TextareaState>>,
    _report_subscription: Option<Subscription>,
    /// Caminho gravado (ou o erro). `saving`: o arquivo já tem destino e está vindo do servidor.
    download: Remote<String>,
    saving: bool,
    about: Remote<ServerVersion>,
    channel: ChannelEditor,
    channel_input: Option<Entity<InputState>>,
    _channel_subscription: Option<Subscription>,
    /// Resultado da última procura: quantas mudanças há (0 = em dia).
    search: Option<Result<usize, String>>,
    searching: bool,
    /// Lendo avisos e novidades antes do "Atualizar?" (Sobre e Servidores).
    pub(super) notes_loading: bool,
    run: Option<Run>,
    run_seq: u64,
    run_task: Option<JoinHandle<()>>,
    /// A atualização em curso já apareceu como "rodando": o próximo "pronto" é o desfecho dela.
    saw_running: bool,
    /// Marca do estado lido antes do clique: "pronto" com a mesma marca é o desfecho de uma atualização anterior.
    baseline_ts: Option<String>,
    diary_scroll: ScrollHandle,
    pub(super) status: super::status::StatusPage,
}

impl Drop for Device {
    fn drop(&mut self) { if let Some(task) = self.run_task.take() { task.abort(); } }
}

impl Device {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Hangar>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("settings_channel_branch_placeholder")));
        let sub = cx.subscribe_in(&input, window, |this: &mut Hangar, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                if this.device.channel.draft != value {
                    this.device.channel.draft = value;
                    this.device.channel.applied = false;
                    this.sync_channel_update_guard(cx);
                    cx.notify();
                }
            }
        });
        let report = cx.new(|cx| TextareaState::new(window, cx).rows(3).placeholder(tr("settings_diary_report_text_placeholder")));
        // O contador do teto e o botão dependem do texto: a página redesenha a cada mudança.
        let report_sub = cx.subscribe(&report, |_: &mut Hangar, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); });
        let mut device = Self::default();
        device.channel_input = Some(input);
        device._channel_subscription = Some(sub);
        device.report_input = Some(report);
        device._report_subscription = Some(report_sub);
        device
    }
    fn rate_value(&self) -> Option<f64> { self.rate.ok().copied().flatten() }
    pub(super) fn run_active(&self) -> bool { self.run.as_ref().is_some_and(|run| !matches!(run, Run::Done { .. })) }
}

pub(super) enum DeviceReply {
    Rate(u64, Result<Value, Failure>),
    Diary(u64, Result<Value, Failure>),
    Downloaded(u64, Result<PathBuf, String>),
    About(u64, bool, Result<Value, Failure>),
    Channel(u64, bool, Result<Value, Failure>),
    Started(u64, Launch),
    Tick(u64, Result<Value, Failure>),
    /// Um evento da conexão da página Status, pela geração dela.
    Status(u64, super::status::Feed),
    Report(Vec<Missed>, Base, Option<String>),
}

/// Valor em dólar na moeda escolhida. Real sem cotação fica em dólar.
pub(super) fn money(usd: f64, currency: Currency, rate: Option<f64>) -> String {
    let (symbol, value) = match (currency, rate) { (Currency::Brl, Some(rate)) => ("R$", usd * rate), _ => ("US$", usd) };
    // ponytail: sem separador de milhar; custo por sessão raramente passa de mil.
    format!("{symbol} {}", format!("{value:.2}").replace('.', &tr("decimal")))
}

pub(super) fn size_text(bytes: u64) -> String {
    let (value, unit) = match bytes { b if b >= 1 << 20 => (b as f64 / (1 << 20) as f64, "MB"), b if b >= 1 << 10 => (b as f64 / 1024., "KB"), b => (b as f64, "B") };
    let text = if unit == "B" { format!("{value:.0}") } else { format!("{value:.1}").replace('.', &tr("decimal")) };
    format!("{text} {unit}")
}

fn text_of(value: &Value) -> Option<String> {
    match value { Value::String(s) if !s.is_empty() => Some(s.clone()), Value::Number(n) => Some(n.to_string()), _ => None }
}

/// "2026-09-24T14:37:12-03:00" → "24/09 14:37:12", no relógio de quem gravou. Fora do formato, traços.
fn when(ts: &str) -> String {
    let (Some(date), Some(time)) = (ts.get(..10), ts.get(11..19)) else { return "--/-- --:--:--".into() };
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() != 3 || time.len() != 8 { return "--/-- --:--:--".into(); }
    format!("{}/{} {time}", parts[2], parts[1])
}

/// O contexto de uma linha, como no web: o código HTTP só quando não deu certo.
fn diary_line(value: &Value) -> DiaryLine {
    let field = |name: &str| value.get(name).and_then(text_of);
    let level = match field("nivel").as_deref() { Some("aviso") => Level::Warn, Some("erro") => Level::Error, _ => Level::Ok };
    let platform = field("so").map(|so| [Some(so), field("navegador"), field("vista"), field("tela_px")].into_iter().flatten().collect::<Vec<_>>().join(" · "));
    let code = field("codigo").filter(|_| level != Level::Ok).map(|c| format!("#{c}"));
    let context = [field("detalhe"), platform, field("sessao"), field("tela"), code, field("ms").map(|ms| format!("{ms}ms"))]
        .into_iter().flatten().collect::<Vec<_>>().join(" · ");
    DiaryLine { when: when(&field("ts").unwrap_or_default()), event: field("evento").unwrap_or_else(|| "?".into()), context, level }
}

fn parse_diary(value: &Value) -> Diary {
    let number = |name: &str| value.get(name).and_then(Value::as_u64).unwrap_or(0);
    let lines = value.get("ultimas").and_then(Value::as_array).map(|lines| lines.iter().map(diary_line).collect()).unwrap_or_default();
    Diary { days: number("dias"), bytes: number("bytes"), keep: value.get("dias_guardados").and_then(Value::as_u64).unwrap_or(7), lines, missing: false }
}

/// Versão legível do web: `-dirty` vira aviso, e do `git describe` antigo fica só o hash.
fn legible(raw: &str) -> (String, bool) {
    let local = raw.ends_with("-dirty");
    let clean = raw.strip_suffix("-dirty").unwrap_or(raw);
    let hash = clean.rsplit_once("-g").map(|(_, h)| h).filter(|h| h.len() >= 7 && h.chars().all(|c| c.is_ascii_hexdigit()));
    (hash.unwrap_or(clean).to_owned(), local)
}

fn parse_version(value: &Value) -> ServerVersion {
    let raw = value.pointer("/versao_legivel/backend").and_then(Value::as_str)
        .or_else(|| value.pointer("/versoes/backend").and_then(Value::as_str)).unwrap_or("?");
    let (version, local) = legible(raw);
    ServerVersion { version, local, ts: value.pointer("/estado/ts").and_then(Value::as_str).map(str::to_owned), channel: crate::update::alvo(value) }
}

/// Mudanças à espera: commits novos, o servidor rodando código diferente do que está no disco, ou um aviso a aceitar.
fn pending(value: &Value) -> usize {
    let behind = value.get("atras").and_then(Value::as_u64).unwrap_or(0) as usize;
    let available = ["atualizacao_disponivel", "pending_warning"].iter().any(|key| value.get(*key).and_then(Value::as_bool) == Some(true));
    let stale = value.pointer("/versoes/repo") != value.pointer("/versoes/backend");
    if available || stale { behind.max(1) } else { 0 }
}

impl Hangar {
    pub(super) fn money(&self, usd: f64) -> String { money(usd, appearance::get().currency, self.device.rate_value()) }

    /// Nova conexão: nada do servidor anterior fica na tela, e a cotação é pedida para os custos.
    pub(super) fn reset_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.device = Device::new(window, cx);
        self.status_feed_reset();
        self.sync_channel_update_guard(cx);
        self.load_rate(cx);
    }

    /// Página aberta: pede o que ela mostra do servidor.
    pub(super) fn settings_opened(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page != Page::Manual { self.tour.dismiss_news_for(crate::tour::anchors::TUTORIAL_GALLERY); }
        // A navegação e a busca passam por aqui: as outras páginas foram deixadas.
        self.settings_pages_left(Some(page), window, cx);
        self.kept_page_reopened(page, window, cx);
        match page {
            Page::General if !self.device.rate.loading && self.device.rate_value().is_none() => self.load_rate(cx),
            Page::Beta => self.refresh_ardia_status(cx),
            // O relatório enviado, com o código para passar ao suporte, fica até a pessoa começar outro.
            Page::Diary => self.load_diary(cx),
            Page::About => {
                if !self.device.about.loading { self.load_about(false, cx); }
                if !self.device.channel.request.loading && !self.device.channel.is_dirty() { self.load_channel(cx); }
                if !self.machines.dev_switch_busy() { self.load_dev_mode(cx); }
            }
            Page::Accounts => self.accounts_opened(cx),
            Page::LimitSwitch => self.limit_switch_opened(cx),
            Page::ResourceCatalog => self.load_resource_catalog(cx),
            Page::Orchestration => self.orchestration_opened(cx),
            Page::Scheduled => self.scheduled_opened(cx),
            Page::ProjectFolders => self.project_folders_opened(cx),
            Page::Worktrees => self.worktree_settings_opened(cx),
            Page::Placement => self.placement_opened(cx),
            Page::Sessions => self.auto_hide_opened(cx),
            Page::Assistant => { self.own_options_opened(); self.assistant_page_opened(cx); }
            Page::Memory => self.memory_page_opened(),
            Page::Bench => self.bench_page_opened(cx),
            Page::Updates => self.updates_opened(cx),
            Page::Manual => self.manual_opened(cx),
            Page::Shortcuts => self.shortcuts_opened(cx),
            Page::Harnesses => self.harness_opened(cx),
            Page::Voice | Page::Jev | Page::Notifications | Page::Attachments | Page::Advanced => self.server_config_opened(page, cx),
            // As origens do terminal moram no Avançado do detalhe e usam o rascunho do servidor.
            Page::Servers => { self.machines_opened(cx); self.server_config_opened(page, cx); }
            Page::HeavyCommands => self.heavy_commands_opened(cx),
            Page::Windows => self.computer_opened(cx),
            Page::Guests => self.guests_opened(cx),
            Page::Connect => self.connect_opened(cx),
            Page::Webhooks => self.webhooks_opened(cx),
            Page::Company => self.company_opened(cx),
            Page::Status => self.status_opened(cx),
            Page::WhatsApp => self.whatsapp_opened(cx),
            _ => {}
        }
    }

    fn load_rate(&mut self, cx: &mut Context<Self>) {
        // `cotacao` é rota do servidor inteiro: o convite a recusa com 403.
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        let seq = self.device.rate.start();
        let done = self.device_send_later();
        self.runtime.spawn(async move { done(DeviceReply::Rate(seq, api.server_read(&["cotacao"], &[], 15).await)).await });
        cx.notify();
    }

    fn load_diary(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.device.diary.start();
        // O "Salvo em…" da baixa anterior sai: a linha volta a descrever o diário que está chegando.
        if !self.device.download.loading { self.device.download.value = None; }
        let done = self.device_send_later();
        self.runtime.spawn(async move { done(DeviceReply::Diary(seq, api.server_read(&["diag"], &[], 20).await)).await });
        cx.notify();
    }

    /// As máquinas da pessoa (sem convite, desligada nem par externo), a da tela primeiro.
    fn diag_report_machines(&self) -> Vec<ServerEntry> {
        let mut own: Vec<ServerEntry> = self.servers.iter().filter(|s| !s.invite && !s.disabled && !s.ephemeral).cloned().collect();
        own.sort_by_key(|s| !self.is_active_key(&servers::norm(&s.address)));
        own
    }

    /// Igual ao `diagReportTargets` do core: com uma máquina, ela; "Só esta" só com a da tela elegível.
    fn diag_report_targets(&self) -> Vec<ServerEntry> {
        let machines = self.diag_report_machines();
        // Com uma máquina a escolha nem aparece: vale ela, mesmo com "Só esta" guardado de antes.
        match self.device.report_scope {
            _ if machines.len() < 2 => machines,
            ReportScope::This => machines.into_iter().filter(|s| self.is_active_key(&servers::norm(&s.address))).collect(),
            ReportScope::All => machines,
            ReportScope::Pick => machines.into_iter().filter(|s| self.diag_report_picked(s)).collect(),
        }
    }

    fn diag_report_picked(&self, entry: &ServerEntry) -> bool {
        self.device.report_picked.get(&entry.id).copied().unwrap_or_else(|| self.is_active_key(&servers::norm(&entry.address)))
    }

    /// Um relatório por máquina, uma por vez: as seguintes levam o código da primeira que deu certo (`group`), e o
    /// servidor de relatórios as junta nele. Cada servidor espera o receptor (20 s) e o diário (60 s).
    fn send_report(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        if matches!(self.device.report, Some(Report::Sending)) { return; }
        let text = self.device.report_input.as_ref().map(|input| input.read(cx).value().trim().to_owned()).unwrap_or_default();
        if text.chars().count() > REPORT_TEXT_MAX { return; }
        let chosen = self.diag_report_targets();
        let chosen_ids: Vec<String> = chosen.iter().map(|s| s.id.clone()).collect();
        let next = report_next(self.device.report.as_ref(), &chosen_ids);
        // Reenvio: só as que repetir pode resolver, no mesmo envio; as outras (sem suporte, expirado) ficam no
        // resultado com a nota delas.
        let retryable = |o: &Outcome| matches!(o, Outcome::Failed { retry: true, .. });
        let (base, mut token, kept, send): (Base, Option<String>, Vec<Missed>, Vec<&ServerEntry>) = match (next, &self.device.report) {
            (Next::Nothing, _) => return,
            (Next::Resend, Some(Report::Done { code, diary_sent, missed, ids, token, .. })) => {
                let again: Vec<&String> = missed.iter().filter(|(_, _, o)| retryable(o)).map(|(id, _, _)| id).collect();
                ((code.clone(), *diary_sent, ids.clone()), token.clone(), missed.iter().filter(|(_, _, o)| !retryable(o)).cloned().collect(),
                    chosen.iter().filter(|s| again.contains(&&s.id)).collect())
            }
            _ => ((None, true, chosen_ids), None, Vec::new(), chosen.iter().collect()),
        };
        // A da tela vai pela conexão de agora (rota local incluída); as outras, por uma conexão nova.
        let targets: Vec<(String, String, Result<crate::api::Api, Failure>)> = send.into_iter().map(|s| (s.id.clone(), s.label.clone(),
            if self.is_active_key(&servers::norm(&s.address)) { Ok(api.clone()) } else { crate::api::Api::new(&s.address, &s.token) })).collect();
        if targets.is_empty() { return; }
        let client = format!("native {} {}-{}", crate::update::CURRENT, std::env::consts::OS, std::env::consts::ARCH);
        self.device.report = Some(Report::Sending);
        let done = self.device_send_later();
        self.runtime.spawn(async move {
            let mut lead: Option<String> = base.0.clone();
            let mut results = kept;
            for (id, label, api) in targets {
                let group = lead.clone().zip(token.clone());
                let outcome = match api {
                    // Sem a assinatura do primeiro (worker ou servidor antigo) as outras iriam avulsas, fora do código.
                    Ok(_) if lead.is_some() && group.is_none() => Outcome::Failed { code: UNGROUPED.into(), retry: false },
                    Ok(api) => {
                        let mut body = json!({"client": client, "failures": api.recent_failures()});
                        if !text.is_empty() { body["text"] = Value::String(text.clone()); }
                        if let Some((code, signed)) = &group { body["group"] = json!(code); body["group_token"] = json!(signed); }
                        let reply = api.server_send(reqwest::Method::POST, &["diag", "report"], Some(body), 150).await;
                        let signed = reply.as_ref().ok().and_then(|v| v.get("group_token")).and_then(Value::as_str).map(str::to_owned);
                        let outcome = report_outcome(reply, group.as_ref().map(|(code, _)| code.as_str()));
                        if let (None, Outcome::Sent { code, .. }) = (&lead, &outcome) { lead = Some(code.clone()); token = signed; }
                        outcome
                    }
                    Err(error) => report_outcome(Err(error), None),
                };
                results.push((id, label, outcome));
            }
            done(DeviceReply::Report(results, base, token)).await
        });
        cx.notify();
    }

    fn load_about(&mut self, search: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.device.about.start();
        self.device.searching = search;
        let done = self.device_send_later();
        self.runtime.spawn(async move {
            // Procurar vai à rede antes de comparar (`git fetch`, até 120 s no servidor).
            let query: &[(&str, &str)] = if search { &[("procurar", "1")] } else { &[] };
            done(DeviceReply::About(seq, search, api.server_read(&["atualizacao"], query, if search { 150 } else { 20 }).await)).await
        });
        cx.notify();
    }

    fn load_channel(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        if self.device.channel.request.loading { return; }
        let seq = self.device.channel.request.start();
        self.sync_channel_update_guard(cx);
        let done = self.device_send_later();
        self.runtime.spawn(async move { done(DeviceReply::Channel(seq, false, api.server_read(&["update-channel"], &[], 30).await)).await });
        cx.notify();
    }

    fn apply_channel(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        let channel = &mut self.device.channel;
        if channel.request.loading || channel.current.is_none() || !channel.is_dirty() || (channel.enabled && channel.target().is_empty()) { return; }
        if self.device.run_active() || self.device.about.loading || self.channel_updater_busy(cx) { return; }
        let branch = self.device.channel.target().to_owned();
        let seq = self.device.channel.request.start();
        self.device.channel.applied = false;
        self.sync_channel_update_guard(cx);
        let done = self.device_send_later();
        self.runtime.spawn(async move {
            done(DeviceReply::Channel(seq, true, api.server_send(reqwest::Method::PUT, &["update-channel"], Some(json!({"branch": branch})), 45).await)).await
        });
        cx.notify();
    }

    fn sync_channel_update_guard(&self, cx: &mut Context<Self>) {
        let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) else { return };
        let address = self.api.as_ref().filter(|_| self.device.channel.blocks_update()).map(Api::identity);
        updater.update(cx, |updater, cx| updater.set_channel_blocked(address, cx));
    }

    fn channel_updater_busy(&self, cx: &App) -> bool {
        self.api.as_ref().is_some_and(Api::is_loopback) && cx.try_global::<crate::update::Handle>().is_some_and(|handle| handle.0.read(cx).is_busy())
    }

    /// Envio de resposta para depois, amarrado à conexão de agora.
    pub(super) fn device_send_later(&self) -> impl Fn(DeviceReply) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static {
        let (tx, connection) = (self.tx.clone(), self.connection);
        move |reply| {
            let tx = tx.clone();
            Box::pin(async move { let _ = tx.send(Envelope { connection, selection: None, payload: Payload::Device(reply) }).await; })
        }
    }

    /// Escolhe onde salvar primeiro; só então pede o arquivo ao servidor.
    fn download_diary(&mut self, cx: &mut Context<Self>) {
        if self.device.download.loading || self.api.is_none() { return; }
        let seq = self.device.download.start();
        self.device.saving = false;
        let prompt = cx.prompt_for_new_path(&downloads_folder(), Some("hangar-uso.jsonl"));
        cx.spawn(async move |this, cx| {
            let chosen = prompt.await;
            let _ = this.update(cx, |this, cx| {
                match chosen {
                    Ok(Ok(Some(path))) => return this.fetch_diary(seq, path, cx),
                    // Cancelado: volta ao que estava, sem mensagem.
                    Ok(Ok(None)) => if this.device.download.seq == seq { this.device.download.loading = false; },
                    _ => { this.device.download.finish(seq, Err(tr("save_dialog_failed"))); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn fetch_diary(&mut self, seq: u64, path: PathBuf, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| self.device.download.seq == seq) else { return };
        self.device.saving = true;
        let done = self.device_send_later();
        self.runtime.spawn(async move {
            let result = match api.server_bytes(&["diag", "arquivo"], 60).await {
                Err(error) => Err(Self::failure(&error)),
                Ok(bytes) => tokio::task::spawn_blocking(move || std::fs::write(&path, bytes).map(|()| path)).await
                    .map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| format!("{}: {e}", tr("save_failed")))),
            };
            done(DeviceReply::Downloaded(seq, result)).await
        });
        cx.notify();
    }

    fn open_update_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_server_update(Self::start_update, window, cx);
    }

    /// "Atualizar {server}?" do servidor ativo, com os avisos e as novidades lidos antes de abrir; `start` roda ao confirmar,
    /// com o aceite dos avisos e se há atualização de verdade (sem estado lido, vale o clique, como antes).
    pub(super) fn confirm_server_update(&mut self, start: fn(&mut Self, Acceptance, bool, &mut Context<Self>), window: &mut Window,
        cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.device.notes_loading { return; }
        self.device.notes_loading = true;
        cx.notify();
        crate::update::confirm::load_then_open(api, None, &self.runtime, window, cx, move |this, state, notes, window, cx| {
            this.device.notes_loading = false;
            cx.notify();
            let weak = cx.entity().downgrade();
            let server = this.server_label(cx);
            let real = state.as_ref().is_none_or(crate::update::real_update);
            crate::update::confirm::open(window, cx, tr("update_confirm_title").replace("{server}", &server), tr("update_confirm_desc"),
                vec![notes], None, move |accepted, _, cx| {
                    let acceptance = accepted.into_iter().next().unwrap_or_default();
                    let _ = weak.update(cx, |this, cx| start(this, acceptance, real, cx));
                });
        });
    }

    fn start_update(&mut self, acceptance: Acceptance, real: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        // Barrado nunca sai calado: o clique no modal tem de dar uma resposta na tela.
        let blocked = if self.device.run_active() { Some(tr("app_restart_busy")) }
            else if self.device.channel.blocks_update() { Some(tr("settings_channel_pending")) } else { None };
        if let Some(text) = blocked {
            if !self.device.run_active() { self.device.run = Some(Run::Done { ok: false, text }); }
            cx.notify();
            return;
        }
        self.device.baseline_ts = self.device.about.ok().and_then(|v| v.ts.clone());
        self.device.run = Some(Run::Starting);
        self.device.run_seq += 1;
        let seq = self.device.run_seq;
        let done = self.device_send_later();
        self.runtime.spawn(async move {
            done(DeviceReply::Started(seq, crate::update::confirm::accept_then_start(&api, &acceptance, real).await)).await
        });
        cx.notify();
    }

    /// Lê o estado a cada 2 s até o desfecho; a queda durante o reinício é esperada. Dez minutos sem desfecho encerram.
    fn follow_update(&mut self) {
        let Some(api) = self.api.clone() else { return };
        if let Some(task) = self.device.run_task.take() { task.abort(); }
        self.device.run_seq += 1;
        let seq = self.device.run_seq;
        let done = self.device_send_later();
        self.device.run_task = Some(self.runtime.spawn(async move {
            for _ in 0..300 {
                done(DeviceReply::Tick(seq, api.server_read(&["atualizacao"], &[], 10).await)).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            done(DeviceReply::Tick(seq, Err(Failure::local("update_silent")))).await;
        }));
    }

    fn finish_update(&mut self, ok: bool, text: String, cx: &mut Context<Self>) {
        self.device.run = Some(Run::Done { ok, text });
        if let Some(task) = self.device.run_task.take() { task.abort(); }
        self.device.search = None;
        self.device.channel.after_update();
        self.load_channel(cx);
        // O aceite do aviso da migração pode ter trocado o modo.
        if !self.machines.dev_switch_busy() { self.load_dev_mode(cx); }
    }

    pub(super) fn receive_device(&mut self, reply: DeviceReply, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            DeviceReply::Channel(seq, saved, result) => {
                if result.as_ref().is_err_and(|error| error.status == Some(404)) {
                    record_channel_404_or_report(&crate::log_dir().join("native.log"), saved, |error| {
                        window.push_notification(Notification::error(tr("settings_channel_log_failed")), cx);
                        eprintln!("não consegui registrar o 404 do canal de testes: {error}");
                    });
                    let message = Self::setting_failure(result.as_ref().unwrap_err());
                    if self.device.channel.receive_unsupported(seq, saved, message) { self.sync_channel_update_guard(cx); cx.notify(); }
                    return;
                }
                let value = result.map_err(|e| Self::setting_failure(&e)).and_then(|value|
                    serde_json::from_value::<Channel>(value).map_err(|_| tr("settings_channel_invalid_response")));
                let succeeded = value.is_ok();
                if !self.device.channel.receive(seq, saved, value) { return; }
                self.sync_channel_update_guard(cx);
                if succeeded {
                    if let Some(input) = self.device.channel_input.clone() {
                        let draft = self.device.channel.draft.clone();
                        input.update(cx, |input, cx| input.set_value(draft, window, cx));
                    }
                    if saved {
                        self.device.search = None;
                        self.load_about(false, cx);
                        // O app segue o canal do servidor desta máquina: a procura da release dele refaz já.
                        if let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) {
                            updater.update(cx, |updater, cx| updater.refresh(cx));
                        }
                    }
                }
            }
            DeviceReply::Report(results, base, token) => {
                self.device.report = Some(report_done(results, base, token));
            }
            DeviceReply::Status(generation, feed) => { self.receive_status(generation, feed, cx); return; }
            DeviceReply::Rate(seq, result) => {
                let parsed = result.map_err(|e| Self::failure(&e))
                    .map(|v| v.get("usd_brl").and_then(Value::as_f64).filter(|r| r.is_finite() && *r > 0.));
                self.device.rate.finish(seq, parsed);
            }
            DeviceReply::Diary(seq, result) => {
                // Servidor sem a rota do diário: diz isso, não é falha.
                let parsed = match result {
                    Ok(v) => Ok(parse_diary(&v)),
                    Err(e) if e.status == Some(404) => Ok(Diary { days: 0, bytes: 0, keep: 7, lines: Vec::new(), missing: true }),
                    Err(e) => Err(Self::failure(&e)),
                };
                self.device.diary.finish(seq, parsed);
            }
            DeviceReply::Downloaded(seq, result) => {
                if self.device.download.finish(seq, result.map(|path| tr("saved").replace("{path}", &path.display().to_string()))) {
                    self.device.saving = false;
                }
            }
            DeviceReply::About(seq, search, result) => {
                let pending_count = result.as_ref().ok().map(pending);
                let running = result.as_ref().ok().and_then(|v| v.pointer("/estado/fase")).and_then(Value::as_str) == Some("rodando");
                let failure = result.as_ref().err().map(Self::failure);
                if !self.device.about.finish(seq, result.map(|v| parse_version(&v)).map_err(|e| Self::failure(&e))) { return; }
                if search {
                    self.device.searching = false;
                    self.device.search = Some(pending_count.ok_or_else(|| failure.unwrap_or_default()));
                }
                // Atualização em curso, mandada daqui antes ou por outra tela: acompanha.
                if running && !self.device.run_active() {
                    (self.device.run, self.device.saw_running) = (Some(Run::Running { step: 0, total: 0, text: String::new() }), true);
                    self.follow_update();
                }
            }
            DeviceReply::Started(seq, result) => {
                if seq != self.device.run_seq { return; }
                match result {
                    // O servidor grava "rodando" antes de responder: o próximo "pronto" é o desfecho.
                    Launch::Started(Ok(value)) if crate::update::update_process_id(&value).is_some() => {
                        (self.device.run, self.device.saw_running) = (Some(Run::Running { step: 0, total: 0, text: String::new() }), true);
                        self.follow_update();
                    }
                    Launch::Started(Ok(_)) => self.finish_update(false, tr("invalid_response"), cx),
                    Launch::Started(Err(error)) if error.uncertain => {
                        (self.device.run, self.device.saw_running) = (Some(Run::Uncertain), false);
                        self.follow_update();
                    }
                    Launch::Started(Err(error)) => self.finish_update(false, tr("update_refused").replace("{reason}", &Self::failure(&error)), cx),
                    Launch::AcceptFailed(text) => self.finish_update(false, text, cx),
                    // Só o aviso estava pendente: aceito, a linha relida deixa de oferecer o Atualizar.
                    Launch::Nothing => {
                        (self.device.run, self.device.search) = (None, None);
                        self.load_about(false, cx);
                    }
                }
            }
            DeviceReply::Tick(seq, result) => {
                if seq != self.device.run_seq { return; }
                match result {
                    Err(error) if error.status.is_none() && error.detail == "update_silent" => self.finish_update(false, tr("update_silent"), cx),
                    Err(error) if matches!(error.status, Some(401 | 403)) => self.finish_update(false, tr("auth_error"), cx),
                    // Reiniciando: sem resposta por alguns segundos.
                    Err(_) => if self.device.saw_running { self.device.run = Some(Run::Restarting); },
                    Ok(value) => {
                        self.device.about.set(Ok(parse_version(&value)));
                        self.device.searching = false;
                        let state = value.get("estado").cloned().unwrap_or(Value::Null);
                        let text = |name: &str| state.get(name).and_then(Value::as_str).unwrap_or("").to_owned();
                        let number = |name: &str| state.get(name).and_then(Value::as_u64).unwrap_or(0);
                        match text("fase").as_str() {
                            "rodando" => {
                                self.device.saw_running = true;
                                self.device.run = Some(Run::Running { step: number("passo"), total: number("total"), text: text("texto") });
                            }
                            "pronto" if !self.device.saw_running && state.get("ts").and_then(Value::as_str) == self.device.baseline_ts.as_deref() =>
                                self.finish_update(false, tr("update_not_started"), cx),
                            "pronto" => {
                                let ok = state.get("ok").and_then(Value::as_bool) == Some(true);
                                let message = if !ok {
                                    // O modelo da frase já fecha com ponto.
                                    let reason = Some(text("erro").trim_end_matches('.').to_owned()).filter(|e| !e.is_empty()).unwrap_or_else(|| "?".into());
                                    let back = state.get("voltou").and_then(Value::as_bool) == Some(true);
                                    format!("{}{}", tr("update_failed").replace("{reason}", &reason), if back { format!(" {}", tr("update_rolled_back")) } else { String::new() })
                                } else if state.get("reiniciar_manual").and_then(Value::as_bool) == Some(true) {
                                    tr("update_done_manual")
                                } else {
                                    tr("update_done").replace("{version}", &parse_version(&value).version)
                                };
                                self.finish_update(ok, message, cx);
                                // A releitura do servidor desta máquina vê a versão nova e mostra o que chegou.
                                if ok && let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) {
                                    updater.update(cx, |updater, cx| updater.refresh(cx));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn set_language(&mut self, language: Language, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = appearance::get();
        next.language = language;
        crate::i18n::set_language(language);
        self.apply_appearance(next, true, cx);
        // Textos guardados dentro dos campos; o resto é lido a cada desenho.
        for (input, key) in [(self.address.clone(), "server"), (self.token.clone(), "token"), (self.command_search.clone(), "commands_search")] {
            input.update(cx, |input, cx| input.set_placeholder(tr(key), window, cx));
        }
        for input in self.ask_form.inputs.clone() {
            match input {
                AnyInputState::Input(input) => input.update(cx, |input, cx| input.set_placeholder(tr("ask_placeholder"), window, cx)),
                AnyInputState::Textarea(input) => input.update(cx, |input, cx| input.set_placeholder(tr("ask_placeholder"), window, cx)),
                _ => unreachable!("a resposta é um campo simples ou multilinha"),
            }
        }
        if let Some(input) = self.device.channel_input.clone() {
            input.update(cx, |input, cx| input.set_placeholder(tr("settings_channel_branch_placeholder"), window, cx));
        }
        if let Some(input) = self.device.report_input.clone() {
            input.update(cx, |input, cx| input.set_placeholder(tr("settings_diary_report_text_placeholder"), window, cx));
        }
        if let Some(icon) = &self.window_tray.icon { icon.refresh(); }
        self.relabel_settings(window, cx);
        self.rebuild_accounts();
        // O texto preparado das mensagens de aviso e o separador decimal das tabelas dependem do idioma.
        self.session_cache.clear();
        self.chat.invalidate();
        self.sync_rows(cx);
        self.list_state.remeasure();
        self.retranslate_abouts(cx);
        cx.refresh_windows();
    }

    /// O cabeçalho fixo das páginas cujo título é uma chave de tradução, com a linha que explica a página.
    pub(super) fn page_top(&self, title: &'static str, lead: String) -> super::settings::PageHeader {
        super::settings::PageHeader::new(tr(title)).lead(lead)
    }

    pub(super) fn heading(&self, key: &'static str) -> Div {
        self.mark(div().mt(px(28.)).mb(px(10.)).rounded(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(tr(key)), key)
    }

    pub(super) fn render_general(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        let a = appearance::get();
        const LANGUAGES: [Language; 3] = [Language::System, Language::Pt, Language::En];
        // Português e English com o próprio nome: quem caiu no idioma errado acha a saída sem ler o idioma da tela.
        let language = segments("language", &[tr("settings_language_system"), "Português".into(), "English".into()],
            LANGUAGES.iter().position(|l| *l == a.language).unwrap_or(0), 3, false, String::new(),
            |this: &mut Hangar, index, window: &mut Window, cx| this.set_language(LANGUAGES[index], window, cx), cx);
        let rate = self.device.rate_value();
        let rate_note = match (&self.api, &self.device.rate.value, self.device.rate.loading) {
            (None, ..) => tr("settings_currency_offline"),
            (_, _, true) => tr("settings_currency_loading"),
            (_, Some(Ok(Some(rate))), _) => tr("settings_currency_rate").replace("{rate}", &format!("{rate:.2}").replace('.', &tr("decimal"))),
            (_, Some(Ok(None)), _) => tr("settings_currency_none"),
            (_, Some(Err(error)), _) => tr("settings_currency_failed").replace("{reason}", error),
            (_, None, false) => tr("settings_currency_none"),
        };
        // Real sem cotação fica travado: a escolha mostrada é a que vale nos custos.
        let shown = if a.currency == Currency::Brl && rate.is_some() { 1 } else { 0 };
        let currency = segments("currency", &["US$".into(), "R$".into()], shown, if rate.is_some() { 2 } else { 1 }, false,
            tr("settings_currency_no_rate"),
            |this: &mut Hangar, index, _: &mut Window, cx| {
                let mut next = appearance::get();
                next.currency = if index == 1 { Currency::Brl } else { Currency::Usd };
                this.apply_appearance(next, true, cx);
            }, cx);
        let tray = crate::tray::SUPPORTED.then(|| {
            let note = match (&self.window_tray.error, &self.window_tray.icon) {
                (Some(reason), _) if a.keep_in_tray => tr("settings_tray_failed").replace("{reason}", reason),
                (_, Some(icon)) if a.keep_in_tray && !icon.online() => tr("settings_tray_no_host"),
                _ => tr("settings_tray_desc"),
            };
            let toggle = Switch::new("keep-in-tray").checked(a.keep_in_tray).accessibility_label(tr("settings_tray"))
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    let mut next = appearance::get();
                    next.keep_in_tray = *on;
                    this.apply_appearance(next, true, cx);
                }));
            settings_box().child(self.row(IconName::ArrowDownToLine, "settings_tray", Some(note), true, toggle.into_any_element()))
        });
        // Senhas do Chrome só se leem no Linux; nos outros sistemas a opção não existe.
        let autofill = cfg!(target_os = "linux").then(|| {
            let toggle = Switch::new("chrome-autofill").checked(a.chrome_autofill).accessibility_label(tr("settings_chrome_autofill"))
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    let mut next = appearance::get();
                    next.chrome_autofill = *on;
                    this.apply_appearance(next, true, cx);
                }));
            let full = Switch::new("full-chrome").checked(a.full_chrome).accessibility_label(tr("settings_full_chrome"))
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    let mut next = appearance::get();
                    next.full_chrome = *on;
                    this.apply_appearance(next, true, cx);
                }));
            settings_box().child(self.row(IconName::Key, "settings_chrome_autofill", Some(tr("settings_chrome_autofill_desc")), true, toggle.into_any_element()))
                .child(self.row(IconName::Globe, "settings_full_chrome", Some(tr("settings_full_chrome_desc")), true, full.into_any_element()))
        });
        let delivery = self.render_delivery_mode(cx);
        let lead = tr(if crate::tray::SUPPORTED { "settings_general_lead_window" } else { "settings_general_lead" });
        let body = div().flex().flex_col()
            .child(self.heading("settings_general_group").mt_0())
            .child(settings_box()
                .child(self.row(IconName::Languages, "settings_language", Some(tr("settings_language_desc")), true, language))
                .child(self.row(IconName::Banknote, "settings_currency", Some(rate_note), true, currency)))
            .child(self.heading("settings_conversation_group"))
            .child(settings_box().child(delivery))
            .when_some(tray, |el, tray| el.child(self.heading("settings_window_group")).child(tray))
            .when_some(autofill, |el, autofill| el.child(self.heading("settings_browser_group")).child(autofill));
        SettingsPage::new(self.page_top("settings_page_general", lead), body)
    }

    /// "Mensagem enviada com a sessão trabalhando": as quatro escolhas, com a explicação da que vale.
    fn render_delivery_mode(&mut self, cx: &mut Context<Self>) -> Div {
        const MODES: [DeliveryMode; 4] = [DeliveryMode::Queue, DeliveryMode::Direct, DeliveryMode::Jev, DeliveryMode::Conversation];
        self.refresh_queue_jev(cx);
        let mode = appearance::get().delivery_mode();
        let jev_help = self.queue_jev_help();
        let labels = ["delivery_mode_queue", "delivery_mode_direct", "delivery_mode_jev", "delivery_mode_conversation"]
            .map(|key| tr_shared(key, &[]));
        let desc = tr_shared(match mode {
            DeliveryMode::Queue => "delivery_mode_queue_desc",
            DeliveryMode::Direct => "delivery_mode_direct_desc",
            DeliveryMode::Jev => "delivery_mode_jev_desc",
            DeliveryMode::Conversation => "delivery_mode_conversation_desc",
        }, &[]);
        let enabled = MODES.map(|m| m != DeliveryMode::Jev || self.queue_jev_ready());
        let control = super::settings::segments_where("delivery-mode", &labels, &[], MODES.iter().position(|m| *m == mode).unwrap_or(0),
            &enabled, false, jev_help, |this: &mut Hangar, index, _: &mut Window, cx| this.set_delivery_mode(MODES[index], cx), cx);
        // As quatro opções não cabem ao lado do título sem espremê-lo: vão embaixo da descrição, como no mock.
        let below = div().flex().flex_col().gap(px(10.)).child(desc).child(div().flex().child(control));
        self.row_with(IconName::MessageSquare, "settings_delivery_mode", below, true, div().into_any_element())
    }

    pub(super) fn render_diary(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        let diary = &self.device.diary;
        let keep = diary.ok().map(|d| d.keep).unwrap_or(7);
        let rule = |icon: IconName, text: String| div().mt(px(-1.)).border_t_1().border_color(theme::border()).px_4().py(px(12.))
            .flex().items_center().gap(px(12.)).child(chrome::small_icon(icon, 16., theme::muted())).child(div().flex_1().text_size(px(13.5)).child(text));
        let rules = settings_box()
            .child(rule(IconName::HardDrive, tr("settings_diary_rule_local")))
            .child(rule(IconName::EyeOff, tr("settings_diary_rule_private")))
            .child(rule(IconName::Clock, tr("settings_diary_rule_keep").replace("{days}", &keep.to_string())));

        let download = &self.device.download;
        let status = if self.api.is_none() { tr("settings_offline") }
            else if download.loading { tr(if self.device.saving { "settings_diary_downloading" } else { "settings_diary_choosing" }) }
            else if let Some(result) = &download.value { match result { Ok(saved) => saved.clone(), Err(error) => error.clone() } }
            else { match (&diary.value, diary.loading) {
                (Some(Ok(d)), _) if d.days > 0 => tr("settings_diary_has").replace("{days}", &d.days.to_string()).replace("{size}", &size_text(d.bytes)),
                (Some(Ok(d)), _) => tr(if d.missing { "diary_missing" } else { "settings_diary_empty" }),
                (_, true) => tr("settings_diary_loading"),
                // A falha já aparece na lista logo abaixo.
                (Some(Err(_)), _) | (None, false) => String::new(),
            } };
        let failed = matches!(download.value, Some(Err(_))) && !download.loading;
        let has_data = diary.ok().is_some_and(|d| d.days > 0);
        let button = Button::new("diary-download").primary().small().icon(IconName::Download).label(tr("settings_diary_download"))
            .disabled(!has_data || download.loading || self.api.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.download_diary(cx)));
        // O botão de baixar mora no cabeçalho; a linha fica com o que o arquivo tem e o desfecho do download.
        // A busca por "Baixar" leva ao botão do cabeçalho; a linha só diz o que o arquivo tem.
        let file_box = settings_box().child(setting_row(false, IconName::FileText, tr("settings_diary_download"),
            // A cor mora num filho: a linha pinta a própria descrição de cinza por cima.
            div().child(div().when(failed, |el| el.text_color(theme::danger_text())).child(status)), true, div().into_any_element()));

        let reload = Button::new("diary-reload").outline().small().icon(IconName::RefreshCw)
            .label(tr(if diary.loading { "settings_diary_reloading" } else { "settings_diary_reload" }))
            .disabled(diary.loading || self.api.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.load_diary(cx)));
        let note = |text: String, color: Hsla| div().px_4().py(px(18.)).text_size(px(13.)).text_color(color).child(text);
        let list = match (&diary.value, diary.loading) {
            (_, _) if self.api.is_none() => note(tr("settings_offline"), theme::muted()).into_any_element(),
            // A rolagem da GPUI não para a roda: sem o stop, a página rolava junto e a lista fugia do cursor.
            // O ouvinte roda depois da rolagem da própria lista e antes da página.
            (Some(Ok(d)), _) if !d.lines.is_empty() => div().id("diary-lines").max_h(px(DIARY_LINES_MAX)).overflow_y_scroll().track_scroll(&self.device.diary_scroll)
                .on_scroll({
                    let handle = self.device.diary_scroll.clone();
                    move |event, window, cx| {
                        // A lista já somou a roda ao deslocamento (sem limite); a página só fica parada quando a
                        // lista tinha para onde ir nessa direção.
                        let delta = event.delta.pixel_delta(window.line_height()).y;
                        let before = handle.offset().y - delta;
                        if lines_take_wheel(f32::from(before), f32::from(delta), f32::from(handle.max_offset().y)) { cx.stop_propagation(); }
                    }
                })
                .py(px(4.)).font_family(theme::MONO).text_size(px(12.))
                .children(d.lines.iter().enumerate().map(|(n, line)| div().mt(px(if n == 0 { 0. } else { -1. })).border_t_1().border_color(theme::border())
                    .px_3().py(px(5.)).flex().gap(px(10.)).items_start()
                    .child(div().flex_shrink_0().text_color(theme::muted()).child(line.when.clone()))
                    .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD)
                        .text_color(match line.level { Level::Warn => theme::warning_text(), Level::Error => theme::danger_text(), Level::Ok => theme::text() })
                        .child(line.event.clone()))
                    .child(div().flex_1().min_w_0().whitespace_normal().text_color(theme::muted()).child(line.context.clone()))))
                .into_any_element(),
            (Some(Ok(d)), _) => note(tr(if d.missing { "diary_missing" } else { "settings_diary_empty" }), theme::muted()).into_any_element(),
            (Some(Err(error)), false) => div().p_3().child(settings_alert_banner(theme::Alert::Danger, error.clone()).id("diary-lines-error").role(Role::Alert))
                .into_any_element(),
            _ => note(tr("settings_diary_loading"), theme::muted()).into_any_element(),
        };
        let server = self.server_label(cx);
        // Convidado não manda relatório: a rota é só do dono.
        let report = (self.api.is_some() && !self.active_invite()).then(|| self.render_report(&server, cx));
        // O relatório é um formulário no meio da página: o botão do cabeçalho só leva até ele.
        let to_report = report.is_some().then(|| Button::new("diary-report-jump").outline().small().label(tr("settings_diary_report_title"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.jump_to("settings_diary_report_title");
                cx.notify();
            })));
        let header = self.page_top("settings_page_diary", tr("settings_diary_lead").replace("{server}", &server))
            .when_some(to_report, |header, button| header.action(button))
            .action(self.mark_fixed(div().rounded(px(8.)).child(button), "settings_diary_download"));
        let body = div().flex().flex_col()
            .child(self.heading("settings_diary_rules").mt_0()).child(rules)
            .child(self.heading("settings_diary_file")).child(file_box)
            .when_some(report, |el, report| el.child(self.heading("settings_diary_report_title")).child(report))
            .child(div().flex().items_end().child(div().flex_1().child(self.heading("settings_diary_recent"))).child(div().mb(px(6.)).child(reload)))
            .child(settings_box().child(list));
        SettingsPage::new(header, body)
    }

    fn render_report(&self, server: &str, cx: &mut Context<Self>) -> Div {
        let input = self.device.report_input.clone();
        let length = input.as_ref().map(|input| input.read(cx).value().chars().count()).unwrap_or(0);
        let over = length > REPORT_TEXT_MAX;
        let sending = matches!(self.device.report, Some(Report::Sending));
        let machines = self.diag_report_machines();
        let targets: Vec<String> = self.diag_report_targets().into_iter().map(|s| s.id).collect();
        let next = report_next(self.device.report.as_ref(), &targets);
        // Sem máquina para onde mandar: o botão desliga e a nota diz o porquê.
        let no_target = targets.is_empty() && !matches!(self.device.report, Some(Report::Done { code: Some(_), .. }));
        let note = |text: String, color: Hsla| div().text_size(px(13.)).text_color(color).whitespace_normal().child(text);
        let label = if next == Next::Resend { "settings_diary_report_retry" } else { "settings_diary_report_send" };
        let button = |id: &'static str, label: &'static str| Button::new(id).primary().small().label(tr(label)).loading(sending)
            .disabled(sending || over || next == Next::Nothing).on_click(cx.listener(|this, _, _, cx| this.send_report(cx)));
        let missed_notes = |missed: &[Missed], total: usize| div().flex().flex_col().gap(px(4.))
            .when(total > 1 && !missed.is_empty(), |el| el.child(settings_alert_banner(theme::Alert::Danger, tr("settings_diary_report_machines_failed"))))
            .children(missed.iter().filter_map(|(_, label, outcome)| match outcome {
                Outcome::Failed { code, retry } => {
                    let reason = report_failure_text(code, *retry);
                    Some(settings_alert_banner(theme::Alert::Danger, if total > 1 { tr("settings_diary_report_machine_failed").replace("{server}", label).replace("{reason}", &reason) } else { reason }))
                }
                Outcome::Sent { .. } => None,
            }));
        let outcome = match &self.device.report {
            None => div().child(button("diary-report-send", label)),
            Some(Report::Sending) => div().child(button("diary-report-send", "settings_diary_report_sending")),
            Some(Report::Done { code: Some(code), diary_sent, copied, missed, ids, .. }) => {
                let copy = code.clone();
                div().flex().flex_col().gap(px(8.))
                    .child(note(tr("settings_diary_report_sent"), theme::text()))
                    .child(div().flex().items_center().gap(px(12.))
                        .child(div().font_family(theme::MONO).text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).child(code.clone()))
                        .child(Button::new("diary-report-copy").outline().small().icon(if *copied { IconName::Check } else { IconName::Copy })
                            .label(tr(if *copied { "settings_diary_report_copied" } else { "settings_diary_report_copy" }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                if let Some(Report::Done { copied, .. }) = &mut this.device.report { *copied = true; }
                                cx.notify();
                            }))))
                    .when(!diary_sent, |el| el.child(settings_alert_banner(theme::Alert::Warning, tr("settings_diary_report_diary_failed"))))
                    .child(missed_notes(missed, ids.len()))
                    // Envio expirado vira envio novo: repetir nele não adianta. Novo relatório tira o código da tela e devolve a
                    // escolha das máquinas, para mandar outro aos mesmos destinos.
                    .child(div().flex().items_center().gap(px(8.))
                        .when(next != Next::Nothing, |el| el.child(button("diary-report-retry", label)))
                        .child(Button::new("diary-report-new").outline().small().label(tr("settings_diary_report_new"))
                            .on_click(cx.listener(|this, _, _, cx| { this.device.report = None; cx.notify(); }))))
            }
            Some(Report::Done { code: None, missed, ids, .. }) => div().flex().flex_col().gap(px(8.))
                .child(missed_notes(missed, ids.len()))
                .when(next != Next::Nothing || no_target, |el| el.child(div().child(button("diary-report-retry", label)))),
        };
        // Escolha das máquinas: só com mais de uma, e fora do resultado com código (o envio já foi).
        let choosing = machines.len() > 1 && !matches!(self.device.report, Some(Report::Done { code: Some(_), .. }));
        let scope = self.device.report_scope;
        let radio = |id: &'static str, label: String, value: ReportScope| Radio::new(id).label(label).checked(scope == value).disabled(sending)
            .on_change(cx.listener(move |this, _, _, cx| { this.device.report_scope = value; cx.notify(); }));
        let chooser = choosing.then(|| div().flex().flex_col().gap(px(6.))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(tr("settings_diary_report_scope_label")))
            .child(radio("diary-report-all", tr("settings_diary_report_scope_all_long").replace("{count}", &machines.len().to_string()), ReportScope::All))
            .child(radio("diary-report-this", tr("settings_diary_report_scope_this_long").replace("{server}", server), ReportScope::This))
            .child(radio("diary-report-pick", tr("settings_diary_report_scope_pick"), ReportScope::Pick))
            .when(scope == ReportScope::Pick, |el| el.child(div().pl(px(24.)).flex().flex_col().gap(px(4.))
                .children(machines.iter().map(|s| {
                    let id = s.id.clone();
                    Checkbox::new(SharedString::from(format!("diary-report-machine-{}", s.id))).label(s.label.clone())
                        .checked(self.diag_report_picked(s)).disabled(sending)
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| { this.device.report_picked.insert(id.clone(), *checked); cx.notify(); }))
                })))));
        settings_box().child(div().px_4().py(px(14.)).flex().flex_col().gap(px(10.))
            // O nome é o de quem recebe: a máquina da tela pode estar fora (desligada, par) e outra ir no lugar.
            .child(note(match machines.as_slice() {
                [only] => tr("settings_diary_report_server").replace("{server}", &only.label),
                [] => tr("settings_diary_report_no_target"),
                _ => tr("settings_diary_report_server_many"),
            }, theme::muted()))
            .children(chooser)
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(tr("settings_diary_report_text_label")))
            .children(input.map(|input| Textarea::new(&input).aria_label(tr("settings_diary_report_text_label")).disabled(sending)))
            .when(over, |el| el.child(note(format!("{length}/{REPORT_TEXT_MAX}"), theme::danger_text())))
            .child(note(tr("settings_diary_report_notice"), theme::muted()))
            .when(no_target && !machines.is_empty(), |el| el.child(settings_alert_banner(theme::Alert::Warning, tr(if self.device.report_scope == ReportScope::Pick && machines.len() > 1
                { "settings_diary_report_none_picked" } else { "settings_diary_report_no_target" }))))
            .child(outcome))
    }

    pub(super) fn render_about(&mut self, cx: &mut Context<Self>) -> SettingsPage {
        const SPONSOR_URL: &str = "https://pmedico.com";
        let (app_version, app_local) = legible(env!("HANGAR_NATIVE_VERSION"));
        let mono = |text: String| div().font_family(theme::MONO).text_size(px(12.5)).child(text);
        let with_local = |text: String, local: bool| div().flex().flex_col().gap(px(2.)).child(mono(text))
            .when(local, |el| el.child(div().child(tr("settings_about_local"))));
        let channel = |text: String| div().flex().items_center().gap(px(6.)).text_color(theme::warning_text())
            .child(chrome::small_icon(IconName::GitBranch, 13., theme::warning_text())).child(text);
        let updater = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone());
        let app_channel = updater.as_ref().map(|u| u.read(cx).channel_lines()).unwrap_or_default();
        let (check, updating) = updater.as_ref().map(|u| (u.read(cx).app_check(), u.read(cx).is_busy())).unwrap_or((crate::update::AppCheck::Never, false));
        let (check_text, check_color) = match &check {
            crate::update::AppCheck::Never => (None, theme::muted()),
            crate::update::AppCheck::Checking => (Some(tr("settings_about_searching")), theme::muted()),
            crate::update::AppCheck::UpToDate => (Some(tr("settings_about_app_up_to_date")), theme::muted()),
            crate::update::AppCheck::Available(text) => (Some(text.clone()), theme::text()),
            crate::update::AppCheck::Failed(reason) => (Some(tr("settings_about_failed").replace("{reason}", reason)), theme::danger_text()),
            // A procura respondeu, só não há app da branch: não é falha de conexão, e o app atual continua.
            crate::update::AppCheck::NoRelease(text) => (Some(text.clone()), theme::danger_text()),
        };
        let app_control = updater.map(|updater| match &check {
            crate::update::AppCheck::Available(_) => Button::new("app-update-start").primary().small().label(tr("app_update_now")).disabled(updating)
                .on_click(move |_, window, cx| updater.update(cx, |u, cx| u.start_update(window, cx))),
            _ => Button::new("app-update-search").outline().small().icon(IconName::RefreshCw)
                .label(tr(if matches!(check, crate::update::AppCheck::Checking) { "settings_about_searching_short" } else { "settings_about_search" }))
                .disabled(matches!(check, crate::update::AppCheck::Checking) || updating)
                .on_click(move |_, _, cx| updater.update(cx, |u, cx| u.search(cx))),
        }.into_any_element()).unwrap_or_else(|| div().into_any_element());
        let app_row = self.row_with(IconName::Monitor, "settings_about_app",
            with_local(format!("{} ({app_version}) · {}", env!("HANGAR_NATIVE_RELEASE"), tr("settings_about_built").replace("{date}", env!("HANGAR_NATIVE_BUILD_DATE"))), app_local)
                .children(app_channel.into_iter().map(channel))
                .when_some(check_text, |el, text| el.child(div().text_color(check_color).whitespace_normal().child(text))),
            true, app_control);

        let about = &self.device.about;
        let server_desc = match (&self.api, &about.value, about.loading) {
            (None, ..) => div().child(tr("settings_offline")),
            (_, Some(Ok(v)), _) => with_local(v.version.clone(), v.local).children(crate::update::test_channel(&v.channel).map(channel)),
            (_, _, true) => div().child(tr("settings_about_reading")),
            (_, Some(Err(error)), _) => div().child(div().text_color(theme::danger_text()).child(tr("settings_about_failed").replace("{reason}", error))),
            (_, None, false) => div(),
        };
        let server_row = self.row_with(IconName::Server, "settings_about_server", server_desc, self.api.is_some(), div().into_any_element());
        // A página cobre as peças que o tour aponta: fecha para ele aparecer.
        let tour_row = self.row(IconName::Sparkles, "tour_replay", Some(tr("tour_replay_desc")), true,
            Button::new("tour-replay").outline().small().icon(IconName::RotateCcw).label(tr("tour_replay_start"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.restart_tour(cx);
                    this.close_settings(window, cx);
                })).into_any_element());
        // Religa o que o "Não mostrar dicas" do balão desligou; vale para todos os aparelhos pela data.
        let tips_row = self.row(IconName::Lightbulb, "tour_tips_show", Some(tr("tour_tips_show_desc")), true,
            Switch::new("tour-tips-show").checked(!self.tour.seen.tips_off()).accessibility_label(tr("tour_tips_show"))
                .on_click(cx.listener(|this, on: &bool, _, cx| this.set_tips_shown(*on, cx))).into_any_element());

        let run = self.device.run.clone();
        let active = self.device.run_active();
        let searching = self.device.searching;
        let (search_text, search_error) = match (&self.api, searching, &self.device.search) {
            (None, ..) => (tr("settings_offline"), false),
            (_, true, _) => (tr("settings_about_searching"), false),
            (_, _, Some(Ok(0))) => (tr("settings_about_up_to_date"), false),
            (_, _, Some(Ok(n))) => (tr("settings_about_available").replace("{n}", &n.to_string()), false),
            (_, _, Some(Err(error))) => (tr("settings_about_failed").replace("{reason}", error), true),
            (_, _, None) => (tr("settings_about_update_desc"), false),
        };
        let available = matches!(self.device.search, Some(Ok(n)) if n > 0) && !searching;
        let control = if available {
            Button::new("update-start").primary().small().label(tr("settings_about_update_now")).loading(self.device.notes_loading)
                .disabled(active || self.device.channel.blocks_update())
                .on_click(cx.listener(|this, _, window, cx| this.open_update_confirm(window, cx)))
        } else {
            Button::new("update-search").outline().small().icon(IconName::RefreshCw)
                .label(tr(if searching { "settings_about_searching_short" } else { "settings_about_search" }))
                .disabled(searching || active || self.api.is_none() || self.device.channel.blocks_update())
                .on_click(cx.listener(|this, _, _, cx| this.load_about(true, cx)))
        };
        let update_row = self.row_with(IconName::RefreshCw, "settings_about_update",
            div().child(div().when(search_error, |el| el.text_color(theme::danger_text())).child(search_text)), self.api.is_some(), control.into_any_element());

        // Progresso e desfecho logo abaixo da linha que disparou.
        let progress = run.map(|run| {
            let (text, value, color) = match &run {
                Run::Starting => (tr("update_starting"), None, theme::muted()),
                Run::Uncertain => (tr("update_uncertain"), None, theme::warning_text()),
                Run::Restarting => (tr("update_restarting"), None, theme::muted()),
                Run::Running { step, total, text } if *total > 0 => (tr("update_step").replace("{step}", &step.to_string())
                    .replace("{total}", &total.to_string()).replace("{text}", text), Some(*step as f32 * 100. / *total as f32), theme::muted()),
                Run::Running { .. } => (tr("update_running"), None, theme::muted()),
                Run::Done { ok: true, text } => (text.clone(), Some(100.), theme::success()),
                Run::Done { ok: false, text } => (text.clone(), None, theme::danger_text()),
            };
            let done = matches!(run, Run::Done { .. });
            div().mt(px(-1.)).border_t_1().border_color(theme::border()).px_4().py(px(14.)).flex().flex_col().gap(px(10.))
                .when(!done, |el| el.child(Progress::new("update-progress").accessibility_label(tr("settings_about_update"))
                    .map(|bar| match value { Some(v) => bar.value(v), None => bar.loading(true) })))
                .child(div().text_size(px(13.)).text_color(color).whitespace_normal().child(text))
        });
        let sponsor_row = self.row_with(IconName::Heart, "settings_about_sponsored_by", div().child(SPONSOR_URL.trim_start_matches("https://")), true,
            svg().path(crate::SPONSOR_LOGO).w(px(82.)).h(px(22.)).flex_shrink_0().text_color(theme::muted()).into_any_element())
            .id("about-sponsor").cursor_pointer().focusable().tab_stop(true).role(Role::Button)
            .aria_label(format!("{} {}", tr("settings_about_sponsored_by"), SPONSOR_URL.trim_start_matches("https://")))
            .focus_visible(|el| el.border_1().border_color(theme::accent_focus()))
            .on_click(|_, window, cx| super::links::open_link(SPONSOR_URL, true, window, cx));
        let server = self.server_label(cx);
        let body = div().flex().flex_col()
            .child(self.heading("settings_about_app_group").mt_0()).child(settings_box().child(app_row).child(tour_row).child(tips_row))
            .child(self.heading("settings_about_server_group"))
            .child(settings_box().child(server_row).child(update_row).children(progress))
            .child(self.heading("settings_about_sponsor_group")).child(settings_box().child(sponsor_row))
            .children(self.render_dev_mode(cx).map(|row| row.mt(px(12.))))
            .when(!self.active_invite() && !self.device.channel.unsupported, |el| el.child(self.heading("settings_channel_title")).child(self.render_channel(cx)));
        SettingsPage::new(self.page_top("settings_page_about", tr("settings_about_lead").replace("{server}", &server)), body)
    }

    fn render_channel(&self, cx: &mut Context<Self>) -> AnyElement {
        let channel = &self.device.channel;
        let busy = channel.request.loading || self.device.run_active() || self.device.about.loading || self.device.searching || self.channel_updater_busy(cx);
        let unavailable = self.api.is_none() || channel.current.is_none();
        let (status, failed) = match (&channel.request.value, channel.request.loading) {
            _ if self.api.is_none() => (tr("settings_offline"), false),
            (_, true) => (tr("settings_channel_loading"), false),
            (Some(Err(error)), false) => (error.clone(), true),
            _ if channel.applied && !channel.is_dirty() => (tr("settings_channel_applied"), false),
            _ if channel.is_dirty() => (tr("settings_channel_pending"), false),
            _ => (String::new(), false),
        };
        let toggle = Switch::new("update-channel-toggle").checked(channel.enabled).accessibility_label(tr("settings_channel_title"))
            .disabled(unavailable || busy).on_click(cx.listener(|this, enabled: &bool, _, cx| {
                if this.device.channel.request.loading || this.device.run_active() || this.channel_updater_busy(cx) { return; }
                this.device.channel.enabled = *enabled;
                this.device.channel.applied = false;
                this.sync_channel_update_guard(cx);
                cx.notify();
            }));
        let controls = div().flex().items_center().gap_2()
            .child(Button::new("update-channel-apply").small().label(tr("settings_channel_apply"))
                .disabled(unavailable || busy || !channel.is_dirty() || (channel.enabled && channel.target().is_empty()))
                .on_click(cx.listener(|this, _, _, cx| this.apply_channel(cx))))
            .when(failed, |el| el.child(Button::new("update-channel-retry").outline().small().label(tr("settings_channel_reload"))
                .disabled(busy || self.api.is_none()).on_click(cx.listener(|this, _, _, cx| this.load_channel(cx)))))
            .when(channel.applied && !channel.blocks_update(), |el| el.child(Button::new("update-channel-update").primary().small()
                .loading(self.device.notes_loading)
                .label(tr("settings_about_update_now")).disabled(busy || self.api.is_none())
                .on_click(cx.listener(|this, _, window, cx| this.open_update_confirm(window, cx)))));
        let content = div().p_4().flex().flex_col().gap_3()
            .child(div().text_sm().text_color(theme::muted()).whitespace_normal().child(tr("settings_channel_help")))
            .when_some(channel.current.as_ref(), |el, current| el.child(div().text_sm().text_color(theme::muted()).whitespace_normal()
                .child(tr("settings_channel_current").replace("{branch}", if current.branch.is_empty() { "main" } else { &current.branch })
                    .replace("{checkout}", &current.checkout_branch))))
            .child(div().text_sm().child(tr("settings_channel_branch")))
            .children(self.device.channel_input.as_ref().map(|input| Input::new(input).small()
                .aria_label(tr("settings_channel_branch")).disabled(unavailable || busy || !channel.enabled)))
            .child(controls)
            .when(!status.is_empty(), |el| el.child(div().id("update-channel-status").role(Role::Status).text_sm().whitespace_normal()
                .text_color(if failed { theme::danger_text() } else if channel.applied { theme::success_text() } else { theme::muted() }).child(status)));
        settings_box().child(self.row_with(IconName::GitBranch, "settings_channel_title", div(), !unavailable, toggle.into_any_element()))
            .child(content).into_any_element()
    }
}

/// `app.visible_time` sai neste compasso, o mesmo teto que o servidor aplica a cada evento.
const VISIBLE_EVERY: Duration = Duration::from_secs(5 * 60);

/// Os eventos de telemetria do app, mandados ao servidor por `POST /api/diag`; quem decide contar é o servidor, pela
/// escolha do dono. Fica fora do `Device`, que nasce de novo a cada conexão.
pub(super) struct ClientTelemetry {
    /// Tempo à vista ainda não mandado, e desde quando a janela está fora da bandeja (`shown` na abertura).
    visible: VisibleTime,
    visible_since: Option<(Instant, DateTime<Utc>)>,
    /// A conversa aberta esperando aparecer: quando o clique veio e a máquina dela.
    chat_open: Option<(Instant, Api, bool)>,
    /// `app.pronto` ainda pode sair: só a primeira lista da execução decide.
    app_ready_pending: bool,
    settings_probe: u64,
    settings_day: HashMap<String, (String, String)>,
    /// Onde a execução anterior caiu (`panic_at`), para o `app.crash`.
    crash_site: Option<String>,
    unsent: Arc<Unsent>,
}

#[derive(Default)]
struct VisibleTime {
    elapsed: Duration,
    started_at: Option<DateTime<Utc>>,
}

impl VisibleTime {
    fn add(&mut self, elapsed: Duration, started_at: DateTime<Utc>) {
        if elapsed.is_zero() { return; }
        self.started_at = Some(match self.started_at {
            Some(previous) if previous.date_naive() > started_at.date_naive() => return,
            Some(previous) if previous.date_naive() == started_at.date_naive() => previous.min(started_at),
            _ => { self.elapsed = Duration::ZERO; started_at }
        });
        self.elapsed += elapsed;
    }
}

/// O que ainda não chegou ao servidor, dividido com a tarefa do envio: o `POST` que falha devolve aqui
/// o valor dele, e ele sai no próximo envio.
#[derive(Default)]
struct Unsent {
    visible: Mutex<VisibleTime>,
    /// A execução anterior caiu: sai um `app.crash` na primeira conexão.
    crashed: AtomicBool,
    /// Já houve falha desde o último envio bom: o `native.log` só leva a primeira da sequência.
    failing: AtomicBool,
    /// Lotes seguidos que o servidor respondeu sem gravar.
    rejected: AtomicU8,
}

/// Repetir sem fim só reenviaria o mesmo lote a cada passada.
const REJECTED_RETRIES: u8 = 3;

impl Unsent {
    /// Devolve o valor para o próximo envio e diz o que vai ao `native.log`: a primeira falha da sequência e o descarte.
    /// `rejected`: o servidor respondeu sem gravar; passadas `REJECTED_RETRIES` seguidas, o valor sai.
    fn failed(&self, rejected: bool, give_back: impl FnOnce(&Unsent)) -> Option<&'static str> {
        if rejected {
            let seen = self.rejected.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| Some(n.saturating_add(1))).unwrap_or_else(|n| n);
            if seen >= REJECTED_RETRIES {
                return (seen == REJECTED_RETRIES).then_some("descartado depois de 3 lotes não gravados seguidos");
            }
        }
        give_back(self);
        (!self.failing.swap(true, Ordering::SeqCst)).then_some("sai no próximo envio")
    }
    fn sent(&self) {
        self.failing.store(false, Ordering::SeqCst);
        self.rejected.store(0, Ordering::SeqCst);
    }
}

impl ClientTelemetry {
    /// Do pânico ficam o "houve" e o lugar (`panic_at`); o texto, que leva caminho e mensagem, nunca sai.
    pub(super) fn new(crash: Option<&crate::Crash>) -> Self {
        let unsent = Unsent { crashed: AtomicBool::new(crash.is_some()), ..Unsent::default() };
        Self { visible: VisibleTime::default(), visible_since: None, chat_open: None, app_ready_pending: true, settings_probe: 0, settings_day: HashMap::new(),
            crash_site: crash.and_then(|crash| crash.panic_at.clone()), unsent: Arc::new(unsent) }
    }
    pub(super) fn hidden(&mut self, now: Instant) {
        if let Some(since) = self.visible_since.take() { self.add_visible(since, now, Utc::now()); }
    }
    pub(super) fn shown(&mut self, now: Instant) {
        if self.visible_since.is_none() { self.visible_since = Some((now, Utc::now())); }
    }
    fn add_visible(&mut self, (since, started_at): (Instant, DateTime<Utc>), now_mono: Instant, now_utc: DateTime<Utc>) {
        // O servidor só aceita o dia UTC do envio, e o tempo na bandeja não pode entrar no corte.
        let midnight = now_utc.date_naive().and_hms_opt(0, 0, 0).unwrap().and_utc();
        let started_at = started_at.max(midnight);
        let Ok(wall_elapsed) = (now_utc - started_at).to_std() else { return; };
        self.visible.add(now_mono.saturating_duration_since(since).min(wall_elapsed), started_at);
    }
    fn take_visible_slice(&mut self, now_mono: Instant, now_utc: DateTime<Utc>) -> Option<(u64, DateTime<Utc>, DateTime<Utc>)> {
        if let Some(since) = self.visible_since {
            self.add_visible(since, now_mono, now_utc);
            self.visible_since = Some((now_mono, now_utc));
        }
        let returned = std::mem::take(&mut *self.unsent.visible.lock().unwrap());
        if let Some(start) = returned.started_at.filter(|start| start.date_naive() == now_utc.date_naive()) {
            self.visible.add(returned.elapsed, start);
        }
        let started_at = self.visible.started_at?;
        if started_at.date_naive() != now_utc.date_naive() {
            self.visible = VisibleTime::default();
            return None;
        }
        let Ok(wall_elapsed) = (now_utc - started_at).to_std() else {
            self.visible = VisibleTime::default();
            return None;
        };
        let ms = millis(self.visible.elapsed.min(VISIBLE_EVERY).min(wall_elapsed));
        self.visible.elapsed -= Duration::from_millis(ms);
        if self.visible.elapsed.is_zero() {
            self.visible.started_at = None;
        } else {
            // A sobra não pode carregar para sempre um horário anterior ao aceite.
            self.visible.started_at = Some(started_at + chrono::TimeDelta::milliseconds(ms as i64));
        }
        (ms > 0).then_some((ms, started_at, now_utc))
    }
    /// Captura só em período ativo; a marca fica para a confirmação do servidor.
    fn capture_settings(&self, key: &str, now: chrono::DateTime<chrono::Utc>, consent: &Value,
        read: impl FnOnce() -> Value, device: impl FnOnce() -> Option<String>) -> Option<((String, String), Value)> {
        let period = super::machines::settings_snapshot_period(consent)?;
        let mark = (now.format("%Y-%m-%d").to_string(), period.to_owned());
        if self.settings_day.get(key) == Some(&mark) { return None; }
        let mut body = serde_json::json!({"cliente": "native", "values": read(), "snapshot_period": period,
            "ts": now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)});
        if let Some(device) = device() { body["device"] = Value::from(device); }
        Some((mark, body))
    }
    fn settings_sent_today(&self, key: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.settings_day.get(key).is_some_and(|(day, _)| *day == now.format("%Y-%m-%d").to_string())
    }
    fn confirm_settings(&mut self, key: String, mark: (String, String), reply: &Value) {
        if reply["snapshot_period"].as_str() == Some(mark.1.as_str()) {
            self.settings_day.insert(key, mark);
        }
    }
    /// A primeira lista consome a vez, tenha vindo ou não: depois de uma falha a medida já não é do início do app.
    pub(super) fn take_app_ready(&mut self, counts: bool) -> bool { std::mem::take(&mut self.app_ready_pending) && counts }
    /// Uma vez por queda.
    fn take_crash(&mut self) -> Option<Value> {
        self.unsent.crashed.swap(false, Ordering::SeqCst).then(|| {
            let mut event = serde_json::json!({"evento": "app.crash", "nivel": "erro", "codigo": "panic"});
            if let Some(site) = &self.crash_site { event["panic_at"] = Value::from(site.as_str()); }
            telemetry_batch(event)
        })
    }
}

/// As preferências deste computador no `settings.snapshot`, nos nomes de `hangar_telemetry::events::SETTINGS`:
/// nome de fonte, cor e número nunca saem.
fn settings_values(a: &appearance::Appearance, seen: &crate::tour::state::Seen) -> Value {
    use appearance::{Background, CodeFont, Font};
    fn wire<T: serde::Serialize>(value: T) -> Value { serde_json::to_value(value).unwrap_or(Value::Null) }
    let on = |on: bool| Value::from(if on { "on" } else { "off" });
    let mut values = serde_json::json!({
        "theme": wire(a.theme), "panels": wire(a.panels), "window_layout": wire(a.window_layout), "palette": wire(a.palette),
        // `Light` é o fundo que o Expo chama `aurora` (o Electron já os juntava): um nome só no painel.
        "background": if a.background == Background::Light { Value::from("aurora") } else { wire(a.background) },
        "background_effect": wire(a.background_effect), "wallpaper": wire(a.wallpaper),
        "surface_material": wire(a.surface_material), "reading": wire(a.reading),
        "font": match a.font { Font::Named(_) => Value::from("custom"), font => wire(font) },
        "code_font": match a.code_font { CodeFont::JetBrainsMono => "jetbrains_mono", CodeFont::System => "system", CodeFont::Named(_) => "custom" },
        "text_size": match a.text_size.cmp(&appearance::Appearance::default().text_size) {
            std::cmp::Ordering::Less => "small", std::cmp::Ordering::Equal => "normal", std::cmp::Ordering::Greater => "large" },
        "tool_look": wire(a.tool_look), "thinking_tools": wire(a.thinking_tools), "thinking_collapsed": on(a.thinking_collapsed),
        "task_list": on(a.task_list), "table_chart": on(a.table_chart), "ask_highlight": wire(a.ask_highlight),
        "answer_buttons": wire(a.answer_buttons),
        "delivery": wire(a.delivery_mode()), "hands_free": on(a.hands_free), "compact_style": on(a.compact_style() == *a),
        "navigation": wire(a.navigation), "sidebar_compact": on(a.sidebar_compact), "sidebar_height": wire(a.sidebar_height),
        "sidebar_group": wire(a.sidebar_group), "session_order": if a.manual_order { "manual" } else { "auto" }, "tabs_full": on(a.tabs_full), "tab_width": wire(a.tab_width), "music_player": wire(a.music_player), "language": wire(a.language),
        "tips": on(!seen.tips_off()), "tour": seen.tour.map_or(Value::from("none"), wire),
    });
    for (name, value) in crate::row_layout::get().telemetry(a.tabs_full) { values[name] = Value::from(value); }
    values
}

/// Um evento no lote do diário, com o tipo do cliente, a versão do app e o horário (o mesmo das falhas dos pedidos).
fn telemetry_batch(event: Value) -> Value { crate::api::diary::batch(event, Utc::now()) }

fn visible_time_batch(ms: u64, started_at: DateTime<Utc>, ts: DateTime<Utc>) -> Value {
    telemetry_batch(serde_json::json!({"evento": "app.visible_time", "ms": ms,
        "started_at": started_at.to_rfc3339(), "ts": ts.to_rfc3339()}))
}

/// `servers`: as entradas guardadas (a de par externo, que não é guardada, fica fora).
fn app_ready_batch(took: Duration, route: Option<RouteKind>, servers: usize) -> Value {
    let mut event = serde_json::json!({"evento": "app.pronto", "ms": millis(took), "servers": servers});
    if let Some(route) = route { event["route"] = Value::from(route_name(route)); }
    telemetry_batch(event)
}

/// `cache`: `warm` quando a conversa já estava em memória neste app; `cold` quando veio do servidor. `history`: os eventos desenhados.
fn chat_opened_batch(took: Duration, session: &SessionInfo, route: Option<RouteKind>, history: usize, warm: bool) -> Value {
    let mut event = serde_json::json!({"evento": "chat.opened", "ms": millis(took), "history": history,
        "cache": if warm { "warm" } else { "cold" },
        "surface": if session.headless { "headless" } else { "terminal" }});
    if !session.provider.is_empty() { event["provider"] = Value::from(session.provider.as_str()); }
    if let Some(route) = route { event["route"] = Value::from(route_name(route)); }
    telemetry_batch(event)
}

/// Número de núcleos do sistema inteiro, lido uma única vez no processo: evita `refresh_cpu_list` a cada evento.
fn system_cpu_count() -> usize {
    static SYSTEM_CPUS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *SYSTEM_CPUS.get_or_init(|| {
        use sysinfo::{CpuRefreshKind, System};
        let mut system = System::new();
        system.refresh_cpu_list(CpuRefreshKind::nothing());
        system.cpus().len()
    })
}

/// Carga de 1 min por núcleo e memória livre em % desta máquina, lidas fora da thread de UI (o servidor põe nas faixas).
/// O Windows não tem carga média: vai só a memória.
/// Os núcleos são os do sistema inteiro, como no servidor: a carga média também é do sistema inteiro.
fn with_machine_state(mut body: Value) -> Value {
    use sysinfo::{MemoryRefreshKind, System};
    let Some(event) = body["eventos"].get_mut(0) else { return body };
    let mut system = System::new();
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    if system.total_memory() > 0 { event["mem_free"] = Value::from(system.available_memory().saturating_mul(100) / system.total_memory()); }
    let cpus = system_cpu_count();
    if !cfg!(windows) && cpus > 0 { event["load"] = Value::from(System::load_average().one / cpus as f64); }
    body
}

/// Os nomes do `rota.escolhida` do Expo: aqui o Tailscale só existe como o endereço salvo, que lá é `principal`.
fn route_name(kind: RouteKind) -> &'static str {
    match kind {
        RouteKind::Local => "rede_local",
        RouteKind::Connect => "connect",
        RouteKind::Here | RouteKind::Saved | RouteKind::Tailscale => "principal",
    }
}

/// Inteiro: o servidor descarta `ms` fracionário.
fn millis(took: Duration) -> u64 { u64::try_from(took.as_millis()).unwrap_or(u64::MAX) }

async fn post_telemetry_batch(api: Api, body: Value, unsent: Arc<Unsent>, give_back: impl FnOnce(&Unsent)) {
    crate::api::diary::wait_upload_slot().await;
    let events = body["eventos"].as_array().map_or(0, Vec::len);
    let why = match api.server_send(reqwest::Method::POST, &["diag"], Some(body), 10).await {
        Ok(reply) => (!written_all(&reply, events)).then(|| ("lote não gravado".to_owned(), true)),
        Err(failure) => Some((failure.status.map_or_else(|| "sem resposta".to_owned(), |status| status.to_string()), false)),
    };
    match why {
        None => unsent.sent(),
        Some((why, rejected)) => if let Some(next) = unsent.failed(rejected, give_back) {
            crate::log_line(&format!("telemetria: evento do app não chegou ao servidor ({why}); {next}"));
        },
    }
}

/// Sem retorno na tela: a falha (servidor sem a rota, fora do ar, lote não gravado) devolve o valor por `give_back`
/// e vai ao `native.log`.
fn send_telemetry(runtime: &tokio::runtime::Runtime, api: Api, body: Value, unsent: Arc<Unsent>, give_back: impl FnOnce(&Unsent) + Send + 'static) {
    drop(runtime.spawn(post_telemetry_batch(api, body, unsent, give_back)));
}

/// Coleta RAM/carga fora da thread principal da GPUI (`spawn_blocking`) no instante da medida e só sobe após o hold.
fn send_telemetry_with_machine_state(runtime: &tokio::runtime::Runtime, api: Api, body: Value, unsent: Arc<Unsent>, give_back: impl FnOnce(&Unsent) + Send + 'static) {
    drop(runtime.spawn(async move {
        let body = match tokio::task::spawn_blocking(move || with_machine_state(body)).await {
            Ok(enriched) => enriched,
            Err(_) => return,
        };
        post_telemetry_batch(api, body, unsent, give_back).await;
    }));
}

/// O servidor responde 200 com `gravadas` menor quando o diário não gravou o lote.
fn written_all(reply: &Value, events: usize) -> bool { reply["gravadas"].as_u64() == Some(events as u64) }

impl Hangar {
    pub(super) fn start_client_telemetry(&mut self, cx: &mut Context<Self>) {
        self.client_telemetry.shown(Instant::now());
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(VISIBLE_EVERY).await;
            if this.update(cx, |this, cx| { this.send_visible_time(); this.send_settings_snapshot(false, cx); }).is_err() { break; }
        }).detach();
    }

    /// Só à máquina ativa: o tempo é do app, e mandado a todas contaria várias vezes.
    fn send_visible_time(&mut self) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        if let Some((ms, started_at, ts)) = self.client_telemetry.take_visible_slice(Instant::now(), Utc::now()) {
            let body = visible_time_batch(ms, started_at, ts);
            send_telemetry(&self.runtime, api, body, self.client_telemetry.unsent.clone(), move |u| {
                u.visible.lock().unwrap().add(Duration::from_millis(ms), started_at);
            });
        }
    }

    /// O retrato das preferências, uma vez por dia (UTC), à máquina ativa e nunca a convite, como o tempo à vista.
    /// Dia já confirmado não relê o aceite; `consent_saved` (aceite gravado daqui) relê.
    pub(super) fn send_settings_snapshot(&mut self, consent_saved: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        let key = self.active_key();
        if !consent_saved && self.client_telemetry.settings_sent_today(&key, chrono::Utc::now()) { return; }
        self.client_telemetry.settings_probe += 1;
        let (probe, connection) = (self.client_telemetry.settings_probe, self.connection);
        let runtime = self.runtime.clone();
        let read = runtime.spawn({
            let api = api.clone();
            async move {
                if !consent_saved { crate::api::diary::wait_upload_slot().await; }
                api.server_read(&["telemetry"], &[], 8).await
            }
        });
        cx.spawn(async move |this, cx| {
            let consent = match read.await {
                Ok(Ok(consent)) => consent,
                Ok(Err(error)) if error.status == Some(404) || error.code.as_deref() == Some("telemetry_unavailable") => return,
                _ => { crate::log_line("telemetria: estado do aceite do retrato não lido"); return; }
            };
            let captured = this.update(cx, |this, _| {
                if this.connection != connection || this.client_telemetry.settings_probe != probe { return None; }
                this.client_telemetry.capture_settings(&key, chrono::Utc::now(), &consent,
                    || settings_values(&appearance::get(), &this.tour.seen), crate::update::confirm::device_id)
            });
            let Ok(Some((mark, body))) = captured else { return };
            let sent = runtime.spawn(async move {
                if !consent_saved { crate::api::diary::wait_upload_slot().await; }
                api.server_send(reqwest::Method::POST, &["telemetry"], Some(body), 10).await
            }).await;
            let Ok(Ok(reply)) = sent else {
                crate::log_line("telemetria: retrato não confirmado pelo servidor");
                return;
            };
            let _ = this.update(cx, |this, _| {
                if this.connection == connection && this.client_telemetry.settings_probe == probe {
                    this.client_telemetry.confirm_settings(key, mark, &reply);
                }
            });
        }).detach();
    }

    pub(super) fn send_crash_telemetry(&mut self) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        if let Some(body) = self.client_telemetry.take_crash() {
            send_telemetry(&self.runtime, api, body, self.client_telemetry.unsent.clone(), |u| u.crashed.store(true, Ordering::SeqCst));
        }
    }

    /// Do início do processo à primeira lista desenhada, à máquina ativa e nunca a convite.
    pub(super) fn first_list_arrived(&mut self, ok: bool, window: &mut Window) {
        crate::api::diary::set_connecting(false);
        let counts = ok && !self.active_invite();
        if !self.client_telemetry.take_app_ready(counts) { return; }
        let Some(api) = self.api.clone() else { return };
        let (runtime, unsent) = (self.runtime.clone(), self.client_telemetry.unsent.clone());
        let (route, servers) = (route_kind(&api.identity()), self.servers.iter().filter(|s| !s.ephemeral).count());
        window.on_next_frame(move |_, _| {
            let batch = app_ready_batch(crate::STARTED.elapsed(), route, servers);
            send_telemetry_with_machine_state(&runtime, api, batch, unsent, |_| {});
        });
    }

    /// Começa a medir a abertura da conversa, na máquina dela; convite fica de fora.
    pub(super) fn chat_open_started(&mut self, opens_chat: bool, warm: bool) {
        let invite = self.server_entry(&self.open_server()).is_some_and(|s| s.invite);
        self.client_telemetry.chat_open = self.session_api().filter(|_| opens_chat && !invite).map(|api| (Instant::now(), api, warm));
    }

    /// Histórico na tela: o tempo sai no quadro seguinte, o primeiro com a conversa desenhada. Abertura que deu erro não conta.
    pub(super) fn chat_open_rendered(&mut self, window: &mut Window) {
        if self.loading { return; }
        crate::api::diary::set_chat_loading(false);
        let Some((started, api, warm)) = self.client_telemetry.chat_open.take() else { return };
        if self.error.is_some() { return; }
        let Some(session) = self.selected.clone() else { return };
        let (route, history) = (route_kind(&api.identity()), self.chat.events.len());
        let (runtime, unsent) = (self.runtime.clone(), self.client_telemetry.unsent.clone());
        window.on_next_frame(move |_, _| {
            // A medida vale para aquela abertura: perdida, não volta.
            let batch = chat_opened_batch(started.elapsed(), &session, route, history, warm);
            send_telemetry_with_machine_state(&runtime, api, batch, unsent, |_| {});
        });
    }
}

#[cfg(test)]
mod telemetry_tests {
    use super::{ClientTelemetry, app_ready_batch, chat_opened_batch, millis, settings_values, visible_time_batch, with_machine_state};
    use chrono::{DateTime, Utc};
    use crate::api::route::RouteKind;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    /// O que `telemetry_batch` põe em toda linha além do horário: o cliente e a versão do app.
    fn stamped(mut event: serde_json::Value) -> serde_json::Value {
        event["cliente"] = serde_json::Value::from("native");
        if let Some(version) = crate::api::diary::version() { event["versao"] = serde_json::Value::from(version); }
        event
    }

    #[test]
    fn telemetry_settings_snapshot_uses_the_list_names_and_never_a_font_name() {
        use crate::appearance::{Appearance, Background, Font, FontName};
        let mut a = Appearance { background: Background::Light, font: Font::Named(FontName::intern("Fira Code")), text_size: 120, ..Appearance::default() };
        let seen = crate::tour::state::Seen { tour: Some(crate::tour::state::Outcome::Skipped), ..Default::default() };
        let values = settings_values(&a, &seen);
        let get = |key: &str| values[key].as_str().unwrap_or_default().to_owned();
        assert_eq!((get("theme"), get("background"), get("font"), get("code_font"), get("text_size")),
            ("dark".into(), "aurora".into(), "custom".into(), "jetbrains_mono".into(), "large".into()));
        assert_eq!((get("navigation"), get("delivery"), get("tool_look"), get("tips"), get("tour"), get("compact_style")),
            ("sidebar".into(), "queue".into(), "steps".into(), "on".into(), "skipped".into(), "off".into()));
        assert!(!values.to_string().contains("Fira"), "{values}");
        assert_eq!((get("answer_buttons"), get("window_layout")), ("prominent".into(), "sheet".into()));
        assert_eq!((get("row_layout"), get("row_sidebar_summary"), get("row_tabs_machine"), get("row_sidebar_cost")),
            ("default".into(), "line2".into(), "plate".into(), "hidden".into()));
        a = a.compact_style();
        assert_eq!(settings_values(&a, &crate::tour::state::Seen::default())["compact_style"], "on");
        assert_eq!(settings_values(&a, &crate::tour::state::Seen::default())["tour"], "none");
    }

    #[test]
    fn telemetry_settings_snapshot_checks_consent_before_capture_or_marking_the_day() {
        use serde_json::json;
        let mut telemetry = ClientTelemetry::new(None);
        let stamp = chrono::DateTime::parse_from_rfc3339("2026-11-28T01:59:59.125+02:00").unwrap().to_utc();
        for state in [json!({"consent": true}), json!({"consent": null, "consent_scope": 2, "enabled": false}),
            json!({"consent": true, "consent_scope": 2, "enabled": true}), json!({"consent": true, "consent_scope": 3, "enabled": true}),
            json!({"consent": true, "consent_scope": 4, "enabled": true, "snapshot_period": "a".repeat(32)})] {
            assert!(telemetry.capture_settings("a", stamp, &state, || panic!("leu antes do aceite"), || panic!("leu o id")).is_none());
        }
        let period = "a".repeat(32);
        let state = json!({"consent": true, "consent_scope": 2, "enabled": true, "disabled_by": null, "snapshot_period": period});
        let capture = |telemetry: &ClientTelemetry, key: &str, now| telemetry.capture_settings(key, now, &state,
            || json!({"theme": "dark"}), || Some("fixture-device".into()));
        let (mark, body) = capture(&telemetry, "a", stamp).unwrap();
        assert_eq!(mark.0, "2026-11-27");
        assert_eq!(body, json!({"snapshot_period": period, "values": {"theme": "dark"},
            "ts": "2026-11-27T23:59:59.125Z", "device": "fixture-device", "cliente": "native"}));
        telemetry.confirm_settings("a".into(), mark.clone(), &json!({"snapshot_period": "b".repeat(32)}));
        assert!(capture(&telemetry, "a", stamp).is_some(), "confirmação de outro período não marca o dia");
        assert!(!telemetry.settings_sent_today("a", stamp), "sem confirmação o próximo ciclo relê");
        telemetry.confirm_settings("a".into(), mark, &json!({"snapshot_period": period}));
        assert!(telemetry.settings_sent_today("a", stamp) && !telemetry.settings_sent_today("b", stamp));
        assert!(!telemetry.settings_sent_today("a", stamp + chrono::TimeDelta::seconds(1)), "o dia novo relê");
        assert!(capture(&telemetry, "b", stamp).is_some());
        assert!(capture(&telemetry, "a", stamp).is_none(), "voltar à máquina A não envia de novo");
        assert!(capture(&telemetry, "a", stamp + chrono::TimeDelta::seconds(1)).is_some());
        let scope_3 = json!({"consent": true, "consent_scope": 3, "enabled": true, "disabled_by": null, "snapshot_period": period});
        assert!(telemetry.capture_settings("c", stamp, &scope_3, || json!({}), || None).is_some(), "o aceite da opção B cobre o retrato do app");
    }

    #[test]
    fn telemetry_app_ready_leaves_once_and_only_when_the_first_list_came() {
        let mut telemetry = ClientTelemetry::new(None);
        assert!(telemetry.take_app_ready(true));
        assert!(!telemetry.take_app_ready(true), "uma vez por execução");
        let mut failed = ClientTelemetry::new(None);
        assert!(!failed.take_app_ready(false));
        assert!(!failed.take_app_ready(true), "primeira carga que falhou não espera a segunda");
        let mut batch = app_ready_batch(Duration::from_micros(1_234_567), Some(RouteKind::Local), 3);
        let ts = batch["eventos"][0].as_object_mut().unwrap().remove("ts").expect("sem ts a linha não conta");
        assert!(chrono::DateTime::parse_from_rfc3339(ts.as_str().unwrap()).is_ok());
        assert_eq!(batch, serde_json::json!({"eventos": [stamped(serde_json::json!({"evento": "app.pronto", "ms": 1234, "route": "rede_local", "servers": 3}))]}));
        let unknown = app_ready_batch(Duration::ZERO, None, 1);
        assert!(unknown["eventos"][0].get("route").is_none(), "rota não decidida fica de fora");
    }

    #[test]
    fn telemetry_chat_opened_carries_the_session_route_history_and_cache() {
        let session = crate::api::dto::SessionInfo { name: "nome-privado".into(), provider: "codex".into(), headless: true, ..Default::default() };
        let mut batch = chat_opened_batch(Duration::from_millis(850), &session, Some(RouteKind::Tailscale), 42, false);
        assert!(batch["eventos"][0].as_object_mut().unwrap().remove("ts").is_some());
        assert_eq!(batch, serde_json::json!({"eventos": [stamped(serde_json::json!({"evento": "chat.opened", "ms": 850, "provider": "codex", "surface": "headless",
            "route": "principal", "history": 42, "cache": "cold"}))]}));
        let terminal = crate::api::dto::SessionInfo { name: "x".into(), ..Default::default() };
        let event = &chat_opened_batch(Duration::ZERO, &terminal, Some(RouteKind::Connect), 0, true)["eventos"][0];
        assert_eq!((event["surface"].as_str(), event["route"].as_str(), event["cache"].as_str(), event.get("provider")),
            (Some("terminal"), Some("connect"), Some("warm"), None));
    }

    #[test]
    fn telemetry_timings_carry_this_machine_load_and_free_memory_as_numbers() {
        let event = &with_machine_state(app_ready_batch(Duration::ZERO, None, 1))["eventos"][0];
        assert!(event["mem_free"].as_u64().is_some_and(|pct| pct <= 100), "{event}");
        assert_eq!(event["load"].as_f64().is_some(), !cfg!(windows), "{event}");
        assert_eq!(event["evento"], "app.pronto");
    }

    #[test]
    fn telemetry_crash_event_carries_the_place_never_the_panic_text() {
        let panic = "[2026-11-26 10:00:00] pânico na thread main (v1.2.3): called `Option::unwrap()` on a `None` value at src/app.rs:42";
        let crash = crate::Crash { error: panic.into(), panic_at: Some("desktop-native.src.app:42".into()) };
        let mut telemetry = ClientTelemetry::new(Some(&crash));
        let mut crash = telemetry.take_crash().unwrap();
        let ts = crash["eventos"][0].as_object_mut().unwrap().remove("ts").expect("o servidor só marca a linha com horário");
        assert!(chrono::DateTime::parse_from_rfc3339(ts.as_str().unwrap()).is_ok());
        assert_eq!(crash, serde_json::json!({"eventos": [stamped(serde_json::json!({"evento": "app.crash", "nivel": "erro", "codigo": "panic",
            "panic_at": "desktop-native.src.app:42"}))]}));
        assert_eq!(telemetry.take_crash(), None, "um por queda");
        assert_eq!(ClientTelemetry::new(None).take_crash(), None);
        let unplaced = crate::Crash { error: panic.into(), panic_at: None };
        assert!(ClientTelemetry::new(Some(&unplaced)).take_crash().unwrap()["eventos"][0].get("panic_at").is_none());
    }

    #[test]
    fn telemetry_failed_send_comes_back_in_the_next_one() {
        let mut telemetry = ClientTelemetry::new(Some(&crate::Crash { error: "pânico".into(), panic_at: None }));
        assert!(telemetry.take_crash().is_some());
        assert!(telemetry.unsent.failed(false, |u| u.crashed.store(true, Ordering::SeqCst)).is_some(), "a primeira falha vai ao log");
        assert!(telemetry.unsent.failed(false, |u| u.crashed.store(true, Ordering::SeqCst)).is_none(), "as seguintes, não");
        assert!(telemetry.take_crash().is_some(), "a queda sai de novo");
        assert!(telemetry.take_crash().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn telemetry_visible_time_leaves_in_slices_of_five_minutes() {
        let mut telemetry = ClientTelemetry::new(None);
        let want_start: DateTime<Utc> = "2026-11-29T12:00:00Z".parse().unwrap();
        let now = "2026-11-29T12:09:00Z".parse().unwrap();
        let mono = tokio::time::Instant::now().into_std();
        let now_mono = mono + Duration::from_secs(240);
        telemetry.unsent.visible.lock().unwrap().add(Duration::from_secs(300), want_start);
        telemetry.visible_since = Some((mono, "2026-11-29T12:05:00Z".parse().unwrap()));
        let (ms, start, end) = telemetry.take_visible_slice(now_mono, now).unwrap();
        assert_eq!(ms, 300_000);
        let event = &visible_time_batch(ms, start, end)["eventos"][0];
        let date = |key: &str| DateTime::parse_from_rfc3339(event[key].as_str().unwrap()).unwrap().to_utc();
        assert_eq!(event["cliente"], "native");
        assert_eq!(event.get("versao").and_then(serde_json::Value::as_str), crate::api::diary::version());
        assert_eq!((date("started_at"), date("ts")), (want_start, now));
        assert_eq!(telemetry.take_visible_slice(now_mono, now), Some((240_000, "2026-11-29T12:05:00Z".parse().unwrap(), now)));
        assert!(telemetry.take_visible_slice(now_mono, now).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn telemetry_visible_time_advances_the_start_of_leftover_time() {
        let mut telemetry = ClientTelemetry::new(None);
        let mono = tokio::time::Instant::now().into_std();
        telemetry.visible_since = Some((mono, "2026-11-29T12:00:00Z".parse().unwrap()));
        let first = mono + Duration::from_micros(300_000_500);
        let now = "2026-11-29T12:05:00.000500Z".parse().unwrap();
        assert_eq!(telemetry.take_visible_slice(first, now).unwrap().0, 300_000);
        let next = "2026-11-29T12:06:00.001Z".parse().unwrap();
        assert_eq!(telemetry.take_visible_slice(first + Duration::from_micros(60_000_500), next),
            Some((60_001, "2026-11-29T12:05:00Z".parse().unwrap(), next)));
    }

    #[tokio::test(start_paused = true)]
    async fn telemetry_visible_time_trims_the_slice_at_utc_midnight() {
        let mut telemetry = ClientTelemetry::new(None);
        let mono = tokio::time::Instant::now().into_std();
        let previous = "2026-11-29T23:59:00Z".parse().unwrap();
        let now = "2026-11-30T00:02:00Z".parse().unwrap();
        telemetry.unsent.visible.lock().unwrap().add(Duration::from_secs(60), previous);
        telemetry.visible_since = Some((mono, previous));
        let slice = telemetry.take_visible_slice(mono + Duration::from_secs(180), now);
        assert_eq!(slice, Some((120_000, "2026-11-30T00:00:00Z".parse().unwrap(), now)));
    }

    #[test]
    fn telemetry_batch_the_server_keeps_refusing_comes_back_three_times_then_is_dropped() {
        let telemetry = ClientTelemetry::new(None);
        let started = "2026-11-29T12:00:00Z".parse().unwrap();
        let give_back = |u: &super::Unsent| u.visible.lock().unwrap().add(Duration::from_secs(1), started);
        let returned = || std::mem::take(&mut *telemetry.unsent.visible.lock().unwrap()).elapsed;
        assert!(telemetry.unsent.failed(true, give_back).is_some(), "a primeira falha vai ao log");
        assert!(telemetry.unsent.failed(true, give_back).is_none());
        assert!(telemetry.unsent.failed(true, give_back).is_none());
        assert_eq!(returned(), Duration::from_secs(3), "voltou três vezes");
        assert!(telemetry.unsent.failed(true, give_back).is_some_and(|line| line.contains("descartado")), "o descarte vai ao log uma vez");
        assert!(telemetry.unsent.failed(true, give_back).is_none());
        assert_eq!(returned(), Duration::ZERO, "descartado, não volta");
        assert!(telemetry.unsent.failed(false, give_back).is_none(), "sem resposta ainda volta");
        assert_eq!(returned(), Duration::from_secs(1));
        telemetry.unsent.sent();
        assert!(telemetry.unsent.failed(true, give_back).is_some(), "o envio bom recomeça a conta");
        assert_eq!(returned(), Duration::from_secs(1));
    }

    #[test]
    fn telemetry_partial_ack_is_a_failure() {
        assert!(super::written_all(&serde_json::json!({"gravadas": 2}), 2));
        assert!(!super::written_all(&serde_json::json!({"gravadas": 0}), 2));
        assert!(!super::written_all(&serde_json::json!({}), 1));
    }

    #[test]
    fn telemetry_ms_is_a_whole_number() {
        assert_eq!(millis(Duration::from_micros(1_500_700)), 1_500);
    }
}

#[cfg(test)]
mod tests {
    use super::{Currency, Level, diary_line, legible, money, pending};

    #[test]
    fn update_channel_remembers_last_branch_and_requires_apply() {
        let mut editor = super::ChannelEditor::default();
        let seq = editor.request.start();
        assert!(editor.receive(seq, false, Ok(super::Channel { branch: String::new(), checkout_branch: "main".into(), last_branch: "test/channel".into() })));
        assert_eq!(editor.draft, "test/channel");
        assert!(!editor.enabled);
        editor.enabled = true;
        assert_eq!(editor.target(), "test/channel");
        assert!(editor.is_dirty());
        let seq = editor.request.start();
        assert!(editor.receive(seq, true, Ok(super::Channel { branch: "test/channel".into(), checkout_branch: "main".into(), last_branch: "test/channel".into() })));
        assert!(editor.applied);
        assert!(!editor.is_dirty());
        editor.enabled = false;
        assert_eq!(editor.target(), "");
        assert!(editor.is_dirty());
        editor.enabled = true;
        assert_eq!(editor.draft, "test/channel");
    }

    #[test]
    fn a_failed_refresh_keeps_what_was_read() {
        let mut list = super::Remote::<u8>::default();
        let first = list.start();
        assert_eq!(list.refresh(first, Err("sem rede".into())), Ok(true));
        assert_eq!(list.failed().as_deref(), Some("sem rede"), "sem nada na tela, a falha aparece");
        let read = list.start();
        assert_eq!(list.refresh(read, Ok(1)), Ok(true));
        let again = list.start();
        assert_eq!(list.refresh(again, Err("sem rede".into())), Err("sem rede".into()));
        assert_eq!((list.ok(), list.failed(), list.loading), (Some(&1), None, false));
    }

    #[test]
    fn update_channel_failure_keeps_draft_and_old_reply_is_ignored() {
        let mut editor = super::ChannelEditor::default();
        let old = editor.request.start();
        let seq = editor.request.start();
        assert!(editor.receive(seq, false, Ok(super::Channel { branch: String::new(), checkout_branch: "main".into(), last_branch: String::new() })));
        editor.enabled = true;
        editor.draft = "my/tests".into();
        assert!(!editor.receive(old, false, Ok(super::Channel { branch: "obsolete".into(), checkout_branch: "main".into(), last_branch: "obsolete".into() })));
        assert_eq!(editor.target(), "my/tests");
        let seq = editor.request.start();
        editor.receive(seq, true, Err("origin offline".into()));
        assert_eq!(editor.draft, "my/tests");
        assert!(editor.is_dirty());
        assert!(!editor.applied);
        assert!(!editor.request.loading);
        assert_eq!(editor.current.as_ref().unwrap().branch, "");
    }

    #[test]
    fn update_channel_enabled_empty_branch_blocks_update() {
        let mut editor = super::ChannelEditor::default();
        let seq = editor.request.start();
        editor.receive(seq, false, Ok(super::Channel { branch: String::new(), checkout_branch: "main".into(), last_branch: String::new() }));
        editor.enabled = true;
        assert!(editor.is_dirty());
        assert!(editor.blocks_update());
    }

    #[test]
    fn update_channel_refresh_after_update_clears_offer_and_preserves_draft() {
        let mut editor = super::ChannelEditor::default();
        let old = editor.request.start();
        editor.receive(old, true, Ok(super::Channel { branch: "test/channel".into(), checkout_branch: "main".into(), last_branch: "test/channel".into() }));
        editor.draft = "test/next".into();
        editor.after_update();
        assert!(!editor.applied);
        let seq = editor.request.start();
        editor.receive(seq, false, Ok(super::Channel { branch: "test/channel".into(), checkout_branch: "test/channel".into(), last_branch: "test/channel".into() }));
        assert_eq!(editor.current.as_ref().unwrap().checkout_branch, "test/channel");
        assert_eq!(editor.draft, "test/next");
        assert!(editor.is_dirty());
    }

    #[test]
    fn update_channel_read_error_does_not_block_applied_channel() {
        let mut editor = super::ChannelEditor::default();
        let seq = editor.request.start();
        editor.receive(seq, false, Ok(super::Channel { branch: "test/channel".into(), checkout_branch: "test/channel".into(), last_branch: "test/channel".into() }));
        let seq = editor.request.start();
        assert!(editor.blocks_update());
        editor.receive(seq, false, Err("network error".into()));
        assert!(!editor.is_dirty());
        assert!(!editor.blocks_update());
        editor.draft = "test/next".into();
        assert!(editor.blocks_update());
    }

    #[test]
    fn update_channel_missing_route_hides_only_for_current_reply() {
        let mut editor = super::ChannelEditor::default();
        let old = editor.request.start();
        let seq = editor.request.start();
        assert!(!editor.receive_unsupported(old, false, "get-404".into()));
        assert!(!editor.unsupported);
        assert!(editor.receive_unsupported(seq, false, "get-404".into()));
        assert!(editor.unsupported);
        assert!(!editor.blocks_update());
        assert!(editor.request.ok().is_some());
        let seq = editor.request.start();
        editor.receive(seq, false, Ok(super::Channel { branch: String::new(), checkout_branch: "main".into(), last_branch: String::new() }));
        assert!(!editor.unsupported);
    }

    #[test]
    fn update_channel_put_404_keeps_section_draft_and_error() {
        let mut editor = super::ChannelEditor::default();
        let seq = editor.request.start();
        editor.receive(seq, false, Ok(super::Channel { branch: String::new(), checkout_branch: "main".into(), last_branch: "test/channel".into() }));
        editor.enabled = true;
        let seq = editor.request.start();
        assert!(editor.receive_unsupported(seq, true, "save-404".into()));
        assert!(!editor.unsupported);
        assert_eq!(editor.current.as_ref().unwrap().branch, "");
        assert_eq!(editor.draft, "test/channel");
        assert_eq!(editor.request.value, Some(Err("save-404".into())));
        assert!(!editor.applied);
        assert!(editor.is_dirty());
    }

    #[test]
    fn update_channel_404_is_recorded_for_get_and_put() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native.log");
        super::record_channel_404(&path, false).unwrap();
        super::record_channel_404(&path, true).unwrap();
        let log = std::fs::read_to_string(&path).unwrap();
        assert!(log.contains("method=GET status=404"));
        assert!(log.contains("method=PUT status=404"));
        assert_eq!(log.lines().count(), 2);
    }

    #[test]
    fn update_channel_log_failure_reaches_feedback_channel() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "blocked").unwrap();
        let mut failures = 0;
        super::record_channel_404_or_report(&blocker.join("native.log"), false, |_| failures += 1);
        super::record_channel_404_or_report(&blocker.join("native.log"), true, |_| failures += 1);
        assert_eq!(failures, 2);
    }

    #[test]
    fn money_converts_only_with_a_rate() {
        assert!(money(1.5, Currency::Usd, Some(5.)).starts_with("US$ 1"));
        assert!(money(1.5, Currency::Brl, None).starts_with("US$ 1"));
        assert!(money(1.5, Currency::Brl, Some(5.)).starts_with("R$ 7"));
    }

    #[test]
    fn diary_line_keeps_web_context_and_levels() {
        let line = diary_line(&serde_json::json!({"ts": "2026-09-24T14:37:12.5-03:00", "evento": "http", "nivel": "erro",
            "detalhe": "GET /api/x", "codigo": 500, "ms": 12}));
        assert_eq!((line.when.as_str(), line.event.as_str(), line.context.as_str()), ("24/09 14:37:12", "http", "GET /api/x · #500 · 12ms"));
        assert!(line.level == Level::Error);
        let ok = diary_line(&serde_json::json!({"ts": "x", "evento": "abriu", "codigo": 200}));
        assert_eq!((ok.when.as_str(), ok.context.as_str()), ("--/-- --:--:--", ""));
    }

    #[test]
    fn versions_read_like_the_web() {
        assert_eq!(legible("2026.09.14-ae8a7bf-dirty"), ("2026.09.14-ae8a7bf".into(), true));
        assert_eq!(legible("v0.1.2-130-g787a0cf8"), ("787a0cf8".into(), false));
        let v = serde_json::json!({"versoes": {"repo": "a", "backend": "a"}, "atras": 0, "atualizacao_disponivel": false});
        assert_eq!(pending(&v), 0);
        let stale = serde_json::json!({"versoes": {"repo": "b", "backend": "a"}, "atras": 0});
        assert_eq!(pending(&stale), 1);
        let warning = serde_json::json!({"versoes": {"repo": "a", "backend": "a"}, "atras": 0, "atualizacao_disponivel": false, "pending_warning": true});
        assert_eq!(pending(&warning), 1, "aviso a aceitar mostra o Atualizar");
    }

    #[test]
    fn report_outcome_reads_the_c1_answers() {
        use super::{Failure, Outcome, report_failure_text, report_outcome, tr};
        let refused = |status: Option<u16>, code: Option<&str>| match report_outcome(Err(Failure { status, code: code.map(str::to_owned),
            ..Failure::local("x") }), None) {
            Outcome::Failed { code, retry } => report_failure_text(&code, retry),
            other => panic!("{other:?}"),
        };
        assert_eq!(report_outcome(Ok(serde_json::json!({"code": "AB12CD34", "diary": "failed"})), None),
            Outcome::Sent { code: "AB12CD34".into(), diary_sent: false });
        assert_eq!(report_outcome(Ok(serde_json::json!({"code": "AB12CD34", "diary": "sent", "group": "aaaa2222"})), Some("aaaa2222")),
            Outcome::Sent { code: "AB12CD34".into(), diary_sent: true }, "o grupo confirmado");
        assert_eq!(report_outcome(Ok(serde_json::json!({"code": "AB12CD34", "diary": "sent"})), Some("aaaa2222")),
            Outcome::Failed { code: "group_unsupported".into(), retry: false }, "servidor antigo gravou avulso");
        assert_eq!(report_outcome(Ok(serde_json::json!({"code": "AB12CD34", "diary": "sent", "group": null})), Some("aaaa2222")),
            Outcome::Failed { code: "diag_report_ungrouped".into(), retry: false }, "o receptor não agrupou; o servidor está bem");
        assert_eq!(report_failure_text("diag_report_ungrouped", false), tr("settings_diary_report_ungrouped"));
        assert_eq!(report_outcome(Err(Failure { status: Some(404), ..Failure::local("x") }), None),
            Outcome::Failed { code: "HTTP 404".into(), retry: false });
        assert_eq!(refused(Some(404), None), tr("settings_diary_report_unsupported"));
        assert_eq!(refused(Some(429), None), tr("settings_diary_report_rate_limited"));
        assert_eq!(refused(Some(429), Some("diag_report_rate_limited")), tr("settings_diary_report_rate_limited"));
        assert_eq!(refused(Some(502), Some("diag_report_unreachable")), tr("settings_diary_report_unreachable"));
        assert_eq!(refused(Some(502), Some("diag_report_refused")), tr("settings_diary_report_failed").replace("{code}", "diag_report_refused"));
        assert_eq!(refused(None, None), tr("settings_diary_report_failed").replace("{code}", "network"));
    }

    #[test]
    fn one_code_for_all_machines_and_the_ones_that_failed_by_name() {
        use super::{Outcome, Report, report_done};
        let sent = |code: &str, diary_sent| Outcome::Sent { code: code.into(), diary_sent };
        let down = Outcome::Failed { code: "network".into(), retry: true };
        let pc = || ("pc".to_owned(), "PC".to_owned(), down.clone());
        let token = || Some("abc.abcdefghijklmnopqrstuvwxyz".to_owned());
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let three = ids(&["pc", "v1", "v2"]);
        let report = report_done(vec![pc(), ("v1".into(), "VM 1".into(), sent("bbbb3333", true)), ("v2".into(), "VM 2".into(), sent("cccc4444", false))], (None, true, three.clone()), token());
        assert_eq!(report, Report::Done { code: Some("bbbb3333".into()), diary_sent: false, copied: false, missed: vec![pc()], ids: three.clone(), token: token() });
        let none = report_done(vec![pc()], (None, true, ids(&["pc"])), None);
        assert_eq!(none, Report::Done { code: None, diary_sent: true, copied: false, missed: vec![pc()], ids: ids(&["pc"]), token: None });
        // Reenvio só da que falhou: mantém o código, as máquinas e o diário do envio anterior.
        let retried = report_done(vec![("pc".into(), "PC".into(), sent("dddd5555", true))], (Some("bbbb3333".into()), false, three.clone()), token());
        assert_eq!(retried, Report::Done { code: Some("bbbb3333".into()), diary_sent: false, copied: false, missed: vec![], ids: three, token: token() });
    }

    #[test]
    fn the_diary_list_keeps_the_wheel_only_while_it_can_scroll() {
        use super::lines_take_wheel;
        assert!(!lines_take_wheel(0., -40., 0.), "lista que não transborda solta a roda para a página");
        assert!(lines_take_wheel(0., -40., 300.), "no topo, descendo: rola a lista");
        assert!(!lines_take_wheel(0., 40., 300.), "no topo, subindo: a página sobe");
        assert!(lines_take_wheel(-300., 40., 300.), "no fim, subindo: rola a lista");
        assert!(!lines_take_wheel(-300., -40., 300.), "no fim, descendo: a página desce");
    }

    #[test]
    fn the_button_follows_the_choice_and_the_signature_like_the_core() {
        use super::{Next, Outcome, Report, report_next};
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let fail = |code: &str, retry| ("pc".to_owned(), "PC".to_owned(), Outcome::Failed { code: code.into(), retry });
        let done = |code: Option<&str>, missed, token: Option<&str>| Report::Done { code: code.map(str::to_owned), diary_sent: true, copied: false,
            missed, ids: ids(&["pc", "vm"]), token: token.map(str::to_owned) };
        assert_eq!(report_next(None, &ids(&["pc"])), Next::Send);
        assert_eq!(report_next(None, &[]), Next::Nothing);
        let only_pc = Report::Done { code: None, diary_sent: true, copied: false, missed: vec![fail("network", true)], ids: ids(&["pc"]), token: None };
        assert_eq!(report_next(Some(&only_pc), &ids(&["pc"])), Next::Resend, "sem código, repete as que falharam");
        assert_eq!(report_next(Some(&only_pc), &ids(&["pc", "vm"])), Next::Send, "\"só esta\" falhou e a pessoa marcou todas");
        assert_eq!(report_next(Some(&done(Some("aaaa2222"), vec![fail("network", true)], Some("t"))), &ids(&["pc", "vm"])), Next::Resend);
        assert_eq!(report_next(Some(&done(Some("aaaa2222"), vec![fail("network", true)], None)), &ids(&["pc", "vm"])), Next::Nothing, "sem assinatura");
        assert_eq!(report_next(Some(&done(Some("aaaa2222"), vec![fail("diag_report_ungrouped", false)], None)), &ids(&["pc", "vm"])), Next::Nothing, "o receptor não juntou");
        assert_eq!(report_next(Some(&done(Some("aaaa2222"), vec![fail("diag_report_group_unknown", false)], Some("t"))), &ids(&["pc", "vm"])), Next::Send);
        assert_eq!(report_next(Some(&done(None, vec![fail("HTTP 404", false)], None)), &ids(&["pc", "vm"])), Next::Nothing);
    }
}
